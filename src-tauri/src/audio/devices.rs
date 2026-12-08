use cpal::traits::{DeviceTrait, HostTrait};
use crate::audio::types::{DeviceDescriptor, DeviceList};

pub fn is_loopback_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("loopback")
        || lower.contains("blackhole")
        || lower.contains("soundflower")
        || lower.contains("virtual")
        || lower.contains("stereo mix")
        || lower.contains("what u hear")
        || lower.contains("cable output")
}

pub fn list_audio_devices() -> DeviceList {
    let host = cpal::default_host();

    let mut microphones = Vec::new();
    let mut system_audio = Vec::new();

    let default_in_name = host.default_input_device().and_then(|d| d.name().ok());
    let _default_out_name = host.default_output_device().and_then(|d| d.name().ok());

    // 1. Enumerate input devices
    if let Ok(input_devices) = host.input_devices() {
        for dev in input_devices {
            if let Ok(name) = dev.name() {
                let is_default = default_in_name.as_deref() == Some(&name);
                let is_loop = is_loopback_name(&name);

                let descriptor = DeviceDescriptor {
                    id: name.clone(),
                    name: name.clone(),
                    is_default,
                    is_loopback: is_loop,
                };

                if is_loop {
                    system_audio.push(descriptor);
                } else {
                    microphones.push(descriptor);
                }
            }
        }
    }

    // 2. On Windows: Default Output Audio
    #[cfg(target_os = "windows")]
    {
        if let Some(out_name) = &_default_out_name {
            system_audio.insert(0, DeviceDescriptor {
                id: "__wasapi_default_loopback__".to_string(),
                name: format!("🔊 Системный звук ({})", out_name),
                is_default: true,
                is_loopback: true,
            });
        }
    }

    // 3. On macOS: Native System Audio
    #[cfg(target_os = "macos")]
    {
        system_audio.insert(0, DeviceDescriptor {
            id: "__macos_sck__".to_string(),
            name: "🔊 Системный звук по умолчанию".to_string(),
            is_default: true,
            is_loopback: true,
        });
    }

    let default_mic = microphones
        .iter()
        .find(|d| d.is_default)
        .or_else(|| microphones.first())
        .map(|d| d.id.clone());

    let default_sys = system_audio
        .iter()
        .find(|d| d.id == "__macos_sck__" || d.id == "__wasapi_default_loopback__")
        .or_else(|| system_audio.first())
        .map(|d| d.id.clone());

    DeviceList {
        microphones,
        system_audio,
        default_microphone: default_mic,
        default_system_audio: default_sys,
    }
}
