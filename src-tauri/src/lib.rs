pub mod audio;
pub mod commands;

use audio::engine::AudioEngine;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let audio_engine = AudioEngine::new();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(audio_engine)
        .invoke_handler(tauri::generate_handler![
            commands::get_audio_devices,
            commands::get_default_save_dir,
            commands::start_recording,
            commands::stop_recording,
            commands::toggle_pause_recording,
            commands::is_recording,
            commands::is_paused,
            commands::toggle_mic_mute,
            commands::is_mic_muted,
            commands::start_monitoring,
            commands::stop_monitoring,
            commands::get_audio_levels,
            commands::check_system_audio_permission,
            commands::request_system_audio_permission,
            commands::open_privacy_settings,
            commands::open_folder,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
