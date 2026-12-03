// Shim de API rusb 0.9 sobre rt3070raw.sys (WDM).
// Objetivo: compilar los binarios existentes de driver_re/usb_tx SIN tocar su
// código de protocolo; solo cambia el transporte USB (WinUSB/libusb -> IOCTL).
#![allow(non_camel_case_types, dead_code)]

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::ptr;
use std::time::Duration;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Io,
    InvalidParam,
    Access,
    NoDevice,
    NotFound,
    Busy,
    Timeout,
    Overflow,
    Pipe,
    Interrupted,
    NoMem,
    NotSupported,
    Other,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self)
    }
}
impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speed { Universal, High, Full, Low, Super, SuperPlus }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferType { Control, Isochronous, Interrupt, Bulk }

// ------------------------------------------------------------------ FFI Win32

#[repr(C)]
#[derive(Copy, Clone)]
struct Guid { data1: u32, data2: u16, data3: u16, data4: [u8; 8] }

// {6B4A9F20-7C13-4E2B-9C4E-1D5F83A6B001} — debe coincidir con el driver
const IFACE_GUID: Guid = Guid {
    data1: 0x6b4a9f20, data2: 0x7c13, data3: 0x4e2b,
    data4: [0x9c, 0x4e, 0x1d, 0x5f, 0x83, 0xa6, 0xb0, 0x01],
};

#[link(name = "cfgmgr32")]
extern "system" {
    fn CM_Get_Device_Interface_ListW(
        guid: *const Guid, interface_id: *const u16, buffer: *mut u16,
        buffer_len: u32, flags: u32) -> u32;
}
#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(name: *const u16, access: u32, share: u32, sec: *mut std::ffi::c_void,
                   disp: u32, flags: u32, tmpl: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn DeviceIoControl(h: *mut std::ffi::c_void, code: u32,
                       in_buf: *mut std::ffi::c_void, in_len: u32,
                       out_buf: *mut std::ffi::c_void, out_len: u32,
                       ret: *mut u32, ovl: *mut std::ffi::c_void) -> i32;
    fn CloseHandle(h: *mut std::ffi::c_void) -> i32;
    fn GetLastError() -> u32;
}

const IOCTL_RT_VENDOR: u32   = 0x0022_2000;
const IOCTL_RT_BULK_OUT: u32 = 0x0022_2004;
const IOCTL_RT_BULK_IN: u32  = 0x0022_2008;
const IOCTL_RT_GET_INFO: u32 = 0x0022_200c;
const GENERIC_RW: u32 = 0x8000_0000 | 0x4000_0000;
const OPEN_EXISTING: u32 = 3;

#[repr(C)]
struct VendorReq { request_type: u8, request: u8, value: u16, index: u16,
                   length: u16, reserved: u16, timeout_ms: u32 }
#[repr(C)]
struct BulkReq { endpoint: u8, reserved: u8, length: u16, timeout_ms: u32 }

fn ms(d: Duration) -> u32 {
    let v = d.as_millis();
    if v == 0 { 1 } else if v > u32::MAX as u128 { u32::MAX } else { v as u32 }
}

fn last_error() -> Error {
    match unsafe { GetLastError() } {
        1460 | 997 | 121 => Error::Timeout,
        87 => Error::InvalidParam,
        5 => Error::Access,
        _ => Error::Io,
    }
}

fn interface_paths() -> Vec<OsString> {
    unsafe {
        // Buffer fijo: CM_Get_Device_Interface_ListW con Buffer=NULL no reporta
        // tamaño de forma fiable en todas las versiones; 4096 chars es más que
        // suficiente para el único dispositivo con esta interfaz.
        let mut buf = vec![0u16; 4096];
        let r = CM_Get_Device_Interface_ListW(&IFACE_GUID, ptr::null(), buf.as_mut_ptr(),
                                               buf.len() as u32, 0);
        // El driver también crea \\Device\rt3070raw + link \DosDevices\rt3070raw;
        // si la interfaz PnP no está registrada, usamos ese nombre directo.
        let mut out = vec![OsString::from("\\\\.\\rt3070raw")];
        if r != 0 { return out; } // CR_SUCCESS = 0

        let mut start = 0usize;
        for (i, c) in buf.iter().enumerate() {
            if *c == 0 {
                if i > start { out.push(OsString::from_wide(&buf[start..i])); }
                start = i + 1;
                if start >= buf.len() { break; }
            }
        }
        out
    }
}

