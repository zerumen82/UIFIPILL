// rt3070raw.sys — WDM USB function driver para RT3070 (148F:3070)
// Entorno local. Expone IOCTLs para control vendor, bulk OUT y bulk IN.
// El protocolo bitwise vive en driver_re/usb_tx; este driver sustituye la pila
// WinUSB/libusb por URBs enviados directamente al hub.
#include <wdm.h>
#include <usbdi.h>
#include <usbdlib.h>

#define RT3070RAW_TAG 'T307'

// {6B4A9F20-7C13-4E2B-9C4E-1D5F83A6B001}
static const GUID RT3070RAW_INTERFACE_GUID = {
    0x6b4a9f20, 0x7c13, 0x4e2b, {0x9c, 0x4e, 0x1d, 0x5f, 0x83, 0xa6, 0xb0, 0x01}
};

#define IOCTL_RT_VENDOR      CTL_CODE(FILE_DEVICE_UNKNOWN, 0x800, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define IOCTL_RT_BULK_OUT    CTL_CODE(FILE_DEVICE_UNKNOWN, 0x801, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define IOCTL_RT_BULK_IN     CTL_CODE(FILE_DEVICE_UNKNOWN, 0x802, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define IOCTL_RT_GET_INFO    CTL_CODE(FILE_DEVICE_UNKNOWN, 0x803, METHOD_BUFFERED, FILE_ANY_ACCESS)

typedef struct _RT_VENDOR_REQ {
    UCHAR  RequestType;   // bmRequestType (0x40 OUT / 0xC0 IN)
    UCHAR  Request;       // bRequest
    USHORT Value;         // wValue
    USHORT Index;         // wIndex
    USHORT Length;        // wLength / bytes de Data
    USHORT Reserved;
    ULONG  TimeoutMs;     // timeout del URB (0 -> 1000 ms)
    UCHAR  Data[1];
} RT_VENDOR_REQ, *PRT_VENDOR_REQ;

typedef struct _RT_BULK_REQ {
    UCHAR  Endpoint;      // 0x01 / 0x81 (informativo; se usa el pipe guardado)
    UCHAR  Reserved;
    USHORT Length;
    ULONG  TimeoutMs;     // timeout del URB (0 -> 1000 ms)
    UCHAR  Data[1];
} RT_BULK_REQ, *PRT_BULK_REQ;

typedef struct _RT_INFO {
    ULONG  BulkOutReady;
    ULONG  BulkInReady;
    ULONG  VendorId;
    ULONG  ProductId;
} RT_INFO, *PRT_INFO;

typedef struct _DEVICE_EXTENSION {
    PDEVICE_OBJECT               NextDeviceObject;
    USBD_PIPE_HANDLE             BulkOutPipe;
    USBD_PIPE_HANDLE             BulkInPipe;
    PUSB_CONFIGURATION_DESCRIPTOR ConfigDescriptor;
    UNICODE_STRING               InterfaceName;
    BOOLEAN                      InterfaceEnabled;
    BOOLEAN                      Started;
    BOOLEAN                      Removed;
    USHORT                       VendorId;
    USHORT                       ProductId;
} DEVICE_EXTENSION, *PDEVICE_EXTENSION;

// ---------------------------------------------------------------- URB helpers

static NTSTATUS SubmitUrb(PDEVICE_OBJECT Target, PURB Urb, ULONG TimeoutMs)
{
    KEVENT          event;
    IO_STATUS_BLOCK iosb;
    PIRP            irp;
    LARGE_INTEGER   waitTime;
    NTSTATUS        status;

    if (TimeoutMs == 0)
        TimeoutMs = 1000;
    KeInitializeEvent(&event, NotificationEvent, FALSE);
    irp = IoBuildDeviceIoControlRequest(IOCTL_INTERNAL_USB_SUBMIT_URB,
                                        Target, NULL, 0, NULL, 0,
                                        TRUE, &event, &iosb);
    if (irp == NULL)
        return STATUS_INSUFFICIENT_RESOURCES;

    IoGetNextIrpStackLocation(irp)->Parameters.Others.Argument1 = Urb;
    status = IoCallDriver(Target, irp);
    if (status == STATUS_PENDING) {
        waitTime.QuadPart = -(LONGLONG)TimeoutMs * 10000;
        status = KeWaitForSingleObject(&event, Executive, KernelMode, FALSE, &waitTime);
        if (status == STATUS_TIMEOUT) {
            IoCancelIrp(irp);
            KeWaitForSingleObject(&event, Executive, KernelMode, FALSE, NULL);
            return STATUS_TIMEOUT;
        }
        status = iosb.Status;
    }
    return status;
}

