#![allow(dead_code)]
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
mod eapol_convert;
mod assoc_pmkid;
mod client_scan;
mod process_util;
mod wpa3;
mod wsl;
mod usb_raw;
mod usb_raw_rx;
pub mod linux_engine;
mod app_config;
mod keyspace;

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
            commands::pmkid_capture,
            commands::pmkid_convert,
            commands::pmkid_crack,
            commands::wifi_interface_status,
            commands::list_attack_processes,
            commands::kill_attack_process,
            commands::crack_handshake,
            // tool detection
            tools_detect::detect_tools,
            tools_detect::find_tool_cmd,
            tools_detect::check_tool,
            // wifi adapter / chipset
            wifi_adapter::detect_adapters,
            wifi_adapter::set_monitor_mode,
            wifi_adapter::set_managed_mode,

            // modo monitor nativo NPcap
            // captura nativa Npcap (wpcap.dll, sin binarios externos)
            capture::capture_until_eapol,
            capture::check_injection_capability,
            // pcap converter nativo (reemplaza hcxpcapngtool)
            pcap_convert::pcap_to_22000,
            pmf::parse_pmf,
            eapol_convert::convert_ethernet_eapol,
            assoc_pmkid::convert_assoc_pmkid,
            client_scan::detect_clients,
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
            connect::wifi_disconnect,
            keygen::keygen_detect,
            keygen::keygen_run,
            keygen::thomson_run,
            // background + cancel
            commands::cancel_attack,
            commands::cleanup_temp_files,
            app_config::get_app_config,
            // puente WSL2 (motor RF dual, ROADMAP_WSL2 Fase 5)
            wsl::wsl_exec,
            wsl::wsl_attach,
            wsl::wsl_detach,
            wsl::wsl_is_available,
            wsl::wsl_health,
            wsl::wsl_pmkid_stream,
            wsl::wsl_airodump_stream,
            wsl::wsl_deauth_stream,
            wsl::wsl_pmkid_capture,
            wsl::wsl_airodump,
            wsl::wsl_wash,
            wsl::wsl_deauth,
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
            linux_engine::linux_engine_status,
            linux_engine::linux_set_antenna,
            linux_engine::linux_scan_networks,
            linux_engine::linux_wps_scan,
            linux_engine::linux_clients_scan,
            linux_engine::linux_airplay,
            linux_engine::linux_capture_pcap,
            linux_engine::linux_crack_aircrack,
            linux_engine::linux_reaver,
            linux_engine::linux_reaver_auto,
            linux_engine::linux_bully,
            linux_engine::linux_bully_auto,
            linux_engine::linux_pixiewps,
            linux_engine::linux_pixiewps_auto,
            linux_engine::linux_tools_check,
            linux_engine::linux_cancel,
            linux_engine::export_console_log,
        ])
        .setup(|app| {
            linux_engine::set_app_handle(app.handle().clone());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
