use crate::audio::encoder::TARGET_SAMPLE_RATE;

/// Resamples and converts arbitrary channel layout (mono/stereo) into 48000Hz interleaved stereo [L, R, L, R, ...]
pub struct ChannelResampler {
    in_sample_rate: u32,
    in_channels: u16,
    // Fractional phase accumulator for linear resampling
    phase: f64,
    last_frame: [f32; 2],
}

impl ChannelResampler {
    pub fn new(in_sample_rate: u32, in_channels: u16) -> Self {
        Self {
            in_sample_rate,
            in_channels: in_channels.max(1),
            phase: 0.0,
            last_frame: [0.0, 0.0],
        }
    }

    /// Process input samples into 48,000 Hz interleaved stereo output buffer
    pub fn process(&mut self, input: &[f32], output: &mut Vec<f32>) {
        if input.is_empty() {
            return;
        }

        let channels = self.in_channels as usize;
        let num_in_frames = input.len() / channels;
        if num_in_frames == 0 {
            return;
        }

        // Fast path: if already 48,000 Hz and stereo
        if self.in_sample_rate == TARGET_SAMPLE_RATE && self.in_channels == 2 {
            output.extend_from_slice(input);
            self.last_frame = [input[input.len() - 2], input[input.len() - 1]];
            return;
        }

        // Fast path: if 48,000 Hz mono
        if self.in_sample_rate == TARGET_SAMPLE_RATE && self.in_channels == 1 {
            output.reserve(input.len() * 2);
            for &s in input {
                output.push(s);
                output.push(s);
            }
            if let Some(&last) = input.last() {
                self.last_frame = [last, last];
            }
            return;
        }

        // Linear interpolation resampler from `in_sample_rate` to `TARGET_SAMPLE_RATE`
        let ratio = self.in_sample_rate as f64 / TARGET_SAMPLE_RATE as f64;
        let mut curr_frame = [0.0f32; 2];

        while self.phase < num_in_frames as f64 {
            let idx = self.phase.floor() as usize;
            let frac = (self.phase - idx as f64) as f32;

            // Frame 0
            let f0 = if idx == 0 {
                self.last_frame
            } else {
                let base = (idx - 1) * channels;
                if channels == 1 {
                    [input[base], input[base]]
                } else {
                    [input[base], input[base + 1]]
                }
            };

            // Frame 1
            let f1 = {
                let base = idx * channels;
                if channels == 1 {
                    [input[base], input[base]]
                } else {
                    [input[base], input[base + 1]]
                }
            };

            curr_frame[0] = f0[0] + frac * (f1[0] - f0[0]);
            curr_frame[1] = f0[1] + frac * (f1[1] - f0[1]);

            output.push(curr_frame[0]);
            output.push(curr_frame[1]);

            self.phase += ratio;
        }

        self.phase -= num_in_frames as f64;
        let last_base = (num_in_frames - 1) * channels;
        if channels == 1 {
            self.last_frame = [input[last_base], input[last_base]];
        } else {
            self.last_frame = [input[last_base], input[last_base + 1]];
        }
    }
}

/// Computes RMS and Peak level from an interleaved buffer, normalized to 0.0 - 1.0 and dB
pub fn compute_level(samples: &[f32]) -> (f32, f32) {
    if samples.is_empty() {
        return (0.0, -60.0);
    }

    let mut sum_squares = 0.0f32;
    let mut peak = 0.0f32;

    for &s in samples {
        let abs = s.abs();
        if abs > peak {
            peak = abs;
        }
        sum_squares += s * s;
    }

    let rms = (sum_squares / samples.len() as f32).sqrt();
    let norm = (peak * 0.7 + rms * 0.3).min(1.0);

    let db = if norm > 1e-4 {
        20.0 * norm.log10()
    } else {
        -60.0
    };

    (norm, db.max(-60.0).min(0.0))
}

