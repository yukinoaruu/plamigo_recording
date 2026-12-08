use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use hound::{WavSpec, WavWriter, SampleFormat};
use mp3lame_encoder::{Builder as LameBuilder, DualPcm, FlushNoGap, Id3Tag, Quality};
use crate::audio::types::{AudioFormat, TrackMode};

pub const TARGET_SAMPLE_RATE: u32 = 48000;
pub const TARGET_CHANNELS: u16 = 2;

pub enum TrackEncoder {
    Wav(WavWriter<BufWriter<File>>),
    Mp3 {
        encoder: mp3lame_encoder::Encoder,
        writer: BufWriter<File>,
        left_buf: Vec<i16>,
        right_buf: Vec<i16>,
    },
    Opus {
        raw_pcm: Vec<i16>,
        output_path: PathBuf,
    },
}

impl TrackEncoder {
    pub fn new(format: AudioFormat, path: &Path) -> Result<Self, String> {
        match format {
            AudioFormat::Wav => {
                let spec = WavSpec {
                    channels: TARGET_CHANNELS,
                    sample_rate: TARGET_SAMPLE_RATE,
                    bits_per_sample: 16,
                    sample_format: SampleFormat::Int,
                };
                let writer = WavWriter::create(path, spec)
                    .map_err(|e| format!("Failed to create WAV writer at {:?}: {}", path, e))?;
                Ok(TrackEncoder::Wav(writer))
            }
            AudioFormat::Mp3 => {
                let file = File::create(path)
                    .map_err(|e| format!("Failed to create MP3 file at {:?}: {}", path, e))?;
                let writer = BufWriter::new(file);

                let id3 = Id3Tag {
                    title: b"Plamigo Recording",
                    artist: b"Plamigo",
                    album: b"Plamigo Audio",
                    album_art: &[],
                    year: b"2026",
                    comment: b"Recorded with Plamigo",
                };

                let encoder = LameBuilder::new()
                    .ok_or_else(|| "Failed to init LAME builder".to_string())?
                    .with_num_channels(2)
                    .map_err(|e| format!("Failed to set channels: {:?}", e))?
                    .with_sample_rate(TARGET_SAMPLE_RATE)
                    .map_err(|e| format!("Failed to set sample rate: {:?}", e))?
                    .with_brate(mp3lame_encoder::Bitrate::Kbps192)
                    .map_err(|e| format!("Failed to set bitrate: {:?}", e))?
                    .with_quality(Quality::Best)
                    .map_err(|e| format!("Failed to set quality: {:?}", e))?
                    .with_id3_tag(id3)
                    .map_err(|e| format!("Failed to set id3: {:?}", e))?
                    .build()
                    .map_err(|e| format!("Failed to build LAME encoder: {:?}", e))?;

                Ok(TrackEncoder::Mp3 {
                    encoder,
                    writer,
                    left_buf: Vec::with_capacity(4096),
                    right_buf: Vec::with_capacity(4096),
                })
            }
            AudioFormat::Opus => {
                Ok(TrackEncoder::Opus {
                    raw_pcm: Vec::with_capacity(48000 * 2 * 60),
                    output_path: path.to_path_buf(),
                })
            }
        }
    }

