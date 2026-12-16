//! Native Rust implementation of guest packaging and device deployment.
use super::{json, root, Result};
use serde_json::{json as j, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const BUNDLE: &str = "fun.oboard.harmonios";
const HVIGOR: &str = "/Applications/DevEco-Studio.app/Contents/tools/hvigor/bin/hvigorw";
const RUNTIME_HSP: &str = "hmruntime/build/default/outputs/default/hmruntime-default-signed.hsp";
const CACHE_HSP: &str = "ioscache/build/default/outputs/default/ioscache-default-signed.hsp";
const LAUNCHER_HAP: &str = "harmonios/build/default/outputs/default/harmonios-default-signed.hap";
const CACHE_DATA: &str = "artifacts/ios27-data/cache-data.pack";
const CACHE_MANIFEST: &str = "artifacts/ios27-data/cache-data.pack.json";
const IOS_ROOT: &str = "/Library/Developer/CoreSimulator/Volumes/iOS_24A434/Library/Developer/CoreSimulator/Profiles/Runtimes/iOS 27.0.simruntime/Contents/Resources/RuntimeRoot";

/// Every placeholder the guest installer substitutes and the template file that
/// must carry it. The ability stage is deliberately absent: it no longer needs
/// the module name, and keeping a stale substitution there broke
/// `harmonios install` once the shared-host refactor simplified the stage.
const GUEST_TEMPLATE_SUBSTITUTIONS: &[(&str, &str)] = &[
    ("src/main/module.json5", "__HM_MODULE_NAME__"),
    ("src/main/module.json5", "__HM_ABILITY_NAME__"),
    ("src/main/module.json5", "__HM_GUEST_METADATA_JSON__"),
    ("oh-package.json5", "__HM_MODULE_NAME__"),
    ("src/main/ets/pages/AppRunner.ets", "__HM_MODULE_NAME__"),
    (
        "src/main/resources/base/element/string.json",
        "__HM_APP_NAME__",
    ),
];

fn command(args: &[String], log: &Path) -> Result<String> {
    let mut command = Command::new(&args[0]);
    command.args(&args[1..]).current_dir(root());
    if args[0] == HVIGOR {
        command.env("HARMONIOS_TOOLS_BINARY", std::env::current_exe().map_err(|e| e.to_string())?);
    }
    let process = command.output()
        .map_err(|e| e.to_string())?;
    let text = format!(
        "$ {}\nstatus: {}\n--- stdout ---\n{}\n--- stderr ---\n{}",
        args.join(" "),
        process.status,
        String::from_utf8_lossy(&process.stdout),
        String::from_utf8_lossy(&process.stderr)
    );
    if let Some(parent) = log.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(log, text);
    if !process.status.success() {
        return Err(format!(
            "command failed: {}; log: {}",
            args.join(" "),
            log.display()
        ));
    }
    Ok(String::from_utf8_lossy(&process.stdout).into_owned())
}
fn hdc(device: &str, args: &[String], log: &Path) -> Result<String> {
    let manager = crate::device::DeviceManager::new()?;
    let mut full = vec![manager.hdc_path.to_string_lossy().into_owned(), "-t".into(), device.into()];
    full.extend_from_slice(args);
    let output = command(&full, log)?;
    if output.contains("[Fail]") || output.contains("Permission denied") {
        let reason = output
            .lines()
            .find(|line| line.contains("[Fail]") || line.contains("Permission denied"))
            .unwrap_or("HDC rejected command");
        return Err(format!("HDC rejected command; log: {} ({reason})", log.display()));
    }
    Ok(output)
}
const GIB: u64 = 1024 * 1024 * 1024;
const BUILD_RESERVE: u64 = 8 * GIB;

fn available_bytes(df: &str) -> Result<u64> {
    df.lines().last().and_then(|line| line.split_whitespace().nth(3))
        .and_then(|field| field.parse::<u64>().ok())
        .and_then(|kib| kib.checked_mul(1024))
        .ok_or_else(|| "cannot determine available disk space from df -Pk".into())
}

fn check_build_space(module: &str) -> Result<()> {
    let output = Command::new("df").args(["-Pk"]).arg(root()).output().map_err(|e| e.to_string())?;
    if !output.status.success() { return Err("cannot check available build space".into()); }
    let free = available_bytes(&String::from_utf8_lossy(&output.stdout))?;
    let payload = if module == "ioscache" {
        fs::metadata(root().join("ioscache/libs/arm64-v8a/libhm_ioscache.so"))
            .map_err(|e| e.to_string())?.len().saturating_mul(4)
    } else { GIB };
    let required = BUILD_RESERVE.saturating_add(payload);
    if free < required {
        return Err(format!("insufficient disk space for {module}: {:.1} GiB available, {:.1} GiB required (including 8 GiB reserve); build was not started", free as f64 / GIB as f64, required as f64 / GIB as f64));
    }
    Ok(())
}

fn trim_cache_intermediates(workspace: &Path) {
    let build = workspace.join("ioscache/build/default");
    for name in ["ioscache-default-unsigned.hsp", "ioscache.har", "ioscache.tgz"] {
        let _ = fs::remove_file(build.join("outputs/default").join(name));
    }
    // Keep signed packages, stripped metadata, and immutable AOT inputs.
    let _ = fs::remove_dir_all(build.join("cache"));
}

fn build(module: &str, task: &str, log: &Path) -> Result<()> {
    check_build_space(module)?;
    let result = command(
        &[
            HVIGOR.into(),
            task.into(),
            "-p".into(),
            "buildMode=debug".into(),
            "--mode".into(),
            "module".into(),
            "-p".into(),
            "product=default".into(),
            "-p".into(),
            format!("module={module}@default"),
            "--no-daemon".into(),
        ],
        log,
    )
    .map(|_| ());
    if result.is_ok() || module == "ioscache" { trim_cache_intermediates(&root()); }
    result
}

/// Orphaned native intermediates once bundled a stale libharmonios.so into
/// the launcher HAP, which then shadowed the hmruntime HSP copy in the
/// package's shared library directory and silently downgraded every guest.
/// The launcher must only ever carry the small loader.
fn assert_launcher_excludes_runtime() -> Result<()> {
    let hap = root().join(LAUNCHER_HAP);
    let file = fs::File::open(&hap).map_err(|e| format!("cannot open {}: {e}", hap.display()))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("cannot read {}: {e}", hap.display()))?;
    for index in 0..archive.len() {
        let entry = archive.by_index(index).map_err(|e| e.to_string())?;
        let name = entry.name().to_string();
        if name.ends_with("libharmonios.so") {
            return Err(format!(
                "{} embeds {name}; stale intermediates would shadow the hmruntime HSP copy",
                hap.display()
            ));
        }
    }
    Ok(())
}
fn copy_dir(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(source).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let from = entry.path();
        let to = destination.join(entry.file_name());
        if from.is_dir() {
            copy_dir(&from, &to)?;
        } else {
            fs::copy(&from, &to).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
fn replace(path: &Path, old: &str, new: &str) -> Result<()> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    if !text.contains(old) {
        return Err(format!(
            "missing template placeholder {old} in {}",
            path.display()
        ));
    }
    fs::write(path, text.replace(old, new)).map_err(|e| e.to_string())
}
pub(crate) fn component(kind: &str) -> Result<&'static str> {
    match kind {
        "runtime" => Ok("hmruntime"),
        "ioscache" => Ok("ioscache"),
        _ => Err("setup expects runtime or ioscache".into()),
    }
}
fn module_name(manifest: &Value) -> Result<String> {
    let bundle = manifest["bundleId"]
        .as_str()
        .ok_or("manifest missing bundleId")?
        .trim();
    let stem_source = bundle
        .rsplit('.')
        .find(|seg| !seg.trim().is_empty())
        .unwrap_or(bundle);
    let mut stem = String::new();
    let mut underscore = false;
    for ch in stem_source.to_lowercase().chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            stem.push(ch);
            underscore = false;
        } else if !underscore {
            stem.push('_');
            underscore = true;
        }
    }
    // This name is also the Harmony ability process name, limited to 31
    // characters. Its value has a leading `:`, so reserve 16 bytes for that,
    // `guest_`, the separator, and the deterministic eight-hex suffix.
    let stem = stem.trim_matches('_').chars().take(15).collect::<String>();
    let hash = format!("{:x}", Sha256::digest(bundle.as_bytes()));
    Ok(format!(
        "guest_{}_{}",
        if stem.is_empty() { "app" } else { &stem },
        &hash[..8]
    ))
}
// This marked region is generated as JSON objects (the surrounding profile
// is JSON5). Merge its previous entries before regenerating it from the registry.
fn merge_profile_modules(data: &mut Value, region: &str) -> Result<()> {
    let entries: Vec<Value> = serde_json::from_str(&format!("[{}]", region.trim().trim_end_matches(',')))
        .map_err(|e| format!("invalid generated guest module region: {e}"))?;
    for entry in entries {
        let name = entry["name"].as_str().ok_or("generated module missing name")?;
        let src = entry["srcPath"].as_str().ok_or("generated module missing srcPath")?;
        if !name.starts_with("guest_") || !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            || src != format!("./apps/{name}") {
            return Err(format!("invalid generated guest module {name}"));
        }
        data["modules"][name] = j!({"srcPath":src});
    }
    Ok(())
}