static NTSTATUS GetDescriptor(PDEVICE_OBJECT Target, UCHAR Type, UCHAR Index,
                              PVOID Buffer, ULONG Length)
{
    NTSTATUS status;
    PURB     urb;

    urb = (PURB)ExAllocatePoolWithTag(NonPagedPool,
                sizeof(struct _URB_CONTROL_DESCRIPTOR_REQUEST), RT3070RAW_TAG);
    if (urb == NULL)
        return STATUS_INSUFFICIENT_RESOURCES;
    RtlZeroMemory(urb, sizeof(struct _URB_CONTROL_DESCRIPTOR_REQUEST));
    urb->UrbHeader.Length = sizeof(struct _URB_CONTROL_DESCRIPTOR_REQUEST);
    urb->UrbHeader.Function = URB_FUNCTION_GET_DESCRIPTOR_FROM_DEVICE;
    urb->UrbControlDescriptorRequest.TransferBufferLength = Length;
    urb->UrbControlDescriptorRequest.TransferBuffer = Buffer;
    urb->UrbControlDescriptorRequest.DescriptorType = Type;
    urb->UrbControlDescriptorRequest.Index = Index;
    status = SubmitUrb(Target, urb, 1000);
    ExFreePoolWithTag(urb, RT3070RAW_TAG);
    return status;
}

static NTSTATUS SelectUsbInterface(PDEVICE_EXTENSION ext)
{
    NTSTATUS                    status;
    USB_DEVICE_DESCRIPTOR       devDesc;
    USB_CONFIGURATION_DESCRIPTOR head;
    PUSB_CONFIGURATION_DESCRIPTOR cfg = NULL;
    PUSB_INTERFACE_DESCRIPTOR   ifDesc = NULL;
    USBD_INTERFACE_LIST_ENTRY   ifList[2];
    PURB                        urb = NULL;
    PUSBD_INTERFACE_INFORMATION ifInfo;
    ULONG                       i;
    USHORT                      total;

    RtlZeroMemory(&devDesc, sizeof(devDesc));
    status = GetDescriptor(ext->NextDeviceObject, USB_DEVICE_DESCRIPTOR_TYPE, 0,
                           &devDesc, sizeof(devDesc));
    if (NT_SUCCESS(status)) {
        ext->VendorId = devDesc.idVendor;
        ext->ProductId = devDesc.idProduct;
    }

    RtlZeroMemory(&head, sizeof(head));
    status = GetDescriptor(ext->NextDeviceObject, USB_CONFIGURATION_DESCRIPTOR_TYPE, 0,
                           &head, sizeof(head));
    if (!NT_SUCCESS(status))
        return status;
    total = head.wTotalLength;
    if (total < sizeof(USB_CONFIGURATION_DESCRIPTOR))
        return STATUS_DEVICE_DATA_ERROR;

    cfg = (PUSB_CONFIGURATION_DESCRIPTOR)ExAllocatePoolWithTag(NonPagedPool, total, RT3070RAW_TAG);
    if (cfg == NULL)
        return STATUS_INSUFFICIENT_RESOURCES;
    RtlZeroMemory(cfg, total);
    status = GetDescriptor(ext->NextDeviceObject, USB_CONFIGURATION_DESCRIPTOR_TYPE, 0,
                           cfg, total);
    if (!NT_SUCCESS(status)) {
        ExFreePoolWithTag(cfg, RT3070RAW_TAG);
        return status;
    }

    // Primera interfaz, alternate setting 0
    {
        PUCHAR p = (PUCHAR)cfg;
        PUCHAR end = p + cfg->wTotalLength;
        p += cfg->bLength;
        while (p + sizeof(USB_INTERFACE_DESCRIPTOR) <= end) {
            PUSB_COMMON_DESCRIPTOR cd = (PUSB_COMMON_DESCRIPTOR)p;
            if (cd->bDescriptorType == USB_INTERFACE_DESCRIPTOR_TYPE &&
                cd->bLength >= sizeof(USB_INTERFACE_DESCRIPTOR)) {
                ifDesc = (PUSB_INTERFACE_DESCRIPTOR)p;
                break;
            }
            if (cd->bLength == 0)
                break;
            p += cd->bLength;
        }
    }
    if (ifDesc == NULL) {
        ExFreePoolWithTag(cfg, RT3070RAW_TAG);
        return STATUS_DEVICE_DATA_ERROR;
    }

    RtlZeroMemory(ifList, sizeof(ifList));
    ifList[0].InterfaceDescriptor = ifDesc;
    ifList[1].InterfaceDescriptor = NULL;
    urb = USBD_CreateConfigurationRequestEx(cfg, ifList);
    if (urb == NULL) {
        ExFreePoolWithTag(cfg, RT3070RAW_TAG);
        return STATUS_INSUFFICIENT_RESOURCES;
    }
    status = SubmitUrb(ext->NextDeviceObject, urb, 1000);
    if (!NT_SUCCESS(status)) {
        ExFreePoolWithTag(urb, RT3070RAW_TAG);
        ExFreePoolWithTag(cfg, RT3070RAW_TAG);
        return status;
    }

    ifInfo = &urb->UrbSelectConfiguration.Interface;
    if (ifInfo != NULL) {
        for (i = 0; i < ifInfo->NumberOfPipes; i++) {
            UCHAR addr = ifInfo->Pipes[i].EndpointAddress;
            if (addr == 0x01 && ext->BulkOutPipe == NULL)
                ext->BulkOutPipe = ifInfo->Pipes[i].PipeHandle;
            if (addr == 0x81 && ext->BulkInPipe == NULL)
                ext->BulkInPipe = ifInfo->Pipes[i].PipeHandle;
        }
    }

    ExFreePoolWithTag(urb, RT3070RAW_TAG);
    ext->ConfigDescriptor = cfg;
    return STATUS_SUCCESS;
}

