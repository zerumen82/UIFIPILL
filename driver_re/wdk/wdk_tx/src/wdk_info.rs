// Sonda mínima: abre \\.\rt3070raw y consulta IOCTL_RT_GET_INFO.
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr;

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(name: *const u16, access: u32, share: u32, sec: *mut std::ffi::c_void,
                   disp: u32, flags: u32, tmpl: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn DeviceIoControl(h: *mut std::ffi::c_void, code: u32,
                       in_buf: *mut std::ffi::c_void, in_len: u32,
                       out_buf: *mut std::ffi::c_void, out_len: u32,
                       ret: *mut u32, ovl: *mut std::ffi::c_void) -> i32;
    fn GetLastError() -> u32;
    fn CloseHandle(h: *mut std::ffi::c_void) -> i32;
}

#[repr(C)]
#[derive(Default)]
struct Info { out_ready: u32, in_ready: u32, vid: u32, pid: u32 }

fn main() {
    let path: Vec<u16> = OsStr::new(r"\\.\rt3070raw").encode_wide().chain(Some(0)).collect();
    let h = unsafe { CreateFileW(path.as_ptr(), 0xC0000000, 0, ptr::null_mut(), 3, 0x80, ptr::null_mut()) };
    if h as isize == -1 {
        println!("CreateFile FAIL win32={}", unsafe { GetLastError() });
        return;
    }
    let mut info = Info::default();
    let mut ret = 0u32;
    let ok = unsafe {
        DeviceIoControl(h, 0x0022200c, ptr::null_mut(), 0,
                        &mut info as *mut _ as *mut _, std::mem::size_of::<Info>() as u32,
                        &mut ret, ptr::null_mut())
    };
    println!("IOCTL_GET_INFO ok={} err={} ret={}", ok, unsafe { GetLastError() }, ret);
    println!("bulk_out={} bulk_in={} vid={:04x} pid={:04x}",
             info.out_ready, info.in_ready, info.vid, info.pid);
    unsafe { CloseHandle(h); }
}
