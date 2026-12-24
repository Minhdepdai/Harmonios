//! Direct Rust-to-HMOS kit bridges for HarmoniosLite.
//!
//! Replaces ObjC/C++ daemon hops with direct in-process Rust bindings to
//! [`lite_services`] and HarmonyOS native specifications:
//! - [`foundation`]: `NSUserDefaults` -> [`lite_services::CfprefsdService`],
//!   `NSFileManager` -> [`lite_services::SandboxPaths`].
//! - [`security`]: Keychain `SecItem*` -> [`lite_services::SecuritydService`].
//! - [`network`]: `UrlSessionKit` DNS, TLS CA bundle, proxy, and timeout defaults.
//! - [`hmos_media`]: `OH_AudioStream` low-latency PCM & `OH_Vibrator` haptics specs.

pub mod foundation;
pub mod hmos_media;
pub mod network;
pub mod security;

pub use foundation::{FoundationBridge, SearchPathDirectory};
pub use hmos_media::{
    AudioLatencyMode, AudioSampleFormat, AudioStreamUsage, HapticStyle, HmosAudioSpec,
    HmosHapticsSpec,
};
pub use network::{NetworkConfig, NetworkConfigError};
pub use security::SecurityBridge;