fn update_modules(module: &str) -> Result<()> {
    let path = root().join("apps/modules.json");
    let mut data = if path.exists() {
        json(&path)?
    } else {
        j!({"schemaVersion":1,"modules":{}})
    };
    data["modules"][module] = j!({"srcPath":format!("./apps/{module}")});
    fs::write(
        &path,
        serde_json::to_vec_pretty(&data).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let profile = root().join("build-profile.json5");
    let text = fs::read_to_string(&profile).map_err(|e| e.to_string())?;
    let begin = "// BEGIN GENERATED GUEST MODULES";
    let end = "// END GENERATED GUEST MODULES";
    let start = text.find(begin).ok_or("missing generated module begin")?;
    let finish = text[start..]
        .find(end)
        .map(|v| start + v)
        .ok_or("missing generated module end")?;
    merge_profile_modules(&mut data, &text[start + begin.len()..finish])?;
    fs::write(&path, serde_json::to_vec_pretty(&data).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let mut entries = String::new();
    if let Some(modules) = data["modules"].as_object() {
        let mut names: Vec<_> = modules.keys().collect();
        names.sort();
        for name in names {
            let src = modules[name]["srcPath"].as_str().unwrap_or("");
            entries.push_str(&format!("    {{ \"name\": \"{name}\", \"srcPath\": \"{src}\",\n      \"targets\": [{{ \"name\": \"default\", \"applyToProducts\": [\"default\"] }}] }},\n"));
        }
    }
    fs::write(
        profile,
        format!(
            "{}{}\n{}    {}{}",
            &text[..start],
            begin,
            entries,
            end,
            &text[finish + end.len()..]
        ),
    )
    .map_err(|e| e.to_string())
}
fn create_guest(target: &Path) -> Result<Value> {
    let target_manifest = json(&target.join("manifest.json"))?;
    for key in [
        "name",
        "bundleId",
        "bundleDirectory",
        "bundleFiles",
        "executable",
        "sha256",
    ] {
        if target_manifest[key].is_null() {
            return Err(format!("target manifest missing {key}"));
        }
    }
    let module = module_name(&target_manifest)?;
    for &(relative, placeholder) in GUEST_TEMPLATE_SUBSTITUTIONS {
        let source = root().join("templates/apphost").join(relative);
        let text = fs::read_to_string(&source).map_err(|e| e.to_string())?;
        if !text.contains(placeholder) {
            return Err(format!("missing template placeholder {placeholder} in {}; existing module was preserved", source.display()));
        }
    }
    let destination = root().join(format!("apps/{module}"));
    if destination.exists() {
        if !destination.join(".harmonios-generated").is_file() {
            return Err(format!(
                "refusing to replace non-generated {}",
                destination.display()
            ));
        }
        fs::remove_dir_all(&destination).map_err(|e| e.to_string())?;
    }
    copy_dir(&root().join("templates/apphost"), &destination)?;
    fs::write(
        destination.join(".harmonios-generated"),
        "Generated by the Rust Harmonios toolchain\n",
    )
    .map_err(|e| e.to_string())?;
    copy_dir(
        target,
        &destination.join("src/main/resources/rawfile/target"),
    )?;
    let target_raw = destination.join("src/main/resources/rawfile/target");
    let target_icon_path = target_raw.join("icon.png");
    let guest_icon_bytes = if target_icon_path.is_file() {
        fs::read(&target_icon_path)
            .ok()
            .and_then(|b| crate::unpacker::normalize_png_bytes_if_cgbi(&b))
    } else {
        crate::unpacker::select_best_icon_from_app_dir(&target_raw.join("bundle"), None)
            .map(|(_, bytes)| bytes)
    };
    let guest_icon_ref = if let Some(icon_bytes) = guest_icon_bytes {
        fs::write(&target_icon_path, &icon_bytes).map_err(|e| e.to_string())?;
        let media = destination.join("src/main/resources/base/media");
        for media_name in ["foreground.png", "background.png", "startIcon.png"] {
            let media_file = media.join(media_name);
            if media_file.parent().is_some_and(|p| p.is_dir()) {
                fs::write(&media_file, &icon_bytes).map_err(|e| e.to_string())?;
            }
        }
        Some("target/icon.png")
    } else {
        None
    };
    if let Some(splash) = crate::splash::extract_splash_from_app_dir(&target_raw.join("bundle")) {
        crate::splash::write_splash_to_target_dir(&target_raw, &splash)?;
    }
    for resource in ["sysroot", "probes"] {
        let source = root().join(format!("harmonios/src/main/resources/rawfile/{resource}"));
        if source.is_dir() {
            copy_dir(
                &source,
                &destination.join(format!("src/main/resources/rawfile/{resource}")),
            )?;
        }
    }
    let shared = destination.join("src/main/resources/rawfile/sysroot");
    let mut sysroot = json(&shared.join("manifest.json"))?;
    let files = [(root().join("runtime/sysroot/usr/lib/dyld"), "usr/lib/dyld"), (root().join("runtime/sysroot/SystemVersion.plist"), "System/Library/CoreServices/SystemVersion.plist"), (root().join("artifacts/staged-sysroot/usr/lib/libobjc-trampolines.dylib"), "usr/lib/libobjc-trampolines.dylib"), (root().join("artifacts/staged-sysroot/System/Cryptexes/OS/System/Library/Caches/com.apple.dyld/dyld_shared_cache_arm64e"), "System/Cryptexes/OS/System/Library/Caches/com.apple.dyld/dyld_shared_cache_arm64e")];
    let mut names = sysroot["files"].as_array().cloned().unwrap_or_default();
    for (source, relative) in files {
        if !source.is_file() {
            return Err(format!(
                "missing shared sysroot input: {}",
                source.display()
            ));
        }
        let output = shared.join(relative);
        fs::create_dir_all(output.parent().unwrap()).map_err(|e| e.to_string())?;
        if output.exists() {
            let mut permissions = fs::metadata(&output)
                .map_err(|e| e.to_string())?
                .permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            // Clear read-only flag from template copy before overwriting shared sysroot.
            permissions.set_readonly(false);
            fs::set_permissions(&output, permissions).map_err(|e| e.to_string())?;
        }
        fs::copy(source, output).map_err(|e| e.to_string())?;
        names.push(j!(relative));
    }
    names.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
    names.dedup();
    sysroot["files"] = j!(names);
    fs::write(
        shared.join("manifest.json"),
        serde_json::to_vec_pretty(&sysroot).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let oh = destination.join("oh_modules");
    fs::create_dir_all(&oh).map_err(|e| e.to_string())?;
    for (name, link) in [
        ("ioscache".to_string(), "../../../ioscache"),
        ("hmruntime".to_string(), "../../../hmruntime"),
        (
            format!("libhm_load_probe_{module}.so"),
            "../src/main/cpp/types/libhm_load_probe",
        ),
    ] {
        #[cfg(unix)]
        let _ = std::os::unix::fs::symlink(link, oh.join(name));
        #[cfg(windows)]
        let _ = std::os::windows::fs::symlink_dir(link, oh.join(name));
    }
    let bundle = target_manifest["bundleId"].as_str().unwrap_or("");
    let ability = format!(
        "Guest_{}Ability",
        &format!("{:x}", Sha256::digest(bundle.as_bytes()))[..8]
    );
    let mut metadata = j!({"name":target_manifest["name"],"bundleId":bundle,"moduleName":module,"abilityName":ability,"version":target_manifest.get("version").and_then(Value::as_str).unwrap_or("1.0")});
    if let Some(icon) = guest_icon_ref {
        metadata["icon"] = j!(icon);
    }
    let metadata_json = serde_json::to_string(&metadata.to_string()).map_err(|e| e.to_string())?;
    let app_name = target_manifest["name"].as_str().unwrap_or("App");
    for &(relative, placeholder) in GUEST_TEMPLATE_SUBSTITUTIONS {
        let value = match placeholder {
            "__HM_MODULE_NAME__" => module.as_str(),
            "__HM_ABILITY_NAME__" => ability.as_str(),
            "__HM_GUEST_METADATA_JSON__" => metadata_json.as_str(),
            "__HM_APP_NAME__" => app_name,
            other => return Err(format!("unknown guest template placeholder {other}")),
        };
        replace(&destination.join(relative), placeholder, value)?;
    }
    let module_json_path = destination.join("src/main/module.json5");
    if let Ok(module_text) = fs::read_to_string(&module_json_path) {
        if let Ok(mut mj) = serde_json::from_str::<Value>(&module_text) {
            let info_plist = destination.join("src/main/resources/rawfile/target/bundle/Info.plist");
            let skills = super::hap_repack::build_guest_skills_from_info_plist(&info_plist);
            if let Some(ab) = mj["module"]["abilities"]
                .as_array_mut()
                .and_then(|a| a.first_mut())
            {
                ab["skills"] = Value::Array(skills);
                if let Ok(pretty) = serde_json::to_string_pretty(&mj) {
                    let _ = fs::write(&module_json_path, pretty);
                }
            }
        }
    }
    update_modules(&module)?;
    Ok(
        j!({"moduleName":module,"abilityName":ability,"hap":destination.join(format!("build/default/outputs/default/{module}-default-signed.hap"))}),
    )
}
fn ensure_host_storage(device: &str, output: &Path) -> Result<()> {
    hdc(
        device,
        &[
            "shell".into(),
            "aa".into(),
            "start".into(),
            "-b".into(),
            BUNDLE.into(),
            "-m".into(),
            "harmonios".into(),
            "-a".into(),
            "HarmoniosAbility".into(),
        ],
        &output.join("start-host.log"),
    )?;
    for attempt in 1..=5 {
        if hdc(
            device,
            &["shell".into(), "-b".into(), BUNDLE.into(), "pwd".into()],
            &output.join(format!("host-ready-{attempt}.log")),
        )
        .is_ok()
        {
            return Ok(());
        }
        thread::sleep(Duration::from_secs(1));
    }
    Err(format!(
        "host sandbox did not become available after retry; logs: {}",
        output.display()
    ))
}
fn stage_file(device: &str, source: &Path, target: &str, output: &Path, label: &str) -> Result<()> {
    if !source.is_file() {
        return Err(format!("missing staged input: {}", source.display()));
    }
    let parent = target
        .rsplit_once('/')
        .map(|(parent, _)| parent)
        .unwrap_or("");
    hdc(
        device,
        &[
            "shell".into(),
            "-b".into(),
            BUNDLE.into(),
            "mkdir".into(),
            "-p".into(),
            parent.into(),
        ],
        &output.join(format!("{label}-mkdir.log")),
    )?;
    hdc(
        device,
        &[
            "file".into(),
            "send".into(),
            "-b".into(),
            BUNDLE.into(),
            "-z".into(),
            source.to_string_lossy().into_owned(),
            target.into(),
        ],
        &output.join(format!("{label}-send.log")),
    )
    .map(|_| ())
}

fn ls_reports_file(output: &str) -> bool {
    !output.contains("No such file or directory") && !output.starts_with("ls:")
}

fn remote_file_exists(device: &str, remote: &str, output: &Path, label: &str) -> bool {
    match hdc(
        device,
        &[
            "shell".into(),
            "-b".into(),
            BUNDLE.into(),
            "ls".into(),
            remote.into(),
        ],
        &output.join(label),
    ) {
        // HDC returns a zero process status even when its remote `ls` prints
        // this diagnostic. Treat output, rather than status alone, as the
        // existence contract.
        Ok(result) => ls_reports_file(&result),
        Err(_) => false,
    }
}

fn stage_cache(device: &str, output: &Path) -> Result<bool> {
    ensure_host_storage(device, output)?;
    let pack = "data/storage/el2/base/files/sysroot/cache-data.pack";
    let manifest = "data/storage/el2/base/files/sysroot/cache-data.pack.json";
    let present = [pack, manifest]
        .iter()
        .all(|remote| remote_file_exists(device, remote, output, "cache-check.log"));
    if present {
        return Ok(true);
    }
    stage_file(device, &root().join(CACHE_DATA), pack, output, "cache")?;
    stage_file(
        device,
        &root().join(CACHE_MANIFEST),
        manifest,
        output,
        "cache-manifest",
    )?;
    Ok(false)
}
fn stage_system_resources(device: &str, output: &Path) -> Result<usize> {
    ensure_host_storage(device, output)?;
    let simulator = Path::new(IOS_ROOT);
    let firmware = firmware_root()?;
    let mut staged = 0;
    for relative in SIMULATOR_RESOURCE_FILES {
        let remote = format!("data/storage/el2/base/files/sysroot/{relative}");
        if remote_file_exists(device, &remote, output, "font-check.log") {
            continue;
        }
        let sim_src = simulator.join(relative);
        let fw_src = firmware.join(relative);
        let source = if fw_src.is_file() {
            fw_src
        } else if sim_src.is_file() {
            sim_src
        } else {
            continue;
        };
        stage_file(device, &source, &remote, output, "font")?;
        staged += 1;
    }
    for relative in super::ipsw_fs::COMMON_SYSTEM_RESOURCE_TREES {
        let fw_root = firmware.join(relative);
        let sim_root = simulator.join(relative);
        let source_root = if fw_root.is_dir() {
            fw_root
        } else if sim_root.is_dir() {
            sim_root
        } else {
            continue;
        };
        let remote_root = format!("data/storage/el2/base/files/sysroot/{relative}");
        for source in resource_files(&source_root)? {
            let leaf = source
                .strip_prefix(&source_root)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .into_owned();
            let remote = format!("{remote_root}/{leaf}");
            if remote_file_exists(device, &remote, output, "font-check.log") {
                continue;
            }
            stage_file(device, &source, &remote, output, "resource")?;
            staged += 1;
        }
    }
    // SFSymbols reads its glyph catalog with code from the guest's dyld cache.
    // Staging the simulator's catalog (24A434) under 24A437 code was measured
    // on device to stall scene creation until the guest exited without a
    // frame, so these files must come from the matching firmware build.
    for relative in FIRMWARE_RESOURCE_FILES {
        let source = firmware.join(relative);
        if !source.is_file() {
            return Err(format!(
                "firmware resource is missing: {}",
                source.display()
            ));
        }
        let remote = format!("data/storage/el2/base/files/sysroot/{relative}");
        if remote_matches(device, &remote, &source, output)? {
            continue;
        }
        stage_file(device, &source, &remote, output, "resource")?;
        staged += 1;
    }
    for relative in FIRMWARE_RESOURCE_TREES {
        let source_root = firmware.join(relative);
        let remote_root = format!("data/storage/el2/base/files/sysroot/{relative}");
        for source in resource_files(&source_root)? {
            let leaf = source
                .strip_prefix(&source_root)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .into_owned();
            let remote = format!("{remote_root}/{leaf}");
            if remote_matches(device, &remote, &source, output)? {
                continue;
            }
            stage_file(device, &source, &remote, output, "resource")?;
            staged += 1;
        }
    }
    Ok(staged)
}
/// The iOS build the guest's code is linked against. Resources that the
/// guest parses with version-specific code must match this build exactly.
fn guest_build() -> Result<String> {
    let version = plist::Value::from_file(root().join("runtime/sysroot/SystemVersion.plist"))
        .map_err(|e| e.to_string())?;
    version
        .as_dictionary()
        .and_then(|dict| dict.get("ProductBuildVersion"))
        .and_then(plist::Value::as_string)
        .map(str::to_string)
        .ok_or_else(|| "runtime/sysroot/SystemVersion.plist has no ProductBuildVersion".to_string())
}
/// Locate a mounted firmware RuntimeRoot for the guest's build. A firmware
/// image that is already mounted is used as is; otherwise the image recorded
/// beside the AOT package is attached read-only and stays mounted.
fn firmware_root() -> Result<PathBuf> {
    let build = guest_build()?;
    if let Some(found) = mounted_firmware_root(&build, FIRMWARE_RESOURCE_FILES[0])? {
        return Ok(found);
    }
    let image = root().join(FIRMWARE_IMAGE);
    if !image.is_file() {
        return Err(format!(
            "no firmware RuntimeRoot for iOS build {build} is mounted and {} is absent; \
             SFSymbols resources must match the guest build",
            image.display()
        ));
    }
    let output = Command::new("hdiutil")
        .args(["attach", "-readonly", "-nobrowse", "-plist"])
        .arg(&image)
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "could not mount {}: {}",
            image.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    mounted_firmware_root(&build, FIRMWARE_RESOURCE_FILES[0])?.ok_or_else(|| {
        format!(
            "the mounted firmware image does not provide {} for iOS build {build}",
            FIRMWARE_RESOURCE_FILES[0]
        )
    })
}
/// One firmware is mounted as several volumes that share a build number: the
/// system RuntimeRoot and, separately, the cryptex. Only the RuntimeRoot
/// carries SFSymbols, so `witness` must exist on the matching volume too.
fn mounted_firmware_root(build: &str, witness: &str) -> Result<Option<PathBuf>> {
    let output = Command::new("hdiutil")
        .args(["info", "-plist"])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err("could not list mounted disk images".to_string());
    }
    let plist = plist::Value::from_reader(std::io::Cursor::new(&output.stdout))
        .map_err(|e| e.to_string())?;
    let entities = plist
        .as_dictionary()
        .and_then(|dict| dict.get("images"))
        .and_then(plist::Value::as_array)
        .ok_or("hdiutil info has no images")?;
    for image in entities {
        let Some(entity_list) = image
            .as_dictionary()
            .and_then(|dict| dict.get("system-entities"))
            .and_then(plist::Value::as_array)
        else {
            continue;
        };
        for entity in entity_list {
            let Some(mount) = entity
                .as_dictionary()
                .and_then(|dict| dict.get("mount-point"))
                .and_then(plist::Value::as_string)
            else {
                continue;
            };
            let candidate = Path::new(mount);
            let version = candidate.join("System/Library/CoreServices/SystemVersion.plist");
            let Ok(version) = plist::Value::from_file(version) else {
                continue;
            };
            let matches = version
                .as_dictionary()
                .and_then(|dict| dict.get("ProductBuildVersion"))
                .and_then(plist::Value::as_string)
                == Some(build);
            if matches && candidate.join(witness).is_file() {
                return Ok(Some(candidate.to_path_buf()));
            }
        }
    }
    Ok(None)
}
const FIRMWARE_IMAGE: &str = "artifacts/springboard-firmware/043-69946-658.dmg";
/// Standalone files that UIKit, SwiftUI, CoreText and QuartzCore look up by exact path.
/// Reuses `ipsw_fs::COMMON_SYSTEM_RESOURCE_FILES` as the single source of truth.
const SIMULATOR_RESOURCE_FILES: &[&str] = super::ipsw_fs::COMMON_SYSTEM_RESOURCE_FILES;
const FIRMWARE_RESOURCE_FILES: &[&str] = &[
    "System/Library/PrivateFrameworks/SFSymbols.framework/Info.plist",
    // UIKit's language identification asserts during text editing when this
    // build-specific model is absent, terminating the guest on deletion.
    "usr/share/langid/langid.inv",
    "System/Library/PrivateFrameworks/SFSymbols.framework/Localizable.loctable",
    "System/Library/PrivateFrameworks/SFSymbols.framework/metadata/index.plist",
    "System/Library/PrivateFrameworks/SFSymbols.framework/metadata/metadata.store",
    "System/Library/PrivateFrameworks/UIKitCore.framework/Info.plist",
    "System/Library/PrivateFrameworks/UIKitCore.framework/Localizable.loctable",
    "System/Library/PrivateFrameworks/UIKitCore.framework/en.lproj/UITableViewLocalizedSectionIndex.plist",
    "System/Library/PrivateFrameworks/UIKitCore.framework/zh_CN.lproj/UITableViewLocalizedSectionIndex.plist",
    "System/Library/PrivateFrameworks/SFSymbols.framework/_CodeSignature/CodeResources",
];
/// Glyph catalogs staged as whole trees. SFSymbols is required for every
/// `Label(systemImage:)`: `NamedImage` traps when `SFSCoreGlyphsBundle` is
/// nil, and a missing glyph catalog renders a wrong symbol silently.
const FIRMWARE_RESOURCE_TREES: &[&str] = &[
    // NavigationStack artwork is loaded by the same UIKitCore build as the
    // guest. Keep both bundles beside that build's other firmware resources.
    "System/Library/PrivateFrameworks/UIKitCore.framework/Artwork.bundle",
    "System/Library/PrivateFrameworks/UIKitCore.framework/BoundingPathData.bundle",
    "System/Library/PrivateFrameworks/SFSymbols.framework/CoreGlyphs.bundle",
    "System/Library/PrivateFrameworks/SFSymbols.framework/CoreGlyphsPriority.bundle",
    "System/Library/PrivateFrameworks/SFSymbols.framework/CoreGlyphsPrivate.bundle",
];
fn resource_files(root: &Path) -> Result<Vec<PathBuf>> {
    let metadata = fs::symlink_metadata(root).map_err(|e| format!("{}: {e}", root.display()))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(format!("resource tree is not a directory: {}", root.display()));
    }
    let mut found = vec![root.to_path_buf()];
    let mut files = vec![];
    while let Some(dir) = found.pop() {
        let mut entries = fs::read_dir(&dir)
            .map_err(|e| e.to_string())?
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(|e| e.to_string())?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            let path = entry.path();
            if kind.is_symlink() {
                return Err(format!("resource tree contains a symbolic link: {}", path.display()));
            }
            if kind.is_dir() {
                found.push(path);
            } else if kind.is_file() {
                files.push(path);
            }
        }
    }
    Ok(files)
}
/// A device `sha256sum` is only evidence when the command actually ran. HDC
/// returns a zero status for a missing file and prints a diagnostic instead.
fn reported_sha256(listing: &str) -> Option<&str> {
    let line = listing.lines().find(|line| !line.trim().is_empty())?;
    let mut fields = line.split_whitespace();
    let hash = fields.next()?;
    (hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then_some(hash)
}
/// HDC reports a zero exit status for a failed remote `ls`, so a resource is
/// considered current only when the device reports the same content hash.
fn remote_matches(device: &str, remote: &str, source: &Path, output: &Path) -> Result<bool> {
    let expected = sha256_file(source)?;
    let listing = hdc(
        device,
        &[
            "shell".into(),
            "-b".into(),
            BUNDLE.into(),
            "sha256sum".into(),
            remote.into(),
        ],
        &output.join("resource-sha.log"),
    );
    match listing {
        Ok(text) => Ok(reported_sha256(&text) == Some(expected.as_str())),
        // A missing file is the normal state on first staging; any other
        // rejection must still fail the install instead of skipping a resource.
        Err(error) if error.contains("no such file or directory") => Ok(false),
        Err(error) => Err(error),
    }
}
fn guest_modules(dump: &str) -> BTreeSet<String> {
    let mut remaining = dump;
    let mut modules = BTreeSet::new();
    const KEY: &str = "\"moduleName\": \"guest_";
    while let Some(index) = remaining.find(KEY) {
        let name = &remaining[index + "\"moduleName\": \"".len()..];
        if let Some(end) = name.find('"') {
            let module = &name[..end];
            if module
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
            {
                modules.insert(module.into());
            }
            remaining = &name[end + 1..];
        } else {
            break;
        }
    }
    modules
}
fn retained_guest_modules(device: &str, current: &str, output: &Path) -> Result<Vec<String>> {
    let dump = hdc(
        device,
        &[
            "shell".into(),
            "bm".into(),
            "dump".into(),
            "-n".into(),
            BUNDLE.into(),
        ],
        &output.join("guest-modules.log"),
    )?;
    let mut retained = Vec::new();
    for module in guest_modules(&dump) {
        if module != current {
            retained.push(module);
        }
    }
    Ok(retained)
}
/// Hash of the built runtime native library; compared against the stamp
/// written after the last successful install to decide whether a version
/// upgrade is required (see the call site).
fn native_runtime_sha() -> Result<String> {
    let library = root().join("hmruntime/build/default/intermediates/libs/default/arm64-v8a/libharmonios.so");
    sha256_file(&library)
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 { break; }
        digest.update(&buffer[..n]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

/// Increment and persist the bundle versionCode. bm install only re-extracts
/// native libraries on a real version change, so a runtime payload change
/// must move this forward before the packages are built.
fn install_packages(
    device: &str,
    packages: Vec<(PathBuf, &str)>,
    replace_modules: &[String],
    output: &Path,
) -> Result<()> {
    let token = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let mut remote = Vec::new();
    for (local, role) in packages {
        if !local.is_file() {
            return Err(format!("missing built package: {}", local.display()));
        }
        let path = format!(
            "/data/local/tmp/harmonios-native-{token}-{role}-{}",
            local.file_name().unwrap().to_string_lossy()
        );
        hdc(
            device,
            &[
                "file".into(),
                "send".into(),
                local.to_string_lossy().into_owned(),
                path.clone(),
            ],
            &output.join(format!("send-{role}.log")),
        )?;
        remote.push(path);
    }
    // Bundle Manager can accept a same-version replacement while retaining the
    // existing module's native library mapping. Upload every package first,
    // then remove only the matching guest immediately before the atomic bundle
    // install so the new per-application descriptor must be loaded.
    for module in replace_modules {
        let _ = hdc(
            device,
            &[
                "shell".into(),
                "bm".into(),
                "uninstall".into(),
                "-n".into(),
                BUNDLE.into(),
                "-m".into(),
                module.clone(),
                "-k".into(),
            ],
            &output.join(format!("replace-uninstall-{module}.log")),
        );
    }
    let args = package_install_args(&remote);
    let installed = hdc(device, &args, &output.join("install.log"))?;
    let cleanup = std::iter::once("shell".into())
        .chain(std::iter::once("rm".into()))
        .chain(std::iter::once("-f".into()))
        .chain(remote)
        .collect::<Vec<_>>();
    let _ = hdc(device, &cleanup, &output.join("cleanup.log"));
    if !installed.contains("install bundle successfully") {
        return Err(format!("guest installation failed: {installed}"));
    }
    Ok(())
}

fn package_install_args(remote: &[String]) -> Vec<String> {
    // Development HAPs retain a stable versionCode. `-r` selects replacement
    // and `-d` permits that same-version payload to replace the installed one.
    // Without both, bm reports success while continuing to run stale native code.
    let mut args = vec!["shell".into(), "bm".into(), "install".into(), "-r".into(), "-d".into(), "-p".into()];
    args.extend(remote.iter().cloned());
    args
}
pub fn install(
    device: &str,
    target: &Path,
    output: &Path,
) -> Result<Value> {
    fs::create_dir_all(output).map_err(|e| e.to_string())?;
    let created = create_guest(target)?;
    let module = created["moduleName"]
        .as_str()
        .ok_or("missing guest module")?
        .to_string();
    let ability = created["abilityName"]
        .as_str()
        .ok_or("missing guest ability")?
        .to_string();
    let hap = PathBuf::from(created["hap"].as_str().ok_or("missing guest HAP")?);
    build(
        "hmruntime",
        "assembleHsp",
        &output.join("build-hmruntime.log"),
    )?;
    build(
        "harmonios",
        "assembleHap",
        &output.join("build-launcher.log"),
    )?;
    assert_launcher_excludes_runtime()?;
    build(
        &module,
        "assembleHap",
        &output.join(format!("build-{module}.log")),
    )?;
    // Updating the runtime must not force a bundle-wide version upgrade or
    // rebuild the unchanged multi-gigabyte ioscache. Same-version HSP updates
    // are supported by bm replacement; a running process keeps its old mappings
    // until it exits. The existing device regressions exercise this path.
    let native_sha = native_runtime_sha()?;
    let stamp = root().join("artifacts/cli/runtime-module.sha256");
    let previous = fs::read_to_string(&stamp).unwrap_or_default();
    let runtime_refresh = previous.trim() != native_sha;
    let launcher_sha = sha256_file(&root().join(LAUNCHER_HAP))?;
    let launcher_stamp_path = root().join("artifacts/cli/launcher-module.sha256");
    let launcher_previous = fs::read_to_string(&launcher_stamp_path).unwrap_or_default();
    let launcher_refresh = launcher_previous.trim() != launcher_sha;
    let dumped = hdc(
        device,
        &[
            "shell".into(),
            "bm".into(),
            "dump".into(),
            "-n".into(),
            BUNDLE.into(),
        ],
        &output.join("cache-dump.log"),
    )
    .unwrap_or_default();
    let cache_reused = dumped.contains("ioscache");
    let mut packages = vec![
        (hap.clone(), "guest"),
        (root().join(RUNTIME_HSP), "runtime"),
        (root().join(LAUNCHER_HAP), "launcher"),
    ];
    if !cache_reused {
        build(
            "ioscache",
            "assembleHsp",
            &output.join("build-ioscache.log"),
        )?;
        packages.push((root().join(CACHE_HSP), "cache"));
    }
    // Never uninstall the `harmonios` entry launcher module during updates:
    // removing the entry module causes HarmonyOS sceneboard to delete and
    // re-place the desktop icon at the end of the home screen. `bm install -r -d`
    // already replaces `harmonios` in-place via PACKAGE_CHANGED.
    let replace_modules = vec![module.clone()];
    install_packages(device, packages, &replace_modules, output)?;
    if runtime_refresh {
        if let Some(parent) = stamp.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(&stamp, &native_sha);
    }
    if launcher_refresh {
        if let Some(parent) = launcher_stamp_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(&launcher_stamp_path, &launcher_sha);
    }
    // Every guest HAP is independently addressable. Removing every module
    // except the just-installed one makes otherwise valid apps disappear on
    // a subsequent install. Keep them installed and retain the inventory as
    // deployment evidence instead.
    let retained_modules = retained_guest_modules(device, &module, output)?;
    let cache_data_reused = stage_cache(device, output)?;
    let resources_staged = stage_system_resources(device, output)?;
    Ok(
        j!({"ok":true,"moduleName":module,"abilityName":ability,"hostBundle":BUNDLE,"hap":hap,"cacheReused":cache_reused,"cacheDataReused":cache_data_reused,"resourcesStaged":resources_staged,"retainedGuestModules":retained_modules}),
    )
}
pub fn setup(kind: &str, device: &str, output: &Path, force: bool) -> Result<Value> {
    let module = component(kind)?;
    fs::create_dir_all(output).map_err(|e| e.to_string())?;
    build(
        module,
        "assembleHsp",
        &output.join(format!("build-{module}.log")),
    )?;
    let hsp = root().join(if kind == "runtime" {
        RUNTIME_HSP
    } else {
        CACHE_HSP
    });
    let dump = hdc(
        device,
        &[
            "shell".into(),
            "bm".into(),
            "dump".into(),
            "-n".into(),
            BUNDLE.into(),
        ],
        &output.join("module-dump.log"),
    )
    .unwrap_or_default();
    let reused = dump.contains(module) && !force;
    if !reused {
        install_packages(device, vec![(hsp, module)], &[], output)?;
    }
    let cache_data_reused = if kind == "ioscache" {
        stage_cache(device, output)?
    } else {
        false
    };
    let resources_staged = if kind == "runtime" {
        crate::toolkit::device::configure_input_acceleration(device, output)?;
        stage_system_resources(device, output)?
    } else {
        0
    };
    Ok(
        j!({"ok":true,"component":kind,"moduleName":module,"reused":reused,"cacheDataReused":cache_data_reused,"resourcesStaged":resources_staged}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disk_capacity_uses_available_blocks_and_rejects_invalid_output() {
        assert_eq!(available_bytes("Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/disk 10000 4000 6000 40% /path with spaces\n").unwrap(), 6000 * 1024);
        assert!(available_bytes("df failed").is_err());
        assert!(available_bytes("device 1 2 18446744073709551615 99% /").is_err());
    }
    #[test]
    fn trimming_cache_keeps_signed_packages_and_cache_inputs() {
        let temp = std::env::temp_dir().join(format!("hm-trim-{}", std::process::id()));
        let outputs = temp.join("ioscache/build/default/outputs/default");
        fs::create_dir_all(&outputs).unwrap();
        fs::write(outputs.join("ioscache-default-signed.hsp"), b"signed").unwrap();
        fs::write(outputs.join("ioscache-default-unsigned.hsp"), b"temporary").unwrap();
        fs::write(outputs.join("ioscache.har"), b"temporary").unwrap();
        fs::create_dir_all(temp.join("artifacts/ios27-aot")).unwrap();
        fs::write(temp.join("artifacts/ios27-aot/package.json"), b"inputs").unwrap();
        trim_cache_intermediates(&temp);
        assert_eq!(fs::read(outputs.join("ioscache-default-signed.hsp")).unwrap(), b"signed");
        assert!(!outputs.join("ioscache-default-unsigned.hsp").exists());
        assert!(!outputs.join("ioscache.har").exists());
        assert!(temp.join("artifacts/ios27-aot/package.json").exists());
        fs::remove_dir_all(temp).unwrap();
    }
    #[test]
    fn guest_module_parser_only_selects_guests() {
        let dump = "{\"moduleName\": \"hmruntime\"}\n{\"moduleName\": \"guest_weather_1234abcd\"}";
        assert_eq!(
            guest_modules(dump),
            BTreeSet::from(["guest_weather_1234abcd".into()])
        );
    }
    #[test]
    fn module_name_is_stable_and_safe() {
        let manifest = j!({"name":"Weather !","bundleId":"org.example.weather","sha256":"abc"});
        let updated = j!({"name":"Weather Pro","bundleId":"org.example.weather","sha256":"def"});
        assert_eq!(
            module_name(&manifest).unwrap(),
            module_name(&updated).unwrap()
        );
        assert!(module_name(&manifest)
            .unwrap()
            .starts_with("guest_weather_"));
    }
    #[test]
    fn module_name_fits_harmony_process_limit() {
        let manifest = j!({"name":"SwiftUIHelloWorld With A Long Display Name","bundleId":"org.example.weather","sha256":"abc"});
        assert!(module_name(&manifest).unwrap().len() <= 30);
    }
    #[test]
    fn hdc_ls_diagnostic_is_not_an_existing_file() {
        assert!(!ls_reports_file("ls: file: No such file or directory\n"));
        assert!(ls_reports_file("cache-data.pack\n"));
    }
    #[test]
    fn resource_tree_expands_nested_files_in_stable_order() {
        let temp = std::env::temp_dir().join(format!("hm-tree-{}", std::process::id()));
        fs::create_dir_all(temp.join("Bundle/nested/deeper")).unwrap();
        fs::create_dir_all(temp.join("Bundle/empty")).unwrap();
        fs::write(temp.join("Bundle/Info.plist"), b"info").unwrap();
        fs::write(temp.join("Bundle/nested/deeper/Assets.car"), b"assets").unwrap();
        fs::write(temp.join("Bundle/named.strings"), b"names").unwrap();
        let files = resource_files(&temp.join("Bundle"))
            .unwrap()
            .iter()
            .map(|path| {
                path.strip_prefix(temp.join("Bundle"))
                    .unwrap()
                    .to_path_buf()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            files,
            [
                PathBuf::from("Info.plist"),
                PathBuf::from("named.strings"),
                PathBuf::from("nested").join("deeper").join("Assets.car"),
            ]
        );
        assert!(resource_files(&temp.join("Bundle/Info.plist")).is_err());
        fs::remove_dir_all(temp).unwrap();
    }
    #[test]
    fn sha_listing_requires_a_real_digest() {
        assert_eq!(
            reported_sha256(
                "791ddc4c9155a8c85dc322e5e492fca89ad37142e661aac6972cdb471caa4687  file\n"
            ),
            Some("791ddc4c9155a8c85dc322e5e492fca89ad37142e661aac6972cdb471caa4687")
        );
        assert_eq!(reported_sha256(""), None);
        assert_eq!(reported_sha256("sha256sum: file: No such file\n"), None);
    }
    #[test]
    #[ignore = "requires local simulator resources"]
    fn simulator_resources_exist_in_the_staging_source() {
        let root = Path::new(IOS_ROOT);
        for relative in SIMULATOR_RESOURCE_FILES {
            assert!(
                root.join(relative).is_file(),
                "missing staged resource {relative}"
            );
        }
    }
    #[test]
    #[ignore = "requires a local guest firmware image"]
    fn firmware_resources_match_the_guest_build() {
        let build = guest_build().unwrap();
        let firmware = firmware_root().expect(
            "the firmware image for the guest build must be mounted or available",
        );
        let version = plist::Value::from_file(
            firmware.join("System/Library/CoreServices/SystemVersion.plist"),
        )
        .unwrap();
        assert_eq!(
            version
                .as_dictionary()
                .and_then(|dict| dict.get("ProductBuildVersion"))
                .and_then(plist::Value::as_string),
            Some(build.as_str()),
            "firmware resources must come from the build the guest code runs"
        );
        for relative in FIRMWARE_RESOURCE_FILES {
            assert!(
                firmware.join(relative).is_file(),
                "missing firmware resource {relative}"
            );
        }
        for relative in FIRMWARE_RESOURCE_TREES {
            assert!(
                !resource_files(&firmware.join(relative)).unwrap().is_empty(),
                "empty firmware resource tree {relative}"
            );
        }
    }
    #[test]
    fn package_install_replaces_existing_module_payload() {
        let args = package_install_args(&["/data/local/tmp/guest.hap".into()]);
        assert_eq!(&args[..6], ["shell", "bm", "install", "-r", "-d", "-p"]);
    }
    #[test]
    fn generated_profile_migration_preserves_old_guests() {
        let mut data = j!({"modules":{"guest_new_1234":{"srcPath":"./apps/guest_new_1234"}}});
        merge_profile_modules(&mut data, r#"
            {"name":"guest_old_5678","srcPath":"./apps/guest_old_5678","targets":[]},
            {"name":"guest_other_abcd","srcPath":"./apps/guest_other_abcd","targets":[]},
        "#).unwrap();
        assert_eq!(data["modules"].as_object().unwrap().len(),3);
        assert_eq!(data["modules"]["guest_old_5678"]["srcPath"],"./apps/guest_old_5678");
        assert!(merge_profile_modules(&mut data,r#"{"name":"guest_bad","srcPath":"../../elsewhere"},"#).is_err());
    }
    #[test]
    fn guest_template_placeholders_match_installer_substitutions() {
        fn collect(dir: &Path, found: &mut BTreeSet<String>) {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    collect(&path, found);
                } else if let Ok(text) = fs::read_to_string(&path) {
                    let mut rest = text.as_str();
                    while let Some(start) = rest.find("__HM_") {
                        let tail = &rest[start..];
                        let Some(end) = tail[5..].find("__") else {
                            break;
                        };
                        let token = &tail[..5 + end + 2];
                        found.insert(token.to_string());
                        rest = &tail[5 + end + 2..];
                    }
                }
            }
        }
        let template = root().join("templates/apphost");
        let mut found = BTreeSet::new();
        collect(&template, &mut found);
        let handled: BTreeSet<String> = GUEST_TEMPLATE_SUBSTITUTIONS
            .iter()
            .map(|(_, placeholder)| (*placeholder).to_string())
            .collect();
        assert_eq!(
            found, handled,
            "templates/apphost and GUEST_TEMPLATE_SUBSTITUTIONS disagree"
        );
        for &(relative, placeholder) in GUEST_TEMPLATE_SUBSTITUTIONS {
            let text = fs::read_to_string(template.join(relative)).unwrap();
            assert!(
                text.contains(placeholder),
                "{relative} must contain {placeholder}"
            );
        }
    }
}
