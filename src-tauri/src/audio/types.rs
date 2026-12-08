use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioFormat {
    Wav,
    Mp3,
    Opus,
}

impl AudioFormat {
    pub fn extension(&self) -> &'static str {
        match self {
            AudioFormat::Wav => "wav",
            AudioFormat::Mp3 => "mp3",
            AudioFormat::Opus => "opus",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackMode {
    Separate, // Only mic and system files
    Mixed,    // Only single mixed file
    All,      // Both separate files and mixed file (3 files)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceDescriptor {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub is_loopback: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AudioLevels {
    pub mic: f32,       // 0.0 to 1.0 (linear/normalized)
    pub system: f32,    // 0.0 to 1.0 (linear/normalized)
    pub mic_db: f32,    // -60 dB to 0 dB
    pub system_db: f32, // -60 dB to 0 dB
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceList {
    pub microphones: Vec<DeviceDescriptor>,
    pub system_audio: Vec<DeviceDescriptor>,
    pub default_microphone: Option<String>,
    pub default_system_audio: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartRecordingOptions {
    pub microphone_id: Option<String>,
    pub system_audio_id: Option<String>,
    pub format: AudioFormat,
    #[serde(default = "default_track_mode")]
    pub track_mode: TrackMode,
    #[serde(default)]
    pub mic_gain_db: f32,    // -20 dB to +20 dB
    #[serde(default)]
    pub system_gain_db: f32, // -20 dB to +20 dB
    pub output_dir: String,
}

fn default_track_mode() -> TrackMode {
    TrackMode::All
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordingResult {
    pub session_dir: String,
    pub mixed_file: Option<String>,
    pub mic_file: Option<String>,
    pub system_file: Option<String>,
    pub duration_seconds: f64,
    pub format: AudioFormat,
    pub track_mode: TrackMode,
}