// ------------------------------------------------------------------ Context

pub struct Context;
pub trait UsbContext: Sized {
    fn devices(&self) -> Result<DeviceList<Self>>;
}
impl UsbContext for Context {
    fn devices(&self) -> Result<DeviceList<Context>> {
        Ok(DeviceList { paths: interface_paths(), _m: std::marker::PhantomData })
    }
}
impl Context {
    pub fn new() -> Result<Context> { Ok(Context) }
}

pub struct DeviceList<C> { paths: Vec<OsString>, _m: std::marker::PhantomData<C> }
impl<C> DeviceList<C> {
    pub fn iter(&self) -> impl Iterator<Item = Device<C>> + '_ {
        self.paths.iter().map(|p| Device { path: p.clone(), _m: std::marker::PhantomData })
    }
}

#[derive(Clone)]
pub struct Device<C> { path: OsString, _m: std::marker::PhantomData<C> }
impl<C> Device<C> {
    pub fn device_descriptor(&self) -> Result<DeviceDescriptor> {
        Ok(DeviceDescriptor { vendor: 0x148f, product: 0x3070, configs: 1 })
    }
    pub fn speed(&self) -> Speed { Speed::High }
    pub fn active_config_descriptor(&self) -> Result<ConfigDescriptor> { Ok(ConfigDescriptor) }
    pub fn open(&self) -> Result<DeviceHandle<C>> {
        let wide: Vec<u16> = self.path.as_os_str().encode_wide().chain(Some(0)).collect();
        let h = unsafe { CreateFileW(wide.as_ptr(), GENERIC_RW, 0, ptr::null_mut(),
                                     OPEN_EXISTING, 0x80, ptr::null_mut()) };
        if h as isize == -1 {
            let e = unsafe { GetLastError() };
            eprintln!("[rusb_shim] CreateFileW fallo win32={} ruta={:?}", e, self.path);
            return Err(last_error());
        }
        Ok(DeviceHandle { handle: h, _m: std::marker::PhantomData })
    }
}

pub struct DeviceDescriptor { vendor: u16, product: u16, configs: u8 }
impl DeviceDescriptor {
    pub fn vendor_id(&self) -> u16 { self.vendor }
    pub fn product_id(&self) -> u16 { self.product }
    pub fn num_configurations(&self) -> u8 { self.configs }
}

pub struct ConfigDescriptor;
impl ConfigDescriptor {
    pub fn interfaces(&self) -> impl Iterator<Item = Interface> {
        std::iter::once(Interface)
    }
}
pub struct Interface;
impl Interface {
    pub fn descriptors(&self) -> impl Iterator<Item = InterfaceDescriptor> {
        std::iter::once(InterfaceDescriptor)
    }
}
pub struct InterfaceDescriptor;
impl InterfaceDescriptor {
    pub fn endpoint_descriptors(&self) -> impl Iterator<Item = EndpointDescriptor> {
        [EndpointDescriptor(0x01), EndpointDescriptor(0x81)].into_iter()
    }
}
pub struct EndpointDescriptor(u8);
impl EndpointDescriptor {
    pub fn address(&self) -> u8 { self.0 }
    pub fn transfer_type(&self) -> TransferType { TransferType::Bulk }
    pub fn max_packet_size(&self) -> u16 { 512 }
}

// --------------------------------------------------------------- DeviceHandle

pub struct DeviceHandle<C> { handle: *mut std::ffi::c_void, _m: std::marker::PhantomData<C> }
unsafe impl<C> Send for DeviceHandle<C> {}

impl<C> Drop for DeviceHandle<C> {
    fn drop(&mut self) { unsafe { CloseHandle(self.handle); } }
}

impl<C> DeviceHandle<C> {
    pub fn device(&self) -> Device<C> {
        Device { path: OsString::new(), _m: std::marker::PhantomData }
    }
    // El driver ya seleccionó la configuración y los pipes en START_DEVICE.
    pub fn set_auto_detach_kernel_driver(&self, _enable: bool) -> Result<()> { Ok(()) }
    pub fn set_active_configuration(&self, _config: u8) -> Result<()> { Ok(()) }
    pub fn claim_interface(&self, _iface: u8) -> Result<()> { Ok(()) }
    pub fn release_interface(&self, _iface: u8) -> Result<()> { Ok(()) }
    // No implementados en el driver: devolver error explícito en vez de fingir éxito.
    pub fn reset(&self) -> Result<()> { Err(Error::NotSupported) }
    pub fn clear_halt(&self, _endpoint: u8) -> Result<()> { Err(Error::NotSupported) }

