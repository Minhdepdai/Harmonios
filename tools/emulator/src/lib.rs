//! macOS host backend for the Harmonios Darwin runtime.
//!
//! The device runs an ARM64 iOS app in the HarmonyOS host process: the guest
//! image is mapped, the probe catches its traps and the Rust runtime answers its
//! syscalls. This crate provides the same thing on a Mac so that most work —
//! syscall semantics, trap routing, frame accounting — can be exercised without
//! a phone in the loop.
//!
//! It is not a second implementation of the runtime. Every Darwin decision still
//! comes from `harmonios_runtime`; only the host side differs, which is exactly
//! the split `docs/architecture-review-2026-10-30.md` asked for.
//!
//! Boundaries that are real today, and stated rather than papered over:
//!
//! * No dyld. Only pre-bound, single-image `arm64` Mach-O files run; anything
//!   that needs binding or `arm64e` PAC stripping is refused with a diagnostic.
//! * No UIKit. Apple's frameworks are not mapped, so an app that links
//!   Foundation cannot run here yet; the fixture space is freestanding images.
//! * Headless. There is no window and no GPU path; the report carries trap
//!   timing per site instead, which is what an unaccelerated run can honestly
//!   measure.

pub mod backend;
pub mod guest;
pub mod image;
pub mod recover;
pub mod signals;

pub use backend::{Backend, Config};
pub use guest::{run, Outcome, Status};
pub use image::Image;
