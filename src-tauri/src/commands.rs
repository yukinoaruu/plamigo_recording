use tauri::State;
use crate::audio::devices::list_audio_devices;
use crate::audio::engine::AudioEngine;
use crate::audio::types::{AudioLevels, DeviceList, RecordingResult, StartRecordingOptions};

#[tauri::command]
pub fn get_audio_devices() -> DeviceList {
    list_audio_devices()
}

#[tauri::command]
pub fn get_default_save_dir() -> String {
    if let Some(audio_dir) = dirs::audio_dir() {
        let plamigo_dir = audio_dir.join("PlamigoRecordings");
        let _ = std::fs::create_dir_all(&plamigo_dir);
        return plamigo_dir.to_string_lossy().to_string();
    }
    if let Some(home_dir) = dirs::home_dir() {
        let plamigo_dir = home_dir.join("Music").join("PlamigoRecordings");
        let _ = std::fs::create_dir_all(&plamigo_dir);
        return plamigo_dir.to_string_lossy().to_string();
    }
    std::env::current_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| ".".to_string())
}

#[tauri::command]
pub fn start_recording(
    engine: State<'_, AudioEngine>,
    options: StartRecordingOptions,
) -> Result<(), String> {
    engine.start(options)
}

#[tauri::command]
pub fn stop_recording(engine: State<'_, AudioEngine>) -> Result<RecordingResult, String> {
    engine.stop()
}

#[tauri::command]
pub fn toggle_pause_recording(engine: State<'_, AudioEngine>) -> Result<bool, String> {
    engine.toggle_pause()
}

#[tauri::command]
pub fn is_recording(engine: State<'_, AudioEngine>) -> bool {
    engine.is_recording()
}

#[tauri::command]
pub fn is_paused(engine: State<'_, AudioEngine>) -> bool {
    engine.is_paused()
}

#[tauri::command]
pub fn start_monitoring(engine: State<'_, AudioEngine>) {
    engine.start_monitoring();
}

#[tauri::command]
pub fn stop_monitoring(engine: State<'_, AudioEngine>) {
    engine.stop_monitoring();
}

#[tauri::command]
pub fn get_audio_levels(engine: State<'_, AudioEngine>) -> AudioLevels {
    engine.get_levels()
}

#[tauri::command]
pub fn toggle_mic_mute(engine: State<'_, AudioEngine>) -> bool {
    engine.toggle_mic_mute()
}

#[tauri::command]
pub fn is_mic_muted(engine: State<'_, AudioEngine>) -> bool {
    engine.is_mic_muted()
}

#[tauri::command]
pub fn check_system_audio_permission() -> bool {
    #[cfg(target_os = "macos")]
    {
        unsafe { crate::audio::sck_macos::macos_sck::sck_has_permission() }
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

#[tauri::command]
pub fn request_system_audio_permission() -> bool {
    #[cfg(target_os = "macos")]
    {
        unsafe { crate::audio::sck_macos::macos_sck::sck_request_permission() }
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

#[tauri::command]
pub fn open_privacy_settings() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
            .spawn()
            .map_err(|e| format!("Failed to open Settings: {}", e))?;
    }
    Ok(())
}

#[tauri::command]
pub fn open_folder(path: String) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&path)
            .spawn()
            .map_err(|e| format!("Failed to open folder: {}", e))?;
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&path)
            .spawn()
            .map_err(|e| format!("Failed to open folder: {}", e))?;
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(&path)
            .spawn()
            .map_err(|e| format!("Failed to open folder: {}", e))?;
    }
    Ok(())
}
