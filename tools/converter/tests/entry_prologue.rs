#![cfg(unix)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

#[test]
fn native_entry_replay_matches_both_audited_prologues() {
    let root = workspace();
    let temporary =
        std::env::temp_dir().join(format!("harmonios-entry-prologue-{}", std::process::id()));
    let _ = fs::remove_dir_all(&temporary);
    fs::create_dir_all(&temporary).expect("create entry-prologue test directory");
    let binary = temporary.join("native-entry-prologue");
    let compiler = Command::new("c++")
        .args(["-std=c++17", "-Wall", "-Wextra", "-Werror", "-I"])
        .arg(root.join("native/platform"))
        .arg(root.join("tests/native_entry_prologue.cpp"))
        .arg("-o")
        .arg(&binary)
        .output()
        .expect("invoke C++ compiler");
    assert!(
        compiler.status.success(),
        "C++ compilation failed: {}{}",
        String::from_utf8_lossy(&compiler.stdout),
        String::from_utf8_lossy(&compiler.stderr)
    );
    let result = Command::new(&binary)
        .output()
        .expect("run native entry-prologue test");
    let _ = fs::remove_dir_all(&temporary);
    assert!(
        result.status.success(),
        "entry-prologue test failed: {}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&result.stdout).trim(),
        "Entry prologues: exact 16/32-byte replay and rejection boundaries passed"
    );
}
