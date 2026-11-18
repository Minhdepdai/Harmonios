use std::{
    fs,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn resource_revision_detects_same_size_updates() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "hm-resource-revision-{}-{stamp}",
        std::process::id()
    ));
    let source = root.join("source");
    let output = root.join("output");
    fs::create_dir_all(source.join("System/Library/CoreServices")).unwrap();
    fs::create_dir_all(&output).unwrap();
    fs::write(source.join("System/Library/CoreServices/SystemVersion.plist"),
        r#"<?xml version="1.0"?><plist version="1.0"><dict><key>ProductName</key><string>iPhone OS</string><key>ProductVersion</key><string>27.0</string></dict></plist>"#).unwrap();
    fs::write(output.join("manifest.json"), r#"{"files":[]}"#).unwrap();
    let stage = |bytes: &[u8]| {
        fs::write(source.join("resource.bin"), bytes).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_harmonios"))
            .arg("stage-system-resources")
            .arg(&source)
            .arg("resource.bin")
            .arg("--output")
            .arg(&output)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(fs::read(output.join("resource.bin")).unwrap(), bytes);
        serde_json::from_slice::<serde_json::Value>(
            &fs::read(output.join("manifest.json")).unwrap(),
        )
        .unwrap()
    };
    let first = stage(b"green");
    let second = stage(b"black");
    assert_eq!(first["files"], second["files"]);
    assert_eq!(
        first["resourceSources"][0]["files"]["resource.bin"]["bytes"],
        second["resourceSources"][1]["files"]["resource.bin"]["bytes"]
    );
    assert_eq!(first["contentId"].as_str().unwrap().len(), 64);
    assert_ne!(first["contentId"], second["contentId"]);
    fs::remove_dir_all(root).unwrap();
}