// ---------------------------------------------------------------- Dispatch

static NTSTATUS DispatchCreateClose(PDEVICE_OBJECT DeviceObject, PIRP Irp)
{
    UNREFERENCED_PARAMETER(DeviceObject);
    Irp->IoStatus.Status = STATUS_SUCCESS;
    Irp->IoStatus.Information = 0;
    IoCompleteRequest(Irp, IO_NO_INCREMENT);
    return STATUS_SUCCESS;
}

static NTSTATUS DispatchDeviceControl(PDEVICE_OBJECT DeviceObject, PIRP Irp)
{
    PIO_STACK_LOCATION  stack = IoGetCurrentIrpStackLocation(Irp);
    PDEVICE_EXTENSION   ext = (PDEVICE_EXTENSION)DeviceObject->DeviceExtension;
    ULONG               code = stack->Parameters.DeviceIoControl.IoControlCode;
    NTSTATUS            status = STATUS_INVALID_DEVICE_REQUEST;
    ULONG               info = 0;

    if (ext->Removed) { status = STATUS_DEVICE_NOT_CONNECTED; goto done; }
    if (!ext->Started) { status = STATUS_DEVICE_NOT_READY; goto done; }

    switch (code) {
    case IOCTL_RT_VENDOR: {
        PRT_VENDOR_REQ req = (PRT_VENDOR_REQ)Irp->AssociatedIrp.SystemBuffer;
        ULONG inLen = stack->Parameters.DeviceIoControl.InputBufferLength;
        ULONG outLen = stack->Parameters.DeviceIoControl.OutputBufferLength;
        PURB  urb;
        ULONG dataLen;
        PVOID buffer;

        if (inLen < sizeof(RT_VENDOR_REQ)) { status = STATUS_INVALID_PARAMETER; break; }
        dataLen = req->Length;
        if (dataLen > 4096) { status = STATUS_INVALID_PARAMETER; break; }
        if ((req->RequestType & 0x80) && (outLen < inLen)) {
            status = STATUS_BUFFER_TOO_SMALL; break;
        }
        buffer = (dataLen > 0) ? Irp->AssociatedIrp.SystemBuffer : NULL;

        urb = (PURB)ExAllocatePoolWithTag(NonPagedPool,
                    sizeof(struct _URB_CONTROL_VENDOR_OR_CLASS_REQUEST), RT3070RAW_TAG);
        if (urb == NULL) { status = STATUS_INSUFFICIENT_RESOURCES; break; }
        RtlZeroMemory(urb, sizeof(struct _URB_CONTROL_VENDOR_OR_CLASS_REQUEST));
        urb->UrbHeader.Length = sizeof(struct _URB_CONTROL_VENDOR_OR_CLASS_REQUEST);
        urb->UrbHeader.Function = URB_FUNCTION_VENDOR_DEVICE;
        urb->UrbControlVendorClassRequest.TransferFlags =
            (req->RequestType & 0x80)
              ? (USBD_TRANSFER_DIRECTION_IN | USBD_SHORT_TRANSFER_OK)
              : USBD_SHORT_TRANSFER_OK;
        urb->UrbControlVendorClassRequest.TransferBuffer = buffer;
        urb->UrbControlVendorClassRequest.TransferBufferLength = dataLen;
        urb->UrbControlVendorClassRequest.RequestTypeReservedBits = 0;
        urb->UrbControlVendorClassRequest.Request = req->Request;
        urb->UrbControlVendorClassRequest.Value = req->Value;
        urb->UrbControlVendorClassRequest.Index = req->Index;
        status = SubmitUrb(ext->NextDeviceObject, urb, req->TimeoutMs);
        if (NT_SUCCESS(status)) {
            info = (req->RequestType & 0x80)
                 ? urb->UrbControlVendorClassRequest.TransferBufferLength : dataLen;
            if (info > outLen) info = outLen;
        }
        ExFreePoolWithTag(urb, RT3070RAW_TAG);
        break;
    }
    case IOCTL_RT_BULK_OUT: {
        PRT_BULK_REQ req = (PRT_BULK_REQ)Irp->AssociatedIrp.SystemBuffer;
        ULONG inLen = stack->Parameters.DeviceIoControl.InputBufferLength;
        PURB  urb;
        ULONG len;
        if (inLen < sizeof(RT_BULK_REQ) || ext->BulkOutPipe == NULL) {
            status = STATUS_INVALID_DEVICE_REQUEST; break;
        }
        len = req->Length;
        if (len > inLen - sizeof(RT_BULK_REQ)) len = inLen - sizeof(RT_BULK_REQ);
        urb = (PURB)ExAllocatePoolWithTag(NonPagedPool,
                    sizeof(struct _URB_BULK_OR_INTERRUPT_TRANSFER), RT3070RAW_TAG);
        if (urb == NULL) { status = STATUS_INSUFFICIENT_RESOURCES; break; }
        RtlZeroMemory(urb, sizeof(struct _URB_BULK_OR_INTERRUPT_TRANSFER));
        urb->UrbHeader.Length = sizeof(struct _URB_BULK_OR_INTERRUPT_TRANSFER);
        urb->UrbHeader.Function = URB_FUNCTION_BULK_OR_INTERRUPT_TRANSFER;
        urb->UrbBulkOrInterruptTransfer.PipeHandle = ext->BulkOutPipe;
        urb->UrbBulkOrInterruptTransfer.TransferFlags = USBD_TRANSFER_DIRECTION_OUT;
        urb->UrbBulkOrInterruptTransfer.TransferBuffer = req->Data;
        urb->UrbBulkOrInterruptTransfer.TransferBufferLength = len;
        status = SubmitUrb(ext->NextDeviceObject, urb, req->TimeoutMs);
        info = len;
        ExFreePoolWithTag(urb, RT3070RAW_TAG);
        break;
    }
    case IOCTL_RT_BULK_IN: {
        PRT_BULK_REQ req = (PRT_BULK_REQ)Irp->AssociatedIrp.SystemBuffer;
        ULONG inLen = stack->Parameters.DeviceIoControl.InputBufferLength;
        ULONG outLen = stack->Parameters.DeviceIoControl.OutputBufferLength;
        PURB  urb;
        ULONG len;
        if (inLen < sizeof(RT_BULK_REQ) || ext->BulkInPipe == NULL) {
            status = STATUS_INVALID_DEVICE_REQUEST; break;
        }
        len = req->Length;
        if (len > outLen) len = outLen;
        if (len > 65536) len = 65536;
        urb = (PURB)ExAllocatePoolWithTag(NonPagedPool,
                    sizeof(struct _URB_BULK_OR_INTERRUPT_TRANSFER), RT3070RAW_TAG);
        if (urb == NULL) { status = STATUS_INSUFFICIENT_RESOURCES; break; }
        RtlZeroMemory(urb, sizeof(struct _URB_BULK_OR_INTERRUPT_TRANSFER));
        urb->UrbHeader.Length = sizeof(struct _URB_BULK_OR_INTERRUPT_TRANSFER);
        urb->UrbHeader.Function = URB_FUNCTION_BULK_OR_INTERRUPT_TRANSFER;
        urb->UrbBulkOrInterruptTransfer.PipeHandle = ext->BulkInPipe;
        urb->UrbBulkOrInterruptTransfer.TransferFlags =
            USBD_TRANSFER_DIRECTION_IN | USBD_SHORT_TRANSFER_OK;
        urb->UrbBulkOrInterruptTransfer.TransferBuffer = Irp->AssociatedIrp.SystemBuffer;
        urb->UrbBulkOrInterruptTransfer.TransferBufferLength = len;
        status = SubmitUrb(ext->NextDeviceObject, urb, req->TimeoutMs);
        info = urb->UrbBulkOrInterruptTransfer.TransferBufferLength;
        ExFreePoolWithTag(urb, RT3070RAW_TAG);
        break;
    }
    case IOCTL_RT_GET_INFO: {
        PRT_INFO out = (PRT_INFO)Irp->AssociatedIrp.SystemBuffer;
        if (stack->Parameters.DeviceIoControl.OutputBufferLength < sizeof(RT_INFO)) {
            status = STATUS_BUFFER_TOO_SMALL; break;
        }
        out->BulkOutReady = ext->BulkOutPipe ? 1 : 0;
        out->BulkInReady = ext->BulkInPipe ? 1 : 0;
        out->VendorId = ext->VendorId;
        out->ProductId = ext->ProductId;
        status = STATUS_SUCCESS;
        info = sizeof(RT_INFO);
        break;
    }
    default:
        status = STATUS_INVALID_DEVICE_REQUEST;
        break;
    }

done:
    Irp->IoStatus.Status = status;
    Irp->IoStatus.Information = info;
    IoCompleteRequest(Irp, IO_NO_INCREMENT);
    return status;
}