    pub fn write_control(&self, request_type: u8, request: u8, value: u16,
                         index: u16, data: &[u8], timeout: Duration) -> Result<usize> {
        if data.len() > 4096 { return Err(Error::InvalidParam); }
        let len = data.len();
        let mut buf = vec![0u8; std::mem::size_of::<VendorReq>() + len];
        let req = VendorReq {
            request_type, request, value, index, length: len as u16,
            reserved: 0, timeout_ms: ms(timeout),
        };
        unsafe { std::ptr::write_unaligned(buf.as_mut_ptr() as *mut VendorReq, req); }
        let off = std::mem::size_of::<VendorReq>();
        buf[off..off + len].copy_from_slice(data);
        let mut ret = 0u32;
        let ok = unsafe {
            DeviceIoControl(self.handle, IOCTL_RT_VENDOR, buf.as_mut_ptr() as *mut _,
                            buf.len() as u32, buf.as_mut_ptr() as *mut _, buf.len() as u32,
                            &mut ret, ptr::null_mut())
        };
        if ok == 0 { return Err(last_error()); }
        Ok(ret as usize)
    }

    pub fn read_control(&self, request_type: u8, request: u8, value: u16,
                        index: u16, data: &mut [u8], timeout: Duration) -> Result<usize> {
        let len = data.len();
        if len > 4096 { return Err(Error::InvalidParam); }
        let mut buf = vec![0u8; std::mem::size_of::<VendorReq>() + len];
        let req = VendorReq {
            request_type, request, value, index, length: len as u16,
            reserved: 0, timeout_ms: ms(timeout),
        };
        unsafe { std::ptr::write_unaligned(buf.as_mut_ptr() as *mut VendorReq, req); }
        let mut ret = 0u32;
        let ok = unsafe {
            DeviceIoControl(self.handle, IOCTL_RT_VENDOR, buf.as_mut_ptr() as *mut _,
                            buf.len() as u32, buf.as_mut_ptr() as *mut _, buf.len() as u32,
                            &mut ret, ptr::null_mut())
        };
        if ok == 0 { return Err(last_error()); }
        let n = (ret as usize).min(len);
        data[..n].copy_from_slice(&buf[..n]);
        Ok(n)
    }

    pub fn write_bulk(&self, endpoint: u8, data: &[u8], timeout: Duration) -> Result<usize> {
        let len = data.len();
        let mut buf = vec![0u8; std::mem::size_of::<BulkReq>() + len];
        let req = BulkReq { endpoint, reserved: 0, length: len as u16, timeout_ms: ms(timeout) };
        unsafe { std::ptr::write_unaligned(buf.as_mut_ptr() as *mut BulkReq, req); }
        buf[8..8 + len].copy_from_slice(data);
        let mut ret = 0u32;
        let ok = unsafe {
            DeviceIoControl(self.handle, IOCTL_RT_BULK_OUT, buf.as_mut_ptr() as *mut _,
                            buf.len() as u32, ptr::null_mut(), 0, &mut ret, ptr::null_mut())
        };
        if ok == 0 { return Err(last_error()); }
        Ok(ret as usize)
    }

    pub fn read_bulk(&self, endpoint: u8, data: &mut [u8], timeout: Duration) -> Result<usize> {
        let len = data.len().min(65536);
        let mut reqbuf = [0u8; std::mem::size_of::<BulkReq>()];
        let req = BulkReq { endpoint, reserved: 0, length: len as u16, timeout_ms: ms(timeout) };
        unsafe { std::ptr::write_unaligned(reqbuf.as_mut_ptr() as *mut BulkReq, req); }
        let mut out = vec![0u8; len];
        let mut ret = 0u32;
        let ok = unsafe {
            DeviceIoControl(self.handle, IOCTL_RT_BULK_IN, reqbuf.as_mut_ptr() as *mut _,
                            reqbuf.len() as u32, out.as_mut_ptr() as *mut _, out.len() as u32,
                            &mut ret, ptr::null_mut())
        };
        if ok == 0 { return Err(last_error()); }
        let n = (ret as usize).min(len);
        data[..n].copy_from_slice(&out[..n]);
        Ok(n)
    }
}
