//! HarmonyOS native media specifications for `OH_AudioStream` (OHAudio)
//! and `OH_Vibrator` (haptics), replacing CoreAudio/CoreHaptics daemon hops.

/// PCM sample format mapped to `OH_AudioStream_SampleFormat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioSampleFormat {
    U8,
    S16Le,
    S24Le,
    S32Le,
    F32Le,
}

impl AudioSampleFormat {
    /// Returns the number of bytes per single-channel sample.
    pub const fn bytes_per_sample(self) -> u32 {
        match self {
            Self::U8 => 1,
            Self::S16Le => 2,
            Self::S24Le => 3,
            Self::S32Le | Self::F32Le => 4,
        }
    }
}

/// Stream usage category mapped to `OH_AudioStream_Usage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioStreamUsage {
    Media,
    VoiceCommunication,
    Game,
    Alarm,
}

/// Latency mode mapped to `OH_AudioStream_LatencyMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioLatencyMode {
    Normal,
    Fast,
}

/// `OH_AudioStream` PCM configuration tuned for low-latency playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HmosAudioSpec {
    pub sample_rate_hz: u32,
    pub channel_count: u32,
    pub sample_format: AudioSampleFormat,
    pub buffer_frames: u32,
    pub latency_mode: AudioLatencyMode,
    pub usage: AudioStreamUsage,
}

impl HmosAudioSpec {
    /// Low-latency 48 kHz stereo float32 specification (`192` frames = `4.0 ms` per buffer).
    pub const fn low_latency_default() -> Self {
        Self {
            sample_rate_hz: 48_000,
            channel_count: 2,
            sample_format: AudioSampleFormat::F32Le,
            buffer_frames: 192,
            latency_mode: AudioLatencyMode::Fast,
            usage: AudioStreamUsage::Game,
        }
    }

    /// Voice-communication 16 kHz mono S16LE specification (`320` frames = `20.0 ms`).
    pub const fn voice_default() -> Self {
        Self {
            sample_rate_hz: 16_000,
            channel_count: 1,
            sample_format: AudioSampleFormat::S16Le,
            buffer_frames: 320,
            latency_mode: AudioLatencyMode::Fast,
            usage: AudioStreamUsage::VoiceCommunication,
        }
    }

    /// Bytes per interleaved audio frame (`channel_count * bytes_per_sample`).
    pub const fn bytes_per_frame(&self) -> u32 {
        self.channel_count
            .saturating_mul(self.sample_format.bytes_per_sample())
    }

    /// Total buffer size in bytes for one `OH_AudioStream` callback period.
    pub const fn buffer_bytes(&self) -> u32 {
        self.buffer_frames.saturating_mul(self.bytes_per_frame())
    }

    /// Estimated single-buffer latency in milliseconds.
    pub fn estimated_latency_ms(&self) -> f32 {
        if self.sample_rate_hz == 0 {
            return 0.0;
        }
        (self.buffer_frames as f32) * 1000.0 / (self.sample_rate_hz as f32)
    }
}

impl Default for HmosAudioSpec {
    fn default() -> Self {
        Self::low_latency_default()
    }
}

/// Apple `UIImpactFeedbackStyle` / `UINotificationFeedbackType` mapped to `OH_Vibrator`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HapticStyle {
    Selection,
    Light,
    Medium,
    Heavy,
    Success,
    Warning,
    Error,
}

/// `OH_Vibrator` intensity (`0..=100`) and duration mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HmosHapticsSpec {
    pub style: HapticStyle,
    /// Duration in milliseconds (`1..=10_000`).
    pub duration_ms: u32,
    /// Normalized `OH_Vibrator` intensity percentage (`0..=100`).
    pub intensity: u8,
}

impl HmosHapticsSpec {
    /// Maps a semantic [`HapticStyle`] to tuned `OH_Vibrator` duration and intensity.
    pub const fn from_style(style: HapticStyle) -> Self {
        match style {
            HapticStyle::Selection => Self {
                style,
                duration_ms: 10,
                intensity: 35,
            },
            HapticStyle::Light => Self {
                style,
                duration_ms: 15,
                intensity: 45,
            },
            HapticStyle::Medium => Self {
                style,
                duration_ms: 25,
                intensity: 70,
            },
            HapticStyle::Heavy => Self {
                style,
                duration_ms: 40,
                intensity: 100,
            },
            HapticStyle::Success => Self {
                style,
                duration_ms: 30,
                intensity: 75,
            },
            HapticStyle::Warning => Self {
                style,
                duration_ms: 45,
                intensity: 85,
            },
            HapticStyle::Error => Self {
                style,
                duration_ms: 60,
                intensity: 100,
            },
        }
    }

    /// Maps a CoreHaptics normalized intensity (`0.0..=1.0`) and duration into an `OH_Vibrator` spec.
    pub fn from_normalized(intensity_0_to_1: f32, duration_ms: u32) -> Self {
        let clamped_norm = if intensity_0_to_1.is_nan() {
            0.0
        } else {
            intensity_0_to_1.clamp(0.0, 1.0)
        };
        let intensity = (clamped_norm * 100.0).round() as u8;
        let style = match intensity {
            0..=40 => HapticStyle::Light,
            41..=75 => HapticStyle::Medium,
            _ => HapticStyle::Heavy,
        };
        Self {
            style,
            duration_ms: duration_ms.clamp(1, 10_000),
            intensity,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmos_audio_spec_low_latency_calculations() {
        let spec = HmosAudioSpec::low_latency_default();
        assert_eq!(spec.sample_rate_hz, 48_000);
        assert_eq!(spec.channel_count, 2);
        assert_eq!(spec.sample_format, AudioSampleFormat::F32Le);
        assert_eq!(spec.buffer_frames, 192);
        assert_eq!(spec.latency_mode, AudioLatencyMode::Fast);
        assert_eq!(spec.bytes_per_frame(), 8);
        assert_eq!(spec.buffer_bytes(), 1536);
        assert!((spec.estimated_latency_ms() - 4.0).abs() < 0.01);

        let voice = HmosAudioSpec::voice_default();
        assert_eq!(voice.bytes_per_frame(), 2);
        assert_eq!(voice.buffer_bytes(), 640);
        assert!((voice.estimated_latency_ms() - 20.0).abs() < 0.01);
    }

    #[test]
    fn hmos_haptics_spec_style_and_normalized_clamping() {
        let light = HmosHapticsSpec::from_style(HapticStyle::Light);
        assert_eq!(light.duration_ms, 15);
        assert_eq!(light.intensity, 45);

        let heavy = HmosHapticsSpec::from_style(HapticStyle::Heavy);
        assert_eq!(heavy.duration_ms, 40);
        assert_eq!(heavy.intensity, 100);

        let clamped = HmosHapticsSpec::from_normalized(1.5, 0);
        assert_eq!(clamped.intensity, 100);
        assert_eq!(clamped.duration_ms, 1);
        assert_eq!(clamped.style, HapticStyle::Heavy);
    }
}
