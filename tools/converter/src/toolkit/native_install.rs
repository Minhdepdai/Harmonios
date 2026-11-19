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

const BUNDLE: &str = "fun.oboard.hamintosh";
const DEVICE: &str = "10.0.0.140:37269";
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
    let mut full = vec!["hdc".into(), "-t".into(), device.into()];
    full.extend_from_slice(args);
    let output = command(&full, log)?;
    if output.contains("[Fail]") || output.contains("Permission denied") {
        return Err(format!("HDC rejected command; log: {}", log.display()));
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
    let name = manifest["name"].as_str().ok_or("manifest missing name")?;
    let bundle = manifest["bundleId"]
        .as_str()
        .ok_or("manifest missing bundleId")?;
    let sha = manifest["sha256"]
        .as_str()
        .ok_or("manifest missing sha256")?;
    let mut stem = String::new();
    let mut underscore = false;
    for ch in name.to_lowercase().chars() {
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
    let hash = format!("{:x}", Sha256::digest(format!("{bundle}:{sha}").as_bytes()));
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
        let _ = std::os::unix::fs::symlink(link, oh.join(name));
    }
    let bundle = target_manifest["bundleId"].as_str().unwrap_or("");
    let ability = format!(
        "Guest_{}Ability",
        &format!("{:x}", Sha256::digest(bundle.as_bytes()))[..8]
    );
    let metadata = j!({"name":target_manifest["name"],"bundleId":bundle,"moduleName":module,"abilityName":ability,"version":target_manifest.get("version").and_then(Value::as_str).unwrap_or("1.0")});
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
fn stage_fonts(device: &str, output: &Path) -> Result<usize> {
    ensure_host_storage(device, output)?;
    let mut staged = 0;
    for relative in [
        "System/Library/PrivateFrameworks/FontServices.framework/CorePrivate/PingFangUI.ttc",
        "System/Library/Fonts/Core/SFUI.ttf",
        "System/Library/Fonts/CoreAddition/AppleColorEmoji-160px.ttc",
        // CoreEmoji.framework: UIKit/SwiftUI emoji resolution asserts when the
        // framework bundle is absent from the sysroot (CEMUtilityFunctions.cpp
        // "CoreEmoji framework bundle could not be found"), stalling launch.
        "System/Library/PrivateFrameworks/CoreEmoji.framework/Info.plist",
        "System/Library/PrivateFrameworks/CoreEmoji.framework/Emoticons.dat",
        "System/Library/PrivateFrameworks/CoreEmoji.framework/LocaleData-en.dat",
        "System/Library/PrivateFrameworks/CoreEmoji.framework/emoji.bitmap",
        "System/Library/PrivateFrameworks/CoreEmoji.framework/emoji.dat",
        "System/Library/PrivateFrameworks/CoreEmoji.framework/emojimeta.dat",
        "System/Library/PrivateFrameworks/CoreEmoji.framework/equivalences.plist",
        "System/Library/PrivateFrameworks/CoreEmoji.framework/monochrome_symbol.dat",
        "System/Library/PrivateFrameworks/CoreEmoji.framework/monochrome_symbolmeta.dat",
        // QuartzCore's Metal context asserts (ogl-metal.mm: "metallib_url != nil")
        // when the framework's default.metallib is absent, so the very first
        // CARenderer layer render aborts and no guest frame is ever produced.
        "System/Library/Frameworks/QuartzCore.framework/default.metallib",
    ] {
        let remote = format!("data/storage/el2/base/files/sysroot/{relative}");
        if remote_file_exists(device, &remote, output, "font-check.log") {
            continue;
        }
        stage_file(
            device,
            &Path::new(IOS_ROOT).join(relative),
            &remote,
            output,
            "font",
        )?;
        staged += 1;
    }
    Ok(staged)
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
    device: Option<&str>,
    target: &Path,
    output: &Path,
    launch: bool,
    force_cache: bool,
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
    let device = device.unwrap_or(DEVICE);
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
    let cache_reused = dumped.contains("ioscache") && !force_cache;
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
    let mut replace_modules = vec![module.clone()];
    if launcher_refresh {
        // The launcher is a HAP module: per-module uninstall forces native
        // re-extraction on same-version replacement, same as guests.
        replace_modules.push("harmonios".to_string());
    }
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
    let fonts_staged = stage_fonts(device, output)?;
    if launch {
        let _ = hdc(
            device,
            &[
                "shell".into(),
                "aa".into(),
                "force-stop".into(),
                BUNDLE.into(),
            ],
            &output.join("force-stop.log"),
        );
        let started = hdc(
            device,
            &[
                "shell".into(),
                "aa".into(),
                "start".into(),
                "-b".into(),
                BUNDLE.into(),
                "-m".into(),
                module.clone(),
                "-a".into(),
                ability.clone(),
            ],
            &output.join("launch.log"),
        )?;
        if !started.contains("start ability successfully") {
            return Err(format!("guest launch failed: {started}"));
        }
    }
    Ok(
        j!({"ok":true,"moduleName":module,"abilityName":ability,"hostBundle":BUNDLE,"hap":hap,"cacheReused":cache_reused,"cacheDataReused":cache_data_reused,"fontsStaged":fonts_staged,"retainedGuestModules":retained_modules,"launch":launch}),
    )
}
pub fn setup(kind: &str, device: Option<&str>, output: &Path, force: bool) -> Result<Value> {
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
    let device = device.unwrap_or(DEVICE);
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
    let fonts_staged = if kind == "runtime" {
        stage_fonts(device, output)?
    } else {
        0
    };
    Ok(
        j!({"ok":true,"component":kind,"moduleName":module,"reused":reused,"cacheDataReused":cache_data_reused,"fontsStaged":fonts_staged}),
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
        assert_eq!(
            module_name(&manifest).unwrap(),
            module_name(&manifest).unwrap()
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
