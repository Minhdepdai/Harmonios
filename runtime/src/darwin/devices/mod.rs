//! Virtual hardware device state bridges decoupled from the IOKit registry table.
//!
//! Each device uses lock-free atomics for hot read paths and clean callback slots
//! for host platform integration (HarmonyOS / Android).

pub mod audio;
pub mod backlight;
pub mod bluetooth;
