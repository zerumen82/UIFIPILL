use std::mem::size_of;
use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Devices::Usb::*;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Storage::FileSystem::*;

fn build_msg(id: u16, dest: u16, src: u16, params: &[u8]) -> Vec<u8> {
    let plen = params.len() as u16;
    let m_len = 16u32 + plen as u32;
    let mut b = Vec::with_capacity(m_len as usize);
    b.extend_from_slice(&((m_len - 4) as u16).to_le_bytes());
    b.extend_from_slice(&[0x11, 0x00]);
    b.extend_from_slice(&[0u8; 4]);
    b.extend_from_slice(&id.to_le_bytes());
    b.extend_from_slice(&dest.to_le_bytes());
    b.extend_from_slice(&src.to_le_bytes());
    b.extend_from_slice(&plen.to_le_bytes());
    b.extend_from_slice(params);
    b
}

fn main() {
    let msg = build_msg(0x0400, 1, 100, &0x4050_0000u32.to_le_bytes());
    println!("msg {} bytes: {}", msg.len(), hex(&msg));

    let guid = GUID_DEVINTERFACE_USB_DEVICE;
    let hdev = unsafe {
        SetupDiGetClassDevsW(Some(&guid), None, None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE)
    }
    .expect("SetupDiGetClassDevsW");
    let mut path_found: Option<String> = None;
    for i in 0..128u32 {
        let mut did = SP_DEVICE_INTERFACE_DATA {
            cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            ..Default::default()
        };
        let ok = unsafe { SetupDiEnumDeviceInterfaces(hdev, None, &guid, i, &mut did) };
        if ok.is_err() { break; }
        let mut required: u32 = 0;
        unsafe {
            let _ = SetupDiGetDeviceInterfaceDetailW(hdev, &did, None, 0, Some(&mut required), None);
        }
        if required == 0 { continue; }
        let mut buf = vec![0u8; required as usize];
        let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
        unsafe { (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32; }
        let ok = unsafe {
            SetupDiGetDeviceInterfaceDetailW(hdev, &did, Some(detail), required, None, None)
        };
        if ok.is_err() { continue; }
        let path_ptr = unsafe { (*detail).DevicePath.as_ptr() };
        let path = unsafe { PCWSTR(path_ptr).to_string().unwrap_or_default() };
        if path.to_lowercase().contains("vid_a69c") && path.to_lowercase().contains("pid_8d80") {
            path_found = Some(path);
            break;
        }
    }
    let path = match path_found {
        Some(p) => p,
        None => { println!("no se encontro interfaz WinUSB 8D80"); return; }
    };
    println!("path: {path}");

    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let handle = unsafe {
        windows::Win32::Storage::FileSystem::CreateFileW(
            PCWSTR(wide.as_ptr()),
            GENERIC_READ.0 | GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OVERLAPPED,
            None,
        )
    }
    .expect("CreateFileW");
    println!("CreateFile OK");

    let mut iface = WINUSB_INTERFACE_HANDLE::default();
    unsafe { WinUsb_Initialize(handle, &mut iface) }.expect("WinUsb_Initialize");
    println!("WinUsb_Initialize OK");

    let (epo, epi) = (0x01u8, 0x82u8);
    let raw: u8 = 0;
    unsafe { WinUsb_SetPipePolicy(iface, epo, RAW_IO, 1, &raw as *const _ as *const _) }.expect("RAW_IO=false");
    let short: u8 = 1;
    unsafe { WinUsb_SetPipePolicy(iface, epo, SHORT_PACKET_TERMINATE, 1, &short as *const _ as *const _) }.expect("SHORT_PACKET_TERMINATE");
    let stall: u8 = 1;
    unsafe { WinUsb_SetPipePolicy(iface, epo, AUTO_CLEAR_STALL, 1, &stall as *const _ as *const _) }.expect("AUTO_CLEAR_STALL");
    let to: u32 = 2000;
    unsafe { WinUsb_SetPipePolicy(iface, epo, PIPE_TRANSFER_TIMEOUT, 4, &to as *const _ as *const _) }.expect("timeout out");
    unsafe { WinUsb_ResetPipe(iface, epo) }.expect("ResetPipe");
    println!("RAW_IO=FALSE + SHORT_PACKET_TERMINATE=TRUE + AUTO_CLEAR_STALL + ResetPipe + timeout 2000ms (EP {epo:#04x}/{epi:#04x})");

    let mut written: u32 = 0;
    let w = unsafe {
        windows::Win32::Devices::Usb::WinUsb_WritePipe(iface, epo, &msg, Some(&mut written), None)
    };
    match w {
        Ok(()) => println!("WinUsb_WritePipe OK, written={written}"),
        Err(e) => println!("WinUsb_WritePipe ERR: {e}"),
    }

    let mut buf = vec![0u8; 1024];
    let mut read: u32 = 0;
    let r = unsafe {
        windows::Win32::Devices::Usb::WinUsb_ReadPipe(iface, epi, Some(buf.as_mut_slice()), Some(&mut read), None)
    };
    match r {
        Ok(()) => println!("WinUsb_ReadPipe OK, read={read}: {}", hex(&buf[..read as usize])),
        Err(e) => println!("WinUsb_ReadPipe ERR: {e}"),
    }

    unsafe { let _ = CloseHandle(handle); }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join("")
}
