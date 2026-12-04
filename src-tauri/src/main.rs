// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// UAC una sola vez por ejecucion (release): si la app no es admin, se relanza
// a si misma elevada (mismo usuario) y este proceso termina. Así todos los
// ataques (aic_handshake, rebind WinUSB, scripts) heredan el token elevado y
// no vuelven a pedir UAC en toda la sesion.
#[cfg(all(windows, not(debug_assertions)))]
mod elevate {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    #[link(name = "shell32")]
    extern "system" {
        fn IsUserAnAdmin() -> i32;
        fn ShellExecuteW(
            hwnd: isize,
            lpoperation: *const u16,
            lpfile: *const u16,
            lpparameters: *const u16,
            lpdirectory: *const u16,
            nshowcmd: i32,
        ) -> isize;
    }

    fn wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    pub fn is_admin() -> bool {
        unsafe { IsUserAnAdmin() != 0 }
    }

    /// Lanza la app elevada con `--elevated`. true = se lanzo (hay que salir).
    pub fn relaunch() -> bool {
        let Ok(exe) = std::env::current_exe() else { return false };
        let file = wide(exe.as_os_str());
        let op = wide(OsStr::new("runas"));
        let params = wide(OsStr::new("--elevated"));
        // CWD = carpeta del exe (los comandos resuelven rutas desde ahi).
        let dir = wide(exe.parent().unwrap_or(Path::new(".")).as_os_str());
        let r = unsafe {
            ShellExecuteW(0, op.as_ptr(), file.as_ptr(), params.as_ptr(), dir.as_ptr(), 1)
        };
        r as usize > 32 // >32 = exito (SE_ERR_* son <= 32)
    }
}

fn main() {
    env_logger::init();
    #[cfg(all(windows, not(debug_assertions)))]
    {
        let opt_out = std::env::var("UIFIPILL_NO_ELEVATE").map(|v| v == "1").unwrap_or(false);
        let relaunched = std::env::args().any(|a| a == "--elevated");
        // Sin bucle: si ya venimos de un relanzamiento o el usuario cancelo el
        // UAC (relaunch()=false) se arranca sin admin, como antes.
        if !opt_out && !relaunched && !elevate::is_admin() && elevate::relaunch() {
            return;
        }
    }
    uifipill_lib::run();
}