    /// Appends interleaved stereo f32 samples [-1.0 .. 1.0]
    pub fn write_stereo_samples(&mut self, samples: &[f32]) -> Result<(), String> {
        match self {
            TrackEncoder::Wav(writer) => {
                for &sample in samples {
                    let clamped = sample.clamp(-1.0, 1.0);
                    let i16_val = (clamped * 32767.0).round() as i16;
                    writer.write_sample(i16_val)
                        .map_err(|e| format!("WAV write error: {}", e))?;
                }
                Ok(())
            }
            TrackEncoder::Mp3 { encoder, writer, left_buf, right_buf } => {
                for chunk in samples.chunks_exact(2) {
                    let l = (chunk[0].clamp(-1.0, 1.0) * 32767.0).round() as i16;
                    let r = (chunk[1].clamp(-1.0, 1.0) * 32767.0).round() as i16;
                    left_buf.push(l);
                    right_buf.push(r);
                }

                if left_buf.len() >= 2048 {
                    let input = DualPcm {
                        left: left_buf.as_slice(),
                        right: right_buf.as_slice(),
                    };
                    let req_size = mp3lame_encoder::max_required_buffer_size(left_buf.len());
                    let mut out_buf = Vec::with_capacity(req_size);

                    let written = encoder.encode(input, out_buf.spare_capacity_mut())
                        .map_err(|e| format!("MP3 encode error: {:?}", e))?;

                    unsafe {
                        out_buf.set_len(written);
                    }

                    writer.write_all(&out_buf)
                        .map_err(|e| format!("MP3 write error: {}", e))?;

                    left_buf.clear();
                    right_buf.clear();
                }
                Ok(())
            }
            TrackEncoder::Opus { raw_pcm, .. } => {
                for &sample in samples {
                    let clamped = sample.clamp(-1.0, 1.0);
                    let i16_val = (clamped * 32767.0).round() as i16;
                    raw_pcm.push(i16_val);
                }
                Ok(())
            }
        }
    }

    pub fn finish(self) -> Result<(), String> {
        match self {
            TrackEncoder::Wav(writer) => {
                writer.finalize().map_err(|e| format!("Failed to finalize WAV: {}", e))?;
                Ok(())
            }
            TrackEncoder::Mp3 { mut encoder, mut writer, left_buf, right_buf } => {
                if !left_buf.is_empty() {
                    let input = DualPcm {
                        left: left_buf.as_slice(),
                        right: right_buf.as_slice(),
                    };
                    let req_size = mp3lame_encoder::max_required_buffer_size(left_buf.len());
                    let mut out_buf = Vec::with_capacity(req_size);
                    let written = encoder.encode(input, out_buf.spare_capacity_mut())
                        .map_err(|e| format!("MP3 encode error on finalize: {:?}", e))?;
                    unsafe { out_buf.set_len(written); }
                    writer.write_all(&out_buf).map_err(|e| format!("MP3 write error: {}", e))?;
                }

                let flush_size = 7200;
                let mut flush_buf = Vec::with_capacity(flush_size);
                let flushed = encoder.flush::<FlushNoGap>(flush_buf.spare_capacity_mut())
                    .map_err(|e| format!("MP3 flush error: {:?}", e))?;
                unsafe { flush_buf.set_len(flushed); }
                writer.write_all(&flush_buf).map_err(|e| format!("MP3 flush write error: {}", e))?;
                writer.flush().map_err(|e| format!("MP3 flush file error: {}", e))?;
                Ok(())
            }
            TrackEncoder::Opus { raw_pcm, output_path } => {
                if raw_pcm.is_empty() {
                    let mut file = File::create(&output_path)
                        .map_err(|e| format!("Failed to create empty Opus file: {}", e))?;
                    file.write_all(&[]).map_err(|e| format!("Write error: {}", e))?;
                    return Ok(());
                }

                let encoded_bytes = ogg_opus::encode::<48000, 2>(&raw_pcm)
                    .map_err(|e| format!("Opus encode error: {:?}", e))?;

                let mut file = File::create(&output_path)
                    .map_err(|e| format!("Failed to open Opus file for writing: {}", e))?;
                file.write_all(&encoded_bytes)
                    .map_err(|e| format!("Failed to write Opus bytes: {}", e))?;
                file.flush().map_err(|e| format!("Opus flush error: {}", e))?;
                Ok(())
            }
        }
    }
}

pub struct MultiTrackWriter {
    pub mic_encoder: Option<TrackEncoder>,
    pub system_encoder: Option<TrackEncoder>,
    pub mixed_encoder: Option<TrackEncoder>,
    pub mic_file_path: Option<PathBuf>,
    pub system_file_path: Option<PathBuf>,
    pub mixed_file_path: Option<PathBuf>,
    pub mic_gain: f32,
    pub system_gain: f32,
}

