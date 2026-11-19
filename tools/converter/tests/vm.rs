#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn purgeable_initial_allocations_preserve_ownership_and_lifetime() {
    use std::{fs, path::Path, process::Command};
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let binary = std::env::temp_dir().join(format!("harmonios-vm-initial-{}", std::process::id()));
    let compile = Command::new("c++")
        .args([
            "-std=c++17",
            "-O2",
            "-ffunction-sections",
            "-fdata-sections",
            "-Wl,-dead_strip",
        ])
        .arg("-I")
        .arg(root.join("include"))
        .arg("-I")
        .arg(root.join("native/include"))
        .arg("-I")
        .arg(root.join("native/platform"))
        .arg(root.join("tests/native_vm_initial_allocation.cpp"))
        .arg(root.join("native/platform/data_pager.cpp"))
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let result = Command::new(&binary).output().unwrap();
    fs::remove_file(&binary).unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&result.stdout).trim(),
        "Purgeable initial VM: zero fill, ownership, split and release passed"
    );
}
