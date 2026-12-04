//! Assemble the one trampoline the emulator needs.
//!
//! A standalone `.S` file is used rather than `global_asm!` so the symbol is
//! emitted once and stays visible in the linked binary for auditing: the entry
//! transition is the only place where the harness hands the CPU to guest code.
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=asm/enter_guest.S");
    println!("cargo:rerun-if-env-changed=CC");
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("aarch64") {
        return;
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let object = out.join("enter_guest.o");
    let compiler = std::env::var("CC").unwrap_or_else(|_| "cc".into());
    let status = Command::new(&compiler)
        .args(["-c", "-arch", "arm64", "asm/enter_guest.S", "-o"])
        .arg(&object)
        .status()
        .unwrap_or_else(|e| panic!("run {compiler}: {e}"));
    assert!(status.success(), "assembling asm/enter_guest.S failed");
    println!("cargo:rustc-link-arg={}", object.display());
}
