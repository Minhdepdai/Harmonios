#![allow(dead_code, unused_imports, unused_mut, unused_variables, unused_assignments, unused_unsafe)]
//! Muka Rust HDC library interface.
//!
//! Provides both full-featured (USB + TCP) and TCP-only (`--no-default-features`)
//! embedded HDC clients for desktop and HarmonyOS on-device callers.

pub mod auth;
pub mod embedded;
pub mod net_discover;
pub mod parser;
pub mod server;
pub mod transfer;

#[cfg(feature = "usb")]
pub mod usb;

#[cfg(all(feature = "usb", target_os = "windows"))]
pub mod usb_hotplug_windows;

pub use embedded::EmbeddedHdc;