static NTSTATUS DispatchPnp(PDEVICE_OBJECT DeviceObject, PIRP Irp)
{
    PIO_STACK_LOCATION  stack = IoGetCurrentIrpStackLocation(Irp);
    PDEVICE_EXTENSION   ext = (PDEVICE_EXTENSION)DeviceObject->DeviceExtension;
    NTSTATUS            status;

    switch (stack->MinorFunction) {
    case IRP_MN_START_DEVICE:
        IoSkipCurrentIrpStackLocation(Irp);
        status = IoCallDriver(ext->NextDeviceObject, Irp);
        if (!NT_SUCCESS(status))
            return status;
        status = SelectUsbInterface(ext);
        if (NT_SUCCESS(status)) {
            // La interfaz PnP es opcional: usamos \\Device\rt3070raw +
            // \DosDevices\rt3070raw. Un fallo aquí no invalida los URBs.
            NTSTATUS ifStatus = IoRegisterDeviceInterface(DeviceObject,
                                    &RT3070RAW_INTERFACE_GUID, NULL, &ext->InterfaceName);
            if (NT_SUCCESS(ifStatus)) {
                ifStatus = IoSetDeviceInterfaceState(&ext->InterfaceName, TRUE);
                if (NT_SUCCESS(ifStatus))
                    ext->InterfaceEnabled = TRUE;
            }
        }
        ext->Started = NT_SUCCESS(status);
        return status;

    case IRP_MN_STOP_DEVICE:
        if (ext->InterfaceEnabled) {
            IoSetDeviceInterfaceState(&ext->InterfaceName, FALSE);
            ext->InterfaceEnabled = FALSE;
        }
        ext->Started = FALSE;
        IoSkipCurrentIrpStackLocation(Irp);
        return IoCallDriver(ext->NextDeviceObject, Irp);

    case IRP_MN_REMOVE_DEVICE:
        ext->Removed = TRUE;
        ext->Started = FALSE;
        if (ext->InterfaceEnabled) {
            IoSetDeviceInterfaceState(&ext->InterfaceName, FALSE);
            ext->InterfaceEnabled = FALSE;
        }
        IoSkipCurrentIrpStackLocation(Irp);
        status = IoCallDriver(ext->NextDeviceObject, Irp);
        if (ext->ConfigDescriptor)
            ExFreePoolWithTag(ext->ConfigDescriptor, RT3070RAW_TAG);
        if (ext->InterfaceName.Buffer)
            RtlFreeUnicodeString(&ext->InterfaceName);
        {
            UNICODE_STRING sym;
            RtlInitUnicodeString(&sym, L"\\DosDevices\\rt3070raw");
            IoDeleteSymbolicLink(&sym);
        }
        IoDetachDevice(ext->NextDeviceObject);
        IoDeleteDevice(DeviceObject);
        return status;

    default:
        IoSkipCurrentIrpStackLocation(Irp);
        return IoCallDriver(ext->NextDeviceObject, Irp);
    }
}

