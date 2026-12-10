mod commands;
pub mod capture;
mod connect;
mod crack;
mod crack_plan;
mod crack_ledger;
mod eviltwin;
mod keygen;
mod pwnagotchi_kit;
mod profiler;
mod tools_detect;
mod wifi_adapter;
mod monitor_mode;
pub mod pcap_convert;
mod pmf;
mod dictionary;
mod ia_memory;
mod eapol_convert;
mod assoc_pmkid;
mod client_scan;
mod process_util;
mod wpa3;
mod wsl;
mod usb_raw;
mod usb_raw_rx;
mod lab_config;

use std::collections::HashMap;
use std::sync::Mutex;
use tauri_plugin_shell::process::CommandChild;

/// Emite stdout+stderr troceados como eventos attack-progress (wrapper para
/// wsl::wsl_stream_run; reutiliza emit_chunked de commands).
pub(crate) fn emit_stream(app: &tauri::AppHandle, id: &str, out: &str, err: &str) {
    commands::emit_chunked(app, id, "stdout", out);
    commands::emit_chunked(app, id, "stderr", err);
}

pub struct AppState {
    pub running_attacks: Mutex<HashMap<String, CommandChild>>,
    /// Generación por attack_id: cada lanzamiento incrementa la suya. El
    /// watchdog y la limpieza al terminar solo actúan si la generación
    /// sigue siendo la del lanzamiento (un watchdog viejo no puede matar
    /// una ejecución posterior que reutiliza el mismo id).
    pub run_generations: Mutex<HashMap<String, u64>>,
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()        .plugin(tauri_plugin_shell::init())
        .manage(AppState {
            running_attacks: Mutex::new(HashMap::new()),
            run_generations: Mutex::new(HashMap::new()),
        })
        .invoke_handler(tauri::generate_handler![
            // UAC / entorno
            commands::is_elevated,
            // commands
            commands::scan_wifi,
            commands::pmkid_capture,
            commands::pmkid_convert,
            commands::pmkid_crack,
            commands::wps_pin_bruteforce,
            commands::wps_pbc_attack,
            commands::scan_airodump,
            commands::wifi_interface_status,
            commands::list_attack_processes,
            commands::kill_attack_process,
            commands::capture_handshake,
            commands::crack_handshake,
            commands::deauth_inject,
            commands::disassoc_inject,
            commands::arp_replay_inject,
            commands::beacon_flood,
            commands::chopchop_inject,
            commands::rogue_ap,
            commands::injection_test,
            commands::fakeauth_inject,
            commands::wps_pixiedust,
            commands::wash_scan,
            commands::wash_scan_bg,
            commands::wps_bruteforce_reaver,
            commands::wps_bruteforce_reaver_bg,
            commands::cafe_latte_attack,
            commands::interactive_inject,
            commands::fragment_inject,
            // tool detection
            tools_detect::detect_tools,
            tools_detect::find_tool_cmd,
            tools_detect::check_tool,
            // wifi adapter / chipset
            wifi_adapter::detect_adapters,
            wifi_adapter::set_monitor_mode,
            wifi_adapter::set_managed_mode,

            // modo monitor nativo NPcap
            monitor_mode::activate_monitor,
            monitor_mode::restore_managed,
            monitor_mode::set_monitor_channel,
            monitor_mode::set_monitor_freq,
            monitor_mode::verify_channel_rf,
            monitor_mode::monitor_status,
            // captura nativa Npcap (wpcap.dll, sin binarios externos)
            capture::native_capture,
            capture::capture_until_eapol,
            capture::check_injection_capability,
            // pcap converter nativo (reemplaza hcxpcapngtool)
            pcap_convert::pcap_to_22000,
            pmf::parse_pmf,
            dictionary::generate_dictionary,
            dictionary::generate_dictionary_ai,
            ia_memory::ia_memory_add,
            ia_memory::ia_memory_list,
            ia_memory::ia_memory_clear,
            eapol_convert::convert_ethernet_eapol,
            assoc_pmkid::convert_assoc_pmkid,
            client_scan::detect_clients,
            client_scan::scan_clients_all,
            client_scan::clients_scan_cancel,
            // perfilador de objetivo (solo lectura)
            profiler::profile_target,
            // estrategia de crack (hashcat -m 22000, corre en Windows)
            crack::inspect_hash,
            crack::filter_hash,
            crack::list_crack_assets,
            crack::crack_backend_check,
            crack::crack_custom,
            crack_plan::crack_plan_preview,
            crack_plan::crack_plan_run_bg,
            crack_plan::crack_plan_cancel,
            crack_plan::crack_ledger_clear,
            crack_plan::crack_bruteforce_digits,
            crack_plan::crack_bruteforce_cancel,
            pwnagotchi_kit::gen_pwnagotchi_kit,
            // WPA3: auditoría + rogue conf (sin ejecución en Windows)
            wpa3::wpa3_audit,
            wpa3::gen_rogue_conf,
            // Evil Twin: kit + verificación de 1 candidato (hashcat local)
            eviltwin::gen_eviltwin_kit,
            eviltwin::verify_candidate,
            // Conexión a la red atacada: perfil netsh + keygen Comtrend
            connect::wifi_connect,
            // RETIRADO 2026-12-03: wifi_probe_trigger (connect.rs) — cliente
            // falso, M2 no crackeable. No registrar de nuevo.
            connect::wifi_reset_admin,
            connect::wifi_disconnect,
            keygen::keygen_detect,
            keygen::keygen_run,
            keygen::thomson_run,
            // background + cancel
            commands::cancel_attack,
            commands::pmkid_capture_bg,
            commands::capture_handshake_bg,
            commands::scan_airodump_bg,
            commands::wps_pin_bruteforce_bg,
            commands::wps_pbc_attack_bg,
            commands::wps_pixiedust_bg,
            commands::cleanup_temp_files,
            commands::ollama_check,
            lab_config::get_lab_config,
            commands::ollama_chat,
            commands::ollama_tools,
            // puente WSL2 (motor RF dual, ROADMAP_WSL2 Fase 5)
            wsl::wsl_exec,
            wsl::wsl_attach,
            wsl::wsl_detach,
            wsl::wsl_from_win,
            wsl::wsl_to_win,
            wsl::wsl_is_available,
            wsl::wsl_health,
            wsl::wsl_pmkid_stream,
            wsl::wsl_airodump_stream,
            wsl::wsl_deauth_stream,
            wsl::wsl_pmkid_capture,
            wsl::wsl_airodump,
            wsl::wsl_wash,
            wsl::wsl_deauth,
            wsl::wsl_reaver,
            wsl::wsl_kill,
            // VirtualHere: transporte USB alternativo a usbipd (Fase 6b)
            wsl::vh_server_check,
            wsl::vh_provision,
            wsl::vh_daemon,
            wsl::vh_hub_add,
            wsl::vh_list,
            wsl::vh_use,
            wsl::vh_stop,
            wsl::vh_rf_check,
            // TX por USB crudo RT3070 (WinUSB, sin Npcap) — hito 2026-09-22
            usb_raw::usb_raw_status,
            usb_raw::usb_raw_init,
            usb_raw::usb_raw_tx_beacon,
            usb_raw::usb_raw_deauth,
            usb_raw::usb_raw_sniff,
            usb_raw::usb_raw_sniff_bg,
            usb_raw::usb_raw_restore,
            usb_raw::usb_raw_prepare,
            usb_raw::aic_vendor_restore,
            usb_raw::usb_raw_diag,
            usb_raw::usb_raw_scan,
            usb_raw::usb_raw_tx_preflight,
            usb_raw::usb_raw_assoc,
            usb_raw::aic_deauth,
            usb_raw::aic_handshake,
            usb_raw::aic_scan_clients,
            usb_raw::aic_mon_capture,
            usb_raw::aic_wps_scan,
            usb_raw_rx::usb_raw_rx,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
