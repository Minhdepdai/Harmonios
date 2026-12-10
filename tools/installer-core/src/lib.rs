//! Shared pure-Rust installer core used by both the desktop installer
//! (`tools/installer`) and the standalone on-device HarmonyOS installer (`ohos-installer`).

pub use hapsigner;

pub mod aea_decrypt;
pub mod huawei_sign;
pub mod native_sign;