static NTSTATUS DispatchPower(PDEVICE_OBJECT DeviceObject, PIRP Irp)
{
    PDEVICE_EXTENSION ext = (PDEVICE_EXTENSION)DeviceObject->DeviceExtension;
    PoStartNextPowerIrp(Irp);
    IoSkipCurrentIrpStackLocation(Irp);
    return PoCallDriver(ext->NextDeviceObject, Irp);
}

static NTSTATUS DriverAddDevice(PDRIVER_OBJECT DriverObject, PDEVICE_OBJECT PhysicalDeviceObject)
{
    NTSTATUS            status;
    PDEVICE_OBJECT      deviceObject;
    PDEVICE_EXTENSION   ext;
    UNICODE_STRING      name;
    UNICODE_STRING      sym;

    RtlInitUnicodeString(&name, L"\\Device\\rt3070raw");
    status = IoCreateDevice(DriverObject, sizeof(DEVICE_EXTENSION), &name,
                            FILE_DEVICE_UNKNOWN, FILE_DEVICE_SECURE_OPEN,
                            FALSE, &deviceObject);
    if (!NT_SUCCESS(status))
        return status;
    RtlInitUnicodeString(&sym, L"\\DosDevices\\rt3070raw");
    IoCreateSymbolicLink(&sym, &name);
    ext = (PDEVICE_EXTENSION)deviceObject->DeviceExtension;
    RtlZeroMemory(ext, sizeof(DEVICE_EXTENSION));
    ext->NextDeviceObject = IoAttachDeviceToDeviceStack(deviceObject, PhysicalDeviceObject);
    if (ext->NextDeviceObject == NULL) {
        IoDeleteSymbolicLink(&sym);
        IoDeleteDevice(deviceObject);
        return STATUS_NO_SUCH_DEVICE;
    }
    deviceObject->Flags |= DO_BUFFERED_IO;
    deviceObject->Flags &= ~DO_DEVICE_INITIALIZING;
    return STATUS_SUCCESS;
}

static VOID DriverUnload(PDRIVER_OBJECT DriverObject)
{
    UNREFERENCED_PARAMETER(DriverObject);
}

NTSTATUS DriverEntry(PDRIVER_OBJECT DriverObject, PUNICODE_STRING RegistryPath)
{
    UNREFERENCED_PARAMETER(RegistryPath);
    DriverObject->MajorFunction[IRP_MJ_CREATE] = DispatchCreateClose;
    DriverObject->MajorFunction[IRP_MJ_CLOSE] = DispatchCreateClose;
    DriverObject->MajorFunction[IRP_MJ_DEVICE_CONTROL] = DispatchDeviceControl;
    DriverObject->MajorFunction[IRP_MJ_PNP] = DispatchPnp;
    DriverObject->MajorFunction[IRP_MJ_POWER] = DispatchPower;
    DriverObject->DriverUnload = DriverUnload;
    DriverObject->DriverExtension->AddDevice = DriverAddDevice;
    return STATUS_SUCCESS;
}