impl MultiTrackWriter {
    pub fn new(
        dir: &Path,
        prefix: &str,
        format: AudioFormat,
        track_mode: TrackMode,
        mic_gain_db: f32,
        system_gain_db: f32,
    ) -> Result<Self, String> {
        let ext = format.extension();
        let mic_path = dir.join(format!("{}_mic.{}", prefix, ext));
        let system_path = dir.join(format!("{}_system.{}", prefix, ext));
        let mixed_path = dir.join(format!("{}_mixed.{}", prefix, ext));

        let mic_gain = 10.0f32.powf(mic_gain_db / 20.0);
        let system_gain = 10.0f32.powf(system_gain_db / 20.0);

        let (mic_enc, sys_enc, mix_enc) = match track_mode {
            TrackMode::Separate => {
                let m = TrackEncoder::new(format, &mic_path)?;
                let s = TrackEncoder::new(format, &system_path)?;
                (Some(m), Some(s), None)
            }
            TrackMode::Mixed => {
                let mix = TrackEncoder::new(format, &mixed_path)?;
                (None, None, Some(mix))
            }
            TrackMode::All => {
                let m = TrackEncoder::new(format, &mic_path)?;
                let s = TrackEncoder::new(format, &system_path)?;
                let mix = TrackEncoder::new(format, &mixed_path)?;
                (Some(m), Some(s), Some(mix))
            }
        };

        Ok(Self {
            mic_encoder: mic_enc,
            system_encoder: sys_enc,
            mixed_encoder: mix_enc,
            mic_file_path: if track_mode != TrackMode::Mixed { Some(mic_path) } else { None },
            system_file_path: if track_mode != TrackMode::Mixed { Some(system_path) } else { None },
            mixed_file_path: if track_mode != TrackMode::Separate { Some(mixed_path) } else { None },
            mic_gain,
            system_gain,
        })
    }

    /// Pushes stereo frames, applies gains in dB, and writes according to chosen track mode
    pub fn write_frames(&mut self, mic_stereo: &[f32], system_stereo: &[f32]) -> Result<(), String> {
        let len = mic_stereo.len().min(system_stereo.len());

        // Process mic with gain
        let gained_mic: Vec<f32> = mic_stereo.iter().map(|&s| {
            let v = s * self.mic_gain;
            if v > 1.0 { 1.0 } else if v < -1.0 { -1.0 } else { v }
        }).collect();

        // Process system with gain
        let gained_sys: Vec<f32> = system_stereo.iter().map(|&s| {
            let v = s * self.system_gain;
            if v > 1.0 { 1.0 } else if v < -1.0 { -1.0 } else { v }
        }).collect();

        if let Some(enc) = self.mic_encoder.as_mut() {
            enc.write_stereo_samples(&gained_mic)?;
        }

        if let Some(enc) = self.system_encoder.as_mut() {
            enc.write_stereo_samples(&gained_sys)?;
        }

        if let Some(enc) = self.mixed_encoder.as_mut() {
            let mut mixed = Vec::with_capacity(len);
            for i in 0..len {
                let m = gained_mic[i];
                let s = gained_sys[i];
                let raw = (m + s) * 0.7; // gentle mix blend
                let saturated = if raw > 1.0 {
                    1.0
                } else if raw < -1.0 {
                    -1.0
                } else {
                    raw
                };
                mixed.push(saturated);
            }
            enc.write_stereo_samples(&mixed)?;
        }

        Ok(())
    }

    pub fn finish(self) -> Result<(), String> {
        if let Some(enc) = self.mic_encoder {
            enc.finish()?;
        }
        if let Some(enc) = self.system_encoder {
            enc.finish()?;
        }
        if let Some(enc) = self.mixed_encoder {
            enc.finish()?;
        }
        Ok(())
    }
}
