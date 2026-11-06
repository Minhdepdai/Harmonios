//! App-oriented frontend for independently installed guest HAP modules.
use super::{device, fixtures, json, root, write, write_json, Result};
use serde_json::{json as j, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const HOST_BUNDLE: &str = "fun.oboard.hamintosh";
const GUEST_ABILITY: &str = "GuestAbility";
const DEBUG_LOG_TAGS: &str = "Harmonios,HarmoniosScene,HarmoniosCARenderer,HarmoniosGuest,HarmoniosReport,HarmoniosTouch,AppRunner,HarmoniosSignal";
const HELP: &str = "harmonios install <App.ipa|App.app> [--device ID] [--launch]\nharmonios setup runtime|ioscache [--device ID] [--output DIR] [--force]\nharmonios run <bundle-id> [--device ID] [--fast]\nharmonios debug <bundle-id> [run|collect|logs|status|threads|memory|crashes|screenshot|report|frames|analyze|stop]\nharmonios apps\n\nOptions: --device ID --bundle HOST_ID --output DIR --timeout SECONDS --no-screenshot\n         --fast: directly launch the registered independent guest HAP\n         --no-launch: install only (default); --launch: install and launch\n\nDebug defaults to run, saving the report, screenshot and timeout evidence (180s default).\ndebug collect captures the current independent HAP without launching it.\nreport/analyze use the latest local report; logs/status/screenshot/stop use HDC.\nThe bundle-id is the guest's CFBundleIdentifier; --bundle is the Harmony host.";

#[derive(Default, Debug)]
struct Options {
    device: Option<String>,
    host: Option<String>,
    output: Option<String>,
    timeout: Option<String>,
    fast: bool,
    rebuild: bool,
    launch: bool,
    no_launch: bool,
    guest_only: bool,
    force: bool,
    no_screenshot: bool,
}
impl Options {
    fn parse(args: &[String]) -> Result<Self> {
        let mut o = Self::default();
        let mut i = 0;
        while i < args.len() {
            let key = args[i].as_str();
            match key {
                "--device" | "--bundle" | "--output" | "--timeout" => {
                    i += 1;
                    let value = args
                        .get(i)
                        .filter(|v| !v.starts_with('-') && !v.is_empty())
                        .ok_or_else(|| format!("{key} requires a value"))?
                        .clone();
                    match key {
                        "--device" => o.device = Some(value),
                        "--bundle" => {
                            valid_id(&value)?;
                            o.host = Some(value);
                        }
                        "--output" => o.output = Some(value),
                        _ => {
                            let seconds = value.parse::<f64>().map_err(|_| "invalid --timeout")?;
                            if !seconds.is_finite() || seconds <= 0.0 || seconds > 86400.0 {
                                return Err("--timeout must be in (0, 86400] seconds".into());
                            }
                            o.timeout = Some(value);
                        }
                    }
                }
                "--fast" => o.fast = true,
                "--rebuild" => o.rebuild = true,
                "--launch" => o.launch = true,
                "--no-launch" => o.no_launch = true,
                "--guest-only" => o.guest_only = true,
                "--force" => o.force = true,
                "--no-screenshot" => o.no_screenshot = true,
                _ => return Err(format!("unknown option: {key}\n{HELP}")),
            }
            i += 1;
        }
        if o.fast && o.rebuild {
            return Err("--fast conflicts with --rebuild".into());
        }
        if o.launch && o.no_launch {
            return Err("--launch conflicts with --no-launch".into());
        }
        Ok(o)
    }
    fn device_args(&self, output: &Path) -> Vec<String> {
        let mut a = vec![
            "--output".into(),
            output.to_string_lossy().into_owned(),
            "--ability".into(),
            "HarmoniosSpecifiedAbility".into(),
        ];
        for (key, value) in [
            ("--device", &self.device),
            ("--bundle", &self.host),
            ("--timeout", &self.timeout),
        ] {
            if let Some(v) = value {
                a.extend([key.into(), v.clone()]);
            }
        }
        if self.no_screenshot {
            a.push("--no-screenshot".into());
        }
        a
    }
}

fn setup_args(kind: &str, o: &Options) -> Result<Vec<String>> {
    if !matches!(kind, "runtime" | "ioscache") {
        return Err("setup expects runtime or ioscache".into());
    }
    let mut args = vec![
        "python3".into(),
        root()
            .join("tools/setup_harmonios.py")
            .to_string_lossy()
            .into_owned(),
        kind.into(),
    ];
    for (key, value) in [("--device", &o.device), ("--output", &o.output)] {
        if let Some(value) = value {
            args.extend([key.into(), value.clone()]);
        }
    }
    if o.force {
        args.push("--force".into());
    }
    Ok(args)
}

fn debug_timeout(o: &Options) -> Result<Duration> {
    let seconds = o
        .timeout
        .as_deref()
        .unwrap_or("180")
        .parse::<f64>()
        .map_err(|_| "invalid --timeout")?;
    Ok(Duration::from_secs_f64(seconds))
}

fn valid_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 255
        || id.starts_with('.')
        || id.ends_with('.')
        || id.contains("..")
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(format!("invalid bundle identifier: {id}"));
    }
    Ok(())
}
fn manifest() -> PathBuf {
    root().join("harmonios/src/main/resources/rawfile/target/manifest.json")
}
fn registry_path() -> PathBuf {
    root().join("artifacts/cli/apps.json")
}
fn load_registry() -> Result<Value> {
    let p = registry_path();
    if !p.exists() {
        return Ok(j!({"schemaVersion":1,"apps":{}}));
    }
    let v = json(&p)?;
    if v["schemaVersion"] != 1 || !v["apps"].is_object() {
        return Err("invalid CLI app registry".into());
    }
    Ok(v)
}
fn save_registry(v: &Value) -> Result<()> {
    let path = registry_path();
    let temp = path.with_extension("json.tmp");
    write_json(&temp, v)?;
    fs::rename(temp, path).map_err(|e| e.to_string())
}
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(from).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let ty = entry.file_type().map_err(|e| e.to_string())?;
        // Prepared bundles have already passed the importer's path/link checks.
        if ty.is_symlink() {
            return Err("unexpected symlink in prepared bundle".into());
        }
        if ty.is_dir() {
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        } else {
            fs::copy(entry.path(), to.join(entry.file_name())).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
fn cache_app(m: &Value) -> Result<PathBuf> {
    let id = m["bundleId"].as_str().ok_or("manifest missing bundleId")?;
    valid_id(id)?;
    let dir = m["bundleDirectory"]
        .as_str()
        .ok_or("manifest missing bundleDirectory")?;
    if dir.contains(['/', '\\']) || !dir.ends_with(".app") || dir == ".." {
        return Err("invalid bundleDirectory".into());
    }
    let parent = root().join("artifacts/cli/apps").join(id);
    let temp = parent.join("incoming").join(dir);
    if parent.join("incoming").exists() {
        fs::remove_dir_all(parent.join("incoming")).map_err(|e| e.to_string())?;
    }
    copy_tree(&root().join("artifacts/imported").join(dir), &temp)?;
    let cached = parent.join(dir);
    if cached.exists() {
        fs::remove_dir_all(&cached).map_err(|e| e.to_string())?;
    }
    fs::rename(&temp, &cached).map_err(|e| e.to_string())?;
    Ok(cached)
}
fn output_dir(o: &Options, id: &str) -> Result<PathBuf> {
    if let Some(path) = &o.output {
        return std::path::absolute(path).map_err(|e| e.to_string());
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis();
    Ok(root()
        .join("artifacts/debug")
        .join(id)
        .join(format!("{now}-{}", std::process::id())))
}

fn required_string(value: &Value, key: &str) -> Result<String> {
    value[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| format!("guest HAP metadata missing {key}"))
}

fn valid_module_name(module: &str) -> bool {
    module.len() <= 54
        && module.starts_with("guest_")
        && module
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn installer_args(o: &Options, target: &Path, output: &Path) -> Vec<String> {
    let mut args = vec![
        "python3".into(),
        root()
            .join("tools/install_guest_hap.py")
            .to_string_lossy()
            .into_owned(),
        "--launcher".into(),
        "--target".into(),
        target.to_string_lossy().into_owned(),
        "--output".into(),
        output.to_string_lossy().into_owned(),
    ];
    if let Some(device) = &o.device {
        args.extend(["--device".into(), device.clone()]);
    }
    if o.launch {
        args.push("--launch".into());
    }
    args
}

fn parse_installer_result(
    success: bool,
    stdout: &[u8],
    stderr: &[u8],
    launch_requested: bool,
) -> Result<Value> {
    let mut value: Value = serde_json::from_slice(stdout).map_err(|error| {
        format!(
            "invalid independent guest HAP installer output: {error}; stdout: {}; stderr: {}",
            String::from_utf8_lossy(stdout),
            String::from_utf8_lossy(stderr)
        )
    })?;
    if !success || value["ok"] != true {
        let detail = value["error"].as_str().unwrap_or("installer failed");
        let log = value["log"].as_str().unwrap_or("no log path reported");
        return Err(format!(
            "independent guest HAP installation failed: {detail}; log: {log}; stderr: {}",
            String::from_utf8_lossy(stderr)
        ));
    }
    let module = required_string(&value, "moduleName")?;
    if !valid_module_name(&module) {
        return Err(format!("invalid guest moduleName: {module}"));
    }
    required_string(&value, "hap")?;
    if value["abilityName"].is_null() {
        value["abilityName"] = j!(GUEST_ABILITY);
    }
    if value["hostBundle"].is_null() {
        value["hostBundle"] = j!(HOST_BUNDLE);
    }
    valid_id(&required_string(&value, "abilityName")?)?;
    valid_id(&required_string(&value, "hostBundle")?)?;
    if launch_requested && value["launch"] != true {
        return Err("independent guest HAP installer did not confirm launch".into());
    }
    Ok(value)
}

fn install_independent_guest(o: &Options, target: &Path, output: &Path) -> Result<Value> {
    let args = installer_args(o, target, output);
    let result = Command::new(&args[0])
        .args(&args[1..])
        .current_dir(root())
        .output()
        .map_err(|error| format!("could not run {}: {error}", args[0]))?;
    parse_installer_result(
        result.status.success(),
        &result.stdout,
        &result.stderr,
        o.launch,
    )
}

fn guest_launch_args(entry: &Value, device: Option<&str>) -> Result<[Vec<String>; 2]> {
    let module = required_string(entry, "moduleName")?;
    let ability = required_string(entry, "abilityName")?;
    let host = required_string(entry, "hostBundle")?;
    if !valid_module_name(&module) {
        return Err(format!("invalid registered guest moduleName: {module}"));
    }
    valid_id(&ability)?;
    valid_id(&host)?;
    let mut prefix = vec!["hdc".to_string()];
    if let Some(device) = device {
        prefix.extend(["-t".into(), device.into()]);
    }
    let mut stop = prefix.clone();
    stop.extend([
        "shell".into(),
        "aa".into(),
        "force-stop".into(),
        host.clone(),
    ]);
    let mut start = prefix;
    start.extend([
        "shell".into(),
        "aa".into(),
        "start".into(),
        "-b".into(),
        host,
        "-m".into(),
        module,
        "-a".into(),
        ability,
    ]);
    Ok([stop, start])
}

fn launch_registered_guest_output(entry: &Value, device: Option<&str>) -> Result<String> {
    let [stop, start] = guest_launch_args(entry, device)?;
    let stopped = super::run(Command::new(&stop[0]).args(&stop[1..]))?;
    let output = super::run(Command::new(&start[0]).args(&start[1..]))?;
    if !output.contains("start ability successfully") {
        return Err(format!("guest ability launch failed: {output}"));
    }
    Ok(format!("{stopped}{output}"))
}

fn launch_registered_guest(entry: &Value, device: Option<&str>) -> Result<()> {
    launch_registered_guest_output(entry, device).map(|_| ())
}

fn hdc_args(device: Option<&str>, args: &[&str]) -> Vec<String> {
    let mut result = vec!["hdc".to_string()];
    if let Some(device) = device {
        result.extend(["-t".into(), device.into()]);
    }
    result.extend(args.iter().map(|arg| (*arg).into()));
    result
}

fn hdc_call(device: Option<&str>, args: &[&str]) -> Result<String> {
    let args = hdc_args(device, args);
    let output = Command::new(&args[0])
        .args(&args[1..])
        .output()
        .map_err(|error| format!("could not run hdc: {error}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if !output.status.success() || text.contains("[Fail]") || text.contains("Permission denied") {
        return Err(format!("HDC command failed: {text}"));
    }
    Ok(text)
}

fn guest_report_remote(entry: &Value) -> Result<String> {
    let module = required_string(entry, "moduleName")?;
    if !valid_module_name(&module) {
        return Err(format!("invalid registered guest moduleName: {module}"));
    }
    Ok(format!(
        "data/storage/el2/base/haps/{module}/files/compat-report.json"
    ))
}

fn debug_report_ready(report: &Value, guest: &str, started_ms: u64, collect_only: bool) -> bool {
    report["target"]["bundleId"] == guest
        && report["dyldBootstrap"]["status"]
            .as_str()
            .is_some_and(|status| !status.is_empty())
        && (collect_only
            || report["timestamp"]
                .as_u64()
                .is_some_and(|timestamp| timestamp >= started_ms))
}

fn debug_target_image_error(
    report: &Value,
    guest: &str,
    started_ms: u64,
    collect_only: bool,
) -> Option<String> {
    let current = report["target"]["bundleId"] == guest
        && (collect_only
            || report["timestamp"]
                .as_u64()
                .is_some_and(|timestamp| timestamp >= started_ms));
    if current && report["targetImage"]["status"] == "layout-mismatch" {
        return Some(format!(
            "guest AOT target layout-mismatch for {guest}; reinstall its App.app with harmonios install before debugging"
        ));
    }
    None
}

fn device_time(device: Option<&str>) -> u64 {
    hdc_call(device, &["shell", "date", "+%s%3N"])
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis() as u64
        })
}

fn capture_debug_screenshot(device: Option<&str>, out: &Path) -> Result<()> {
    let remote = format!("/data/local/tmp/harmonios-shot-{}.jpeg", std::process::id());
    let local = out.join("harmonios-latest.jpeg");
    if local.exists() {
        fs::remove_file(&local).map_err(|error| error.to_string())?;
    }
    hdc_call(device, &["shell", "snapshot_display", "-f", &remote])?;
    let local_arg = local.to_string_lossy().into_owned();
    let received = hdc_call(device, &["file", "recv", &remote, &local_arg]);
    let _ = hdc_call(device, &["shell", "rm", "-f", &remote]);
    received?;
    let bytes = fs::read(&local).map_err(|error| error.to_string())?;
    if !bytes.starts_with(&[0xff, 0xd8]) || !bytes.ends_with(&[0xff, 0xd9]) {
        return Err(format!("incomplete JPEG screenshot: {}", local.display()));
    }
    Ok(())
}

fn save_debug_evidence(device: Option<&str>, out: &Path, no_screenshot: bool) -> Result<()> {
    let runtime = hdc_call(
        device,
        &["shell", "hilog", "-x", "-T", DEBUG_LOG_TAGS],
    )
    .unwrap_or_else(|error| error);
    write(&out.join("runtime.log"), runtime)?;
    let records = hdc_call(device, &["shell", "hilog", "-x", "-T", "HarmoniosReport"])
        .unwrap_or_else(|error| error);
    write(&out.join("report-device.log"), records)?;
    let system = hdc_call(device, &["shell", "hilog", "-x"]).unwrap_or_else(|error| error);
    write(&out.join("system.log"), system)?;

    let mut screenshot_error = None;
    let captured = if no_screenshot {
        false
    } else {
        match capture_debug_screenshot(device, out) {
            Ok(()) => true,
            Err(error) => {
                screenshot_error = Some(error);
                false
            }
        }
    };
    let reason = if no_screenshot {
        "disabled by caller".to_string()
    } else if captured {
        "captured after independent HAP diagnostics".to_string()
    } else {
        screenshot_error
            .clone()
            .unwrap_or_else(|| "screenshot unavailable".into())
    };
    write_json(
        &out.join("screenshot-state.json"),
        &j!({"captured":captured,"reason":reason}),
    )?;
    if let Some(error) = screenshot_error {
        return Err(error);
    }
    Ok(())
}

fn poll_independent_report(
    id: &str,
    entry: &Value,
    o: &Options,
    out: &Path,
    started_ms: u64,
    collect_only: bool,
) -> Result<()> {
    let host = required_string(entry, "hostBundle")?;
    valid_id(&host)?;
    let remote = guest_report_remote(entry)?;
    let timeout = debug_timeout(o)?;
    let deadline = Instant::now() + timeout;
    let partial = out.join("device-report.partial.json");
    let partial_arg = partial.to_string_lossy().into_owned();
    let report_path = out.join("device-compat-report.json");
    let mut last_error;
    loop {
        match hdc_call(
            o.device.as_deref(),
            &["file", "recv", "-b", &host, &remote, &partial_arg],
        ) {
            Ok(_) => match json(&partial) {
                Ok(report) if debug_report_ready(&report, id, started_ms, collect_only) => {
                    write_json(&report_path, &report)?;
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&j!({
                            "report":report_path,
                            "status":report["dyldBootstrap"]["status"],
                            "traps":report["dyldBootstrap"]["traps"],
                            "signal":report["dyldBootstrap"]["signal"],
                            "appExecuted":report["preflight"]["appExecuted"],
                            "detail":report["dyldBootstrap"]["detail"],
                            "frameDiagnostics":report["frameDiagnostics"]
                        }))
                        .unwrap()
                    );
                    return Ok(());
                }
                Ok(report) => {
                    if let Some(error) =
                        debug_target_image_error(&report, id, started_ms, collect_only)
                    {
                        return Err(error);
                    }
                    last_error = "report is stale, belongs to another guest, or has no dyld status".into()
                }
                Err(error) => last_error = format!("invalid report JSON: {error}"),
            },
            Err(error) => last_error = error,
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "diagnostic timeout after {} seconds waiting for {remote}: {last_error}",
                timeout.as_secs_f64()
            ));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn debug_independent_guest(
    action: &str,
    id: &str,
    entry: &Value,
    o: &Options,
    out: &Path,
) -> Result<()> {
    fs::create_dir_all(out).map_err(|error| error.to_string())?;
    for name in [
        "device-compat-report.json",
        "device-report.partial.json",
        "harmonios-latest.jpeg",
    ] {
        let path = out.join(name);
        if path.exists() {
            fs::remove_file(path).map_err(|error| error.to_string())?;
        }
    }
    let collect_only = action == "collect";
    let started_ms = if collect_only {
        0
    } else {
        device_time(o.device.as_deref())
    };
    write_json(
        &out.join("debug-request.json"),
        &j!({"action":action,"guest":id,"moduleName":entry["moduleName"],
            "abilityName":entry["abilityName"],"startedDeviceMillis":started_ms,
            "timeoutSeconds":debug_timeout(o)?.as_secs_f64()}),
    )?;

    let mut result = if collect_only {
        Ok(())
    } else {
        match launch_registered_guest_output(entry, o.device.as_deref()) {
            Ok(log) => {
                write(&out.join("launch.log"), log)?;
                Ok(())
            }
            Err(error) => {
                write(&out.join("launch.log"), &error)?;
                Err(error)
            }
        }
    };
    if result.is_ok() {
        result = poll_independent_report(id, entry, o, out, started_ms, collect_only);
    }
    let evidence = save_debug_evidence(o.device.as_deref(), out, o.no_screenshot);
    match (result, evidence) {
        (Ok(()), Ok(())) => {
            println!("==> evidence: {}", out.display());
            Ok(())
        }
        (Err(primary), Ok(())) => Err(format!("{primary}; evidence: {}", out.display())),
        (Ok(()), Err(evidence)) => Err(format!(
            "debug evidence capture failed: {evidence}; evidence: {}",
            out.display()
        )),
        (Err(primary), Err(evidence)) => Err(format!(
            "{primary}; evidence capture also failed: {evidence}; evidence: {}",
            out.display()
        )),
    }
}
pub(super) fn execute(args: &[String]) -> Result<()> {
    if args.iter().any(|s| s == "--help" || s == "-h") {
        println!("{HELP}");
        return Ok(());
    }
    let mut registry = load_registry()?;
    let command = args.first().map(String::as_str).ok_or("missing command")?;
    if command == "apps" {
        if args.len() != 1 {
            return Err("apps takes no options".into());
        }
        println!("{}", serde_json::to_string_pretty(&registry).unwrap());
        return Ok(());
    }
    let input = args.get(1).ok_or(HELP)?;
    let mut offset = 2;
    let action = if command == "debug" && args.get(2).is_some_and(|s| !s.starts_with('-')) {
        offset = 3;
        args[2].as_str()
    } else {
        "run"
    };
    let o = Options::parse(&args[offset..])?;
    // Read-only tools remain usable while a long build/run holds selection.
    let _selection_lock = if command == "install" || matches!(action, "run" | "collect") {
        let lock_path = root().join("artifacts/cli/apps.lock");
        fs::create_dir_all(lock_path.parent().unwrap()).map_err(|e| e.to_string())?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock_path)
            .map_err(|e| e.to_string())?;
        lock.try_lock().map_err(|_| {
            "another app selection/build/run is active; logs/status/threads remain available"
        })?;
        registry = load_registry()?;
        Some(lock)
    } else {
        None
    };
    if command == "setup" {
        if o.fast
            || o.rebuild
            || o.launch
            || o.no_launch
            || o.guest_only
            || o.no_screenshot
            || o.host.is_some()
            || o.timeout.is_some()
        {
            return Err("setup accepts only --device, --output and --force".into());
        }
        let args = setup_args(input, &o)?;
        let output = super::run(
            Command::new(&args[0])
                .args(&args[1..])
                .current_dir(root()),
        )?;
        print!("{output}");
        return Ok(());
    }
    if command == "install" {
        if o.force {
            return Err("--force applies only to setup".into());
        }
        if o.fast || o.rebuild {
            return Err(
                "install uses a fresh preparation; --fast/--rebuild are run/debug options".into(),
            );
        }
        if o.guest_only {
            return Err("--guest-only is no longer supported; use harmonios install <App.ipa|App.app> to build and install an independent guest HAP".into());
        }
        if o.host.as_deref().is_some_and(|host| host != HOST_BUNDLE) {
            return Err(format!(
                "independent guest HAP installation currently requires --bundle {HOST_BUNDLE}"
            ));
        }
        let source = Path::new(input)
            .canonicalize()
            .map_err(|e| format!("{input}: {e}"))?;
        if source.is_dir() && source.extension().is_some_and(|s| s == "app") {
            fixtures::prepare_app(&source)?;
        } else if source.is_file() && source.extension().is_some_and(|s| s == "ipa") {
            fixtures::prepare_ipa(Some(&source))?;
        } else {
            return Err("install requires an .ipa file or .app directory".into());
        }
        let staged_manifest = manifest();
        let m = json(&staged_manifest)?;
        let id = m["bundleId"].as_str().ok_or("manifest missing bundleId")?;
        let cached = cache_app(&m)?;
        let out = output_dir(&o, id)?;
        let result = install_independent_guest(&o, staged_manifest.parent().unwrap(), &out);
        // Retain a recoverable import even when deployment fails. 'installed'
        // explicitly distinguishes registration from a successful deployment.
        let previous_report = registry["apps"][id]["latestOutput"].clone();
        registry["apps"][id] = j!({"source":source,"cachedApp":cached,"manifest":m,"installed":result.is_ok(),"latestOperationOutput":out,"latestOutput":previous_report});
        if let Ok(deployment) = &result {
            for key in ["moduleName", "abilityName", "hostBundle", "hap"] {
                registry["apps"][id][key] = deployment[key].clone();
            }
        }
        save_registry(&registry)?;
        result?;
        println!("==> installed independent guest HAP {id}; start with: harmonios run {id}");
        return Ok(());
    }
    valid_id(input)?;
    if !matches!(
        action,
        "run"
            | "collect"
            | "logs"
            | "status"
            | "threads"
            | "memory"
            | "crashes"
            | "screenshot"
            | "report"
            | "frames"
            | "analyze"
            | "stop"
    ) {
        return Err(format!("unknown debug action: {action}\n{HELP}"));
    }
    if action != "run" && (o.fast || o.rebuild) {
        return Err("--fast/--rebuild apply only to run/debug run".into());
    }
    if o.guest_only || o.launch || o.no_launch {
        return Err("--guest-only/--launch/--no-launch are install options".into());
    }
    if o.force {
        return Err("--force applies only to setup".into());
    }
    if action == "run" && o.rebuild {
        return Err("--rebuild is not supported for independent guest HAPs; reinstall with harmonios install <App.ipa|App.app>".into());
    }
    let entry = registry["apps"]
        .get(input)
        .ok_or_else(|| {
            format!("unknown app {input}; use harmonios install <App.ipa|App.app> first")
        })?
        .clone();
    if matches!(action, "report" | "frames" | "analyze") {
        let out = o
            .output
            .as_deref()
            .or_else(|| entry["latestOutput"].as_str())
            .ok_or("no previous debug output")?;
        let report = Path::new(out).join("device-compat-report.json");
        let data = json(&report)?;
        verify_report_target(&data, input)?;
        let result = match action {
            "frames" => data["frameDiagnostics"].clone(),
            "report" => data,
            _ => match super::reports::fault(&report) {
                Ok(v) => v,
                Err(error) => j!({"symbolicationAvailable":false,"symbolicationError":error,
                    "target":data["target"]["bundleId"],"status":data["dyldBootstrap"]["status"],
                    "signal":data["dyldBootstrap"]["signal"],"faultPc":data["dyldBootstrap"]["faultPc"],
                    "faultAddress":data["dyldBootstrap"]["faultAddress"],
                    "scene":data["dyldBootstrap"]["scene"],"detail":data["dyldBootstrap"]["detail"],
                    "frameDiagnostics":data["frameDiagnostics"]}),
            },
        };
        println!("{}", serde_json::to_string_pretty(&result).unwrap());
        return Ok(());
    }
    let out = output_dir(&o, input)?;
    let mut a = o.device_args(&out);
    a.extend(["--guest-id".into(), input.clone()]);
    if action != "run" && action != "collect" {
        return device::app_debug_action(action, input, &a, &out);
    }
    if action == "run" && command == "run" {
        // Plain run intentionally returns after launch. Use debug run to wait
        // for diagnostics and preserve report/screenshot/log evidence.
        let result = launch_registered_guest(&entry, o.device.as_deref());
        registry["apps"][input]["latestOperationOutput"] = j!(out);
        save_registry(&registry)?;
        result?;
        println!("==> launched independent guest HAP {input}");
        return Ok(());
    }
    let result = debug_independent_guest(action, input, &entry, &o, &out);
    registry["apps"][input]["latestOperationOutput"] = j!(out);
    registry["apps"][input]["latestOutput"] = j!(out);
    save_registry(&registry)?;
    result?;
    let report = json(&out.join("device-compat-report.json"))?;
    verify_report_target(&report, input)?;
    verify_report_fault(&report)?;
    Ok(())
}

fn verify_report_target(report: &Value, expected: &str) -> Result<()> {
    if report["target"]["bundleId"] != expected {
        return Err(format!(
            "collected report belongs to {}, requested {expected}; evidence retained",
            report["target"]["bundleId"]
        ));
    }
    Ok(())
}

fn verify_report_fault(report: &Value) -> Result<()> {
    let bootstrap = &report["dyldBootstrap"];
    if bootstrap["signal"].as_u64().is_some_and(|s| s != 0) || bootstrap["scene"]["faulted"] == true
    {
        return Err(format!(
            "guest fault captured: status={}, signal={}; evidence retained",
            bootstrap["status"], bootstrap["signal"]
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn options(s: &[&str]) -> Result<Options> {
        Options::parse(&s.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }
    #[test]
    fn forwards_screenshot_suppression_to_device_collection() {
        let options = options(&["--no-screenshot"]).unwrap();
        assert!(options
            .device_args(Path::new("evidence"))
            .iter()
            .any(|a| a == "--no-screenshot"));
    }
    #[test]
    fn captured_guest_fault_is_not_a_success_exit() {
        assert!(verify_report_fault(&j!({"dyldBootstrap":{"signal":5}})).is_err());
        assert!(
            verify_report_fault(&j!({"dyldBootstrap":{"signal":0,"scene":{"faulted":true}}}))
                .is_err()
        );
        assert!(verify_report_fault(&j!({"dyldBootstrap":{"signal":0}})).is_ok());
    }
    #[test]
    fn report_must_belong_to_requested_app() {
        let report = j!({"target":{"bundleId":"org.example.a"}});
        assert!(verify_report_target(&report, "org.example.a").is_ok());
        assert!(verify_report_target(&report, "org.example.b").is_err());
        assert!(verify_report_target(&j!({}), "org.example.a").is_err());
    }
    #[test]
    fn rejects_unsafe_ids() {
        for id in ["", "../app", "a/b", "a;id", "a..b", ".a", "a."] {
            assert!(valid_id(id).is_err(), "{id}");
        }
        assert!(valid_id("org.harmonios.contentmatrix.b").is_ok());
    }
    #[test]
    fn rejects_ambiguous_or_incomplete_options() {
        for a in [
            vec!["--device"],
            vec!["--output", "--fast"],
            vec!["--fast", "--rebuild"],
            vec!["--launch", "--no-launch"],
            vec!["--unknown"],
            vec!["--timeout", "NaN"],
            vec!["--timeout", "0"],
        ] {
            assert!(options(&a).is_err(), "{a:?}");
        }
    }
    #[test]
    fn forwards_device_selection_and_output() {
        let o = options(&[
            "--device",
            "phone",
            "--bundle",
            "my.host",
            "--timeout",
            "12",
            "--fast",
        ])
        .unwrap();
        let args = o.device_args(Path::new("evidence"));
        assert!(args.windows(2).any(|w| w == ["--device", "phone"]));
        assert!(args
            .windows(2)
            .any(|w| w == ["--ability", "HarmoniosSpecifiedAbility"]));
        assert!(o.fast);
    }

    #[test]
    fn independent_installer_receives_launcher_target_and_device() {
        let o = options(&["--device", "phone", "--launch"]).unwrap();
        let args = installer_args(&o, Path::new("staged/target"), Path::new("evidence"));
        assert_eq!(args[0], "python3");
        assert!(args.iter().any(|arg| arg == "--launcher"));
        assert!(args.iter().any(|arg| arg == "--launch"));
        assert!(args.windows(2).any(|w| w == ["--device", "phone"]));
        assert!(args.windows(2).any(|w| w == ["--target", "staged/target"]));
        assert!(args.windows(2).any(|w| w == ["--output", "evidence"]));
    }

    #[test]
    fn installer_json_provides_registered_guest_identity() {
        let output = br#"{"ok":true,"moduleName":"guest_demo_12345678","hap":"/tmp/guest.hap","launch":false}"#;
        let deployment = parse_installer_result(true, output, b"", false).unwrap();
        assert_eq!(deployment["moduleName"], "guest_demo_12345678");
        assert_eq!(deployment["abilityName"], GUEST_ABILITY);
        assert_eq!(deployment["hostBundle"], HOST_BUNDLE);
        assert_eq!(deployment["hap"], "/tmp/guest.hap");
        let [stop, start] = guest_launch_args(&deployment, Some("phone")).unwrap();
        assert_eq!(
            stop,
            [
                "hdc",
                "-t",
                "phone",
                "shell",
                "aa",
                "force-stop",
                HOST_BUNDLE
            ]
        );
        assert_eq!(
            start,
            [
                "hdc",
                "-t",
                "phone",
                "shell",
                "aa",
                "start",
                "-b",
                HOST_BUNDLE,
                "-m",
                "guest_demo_12345678",
                "-a",
                GUEST_ABILITY,
            ]
        );
    }

    #[test]
    fn installer_failure_retains_diagnostic_log_path() {
        let output = br#"{"ok":false,"error":"build failed","log":"/tmp/install.log"}"#;
        let error = parse_installer_result(false, output, b"", false).unwrap_err();
        assert!(error.contains("build failed"));
        assert!(error.contains("/tmp/install.log"));
    }

    #[test]
    fn setup_forwards_mode_device_output_and_force() {
        let o = options(&[
            "--device",
            "phone",
            "--output",
            "setup-evidence",
            "--force",
        ])
        .unwrap();
        let args = setup_args("ioscache", &o).unwrap();
        assert_eq!(args[0], "python3");
        assert!(args[1].ends_with("tools/setup_harmonios.py"));
        assert_eq!(args[2], "ioscache");
        assert!(args.windows(2).any(|w| w == ["--device", "phone"]));
        assert!(args
            .windows(2)
            .any(|w| w == ["--output", "setup-evidence"]));
        assert!(args.iter().any(|arg| arg == "--force"));
        assert!(setup_args("launcher", &o).is_err());
    }

    #[test]
    fn independent_debug_defaults_to_180_seconds_and_allows_override() {
        assert_eq!(debug_timeout(&Options::default()).unwrap(), Duration::from_secs(180));
        let o = options(&["--timeout", "12.5"]).unwrap();
        assert_eq!(debug_timeout(&o).unwrap(), Duration::from_secs_f64(12.5));
    }

    #[test]
    fn independent_report_path_uses_registered_module() {
        let entry = j!({"moduleName":"guest_demo_12345678"});
        assert_eq!(
            guest_report_remote(&entry).unwrap(),
            "data/storage/el2/base/haps/guest_demo_12345678/files/compat-report.json"
        );
        assert!(guest_report_remote(&j!({"moduleName":"harmonios"})).is_err());
    }

    #[test]
    fn debug_run_rejects_stale_reports_but_collect_accepts_current_guest() {
        let report = j!({"timestamp":100,"target":{"bundleId":"org.example.app"},
            "dyldBootstrap":{"status":"completed"}});
        assert!(debug_report_ready(&report, "org.example.app", 100, false));
        assert!(!debug_report_ready(&report, "org.example.app", 101, false));
        assert!(debug_report_ready(&report, "org.example.app", 101, true));
        let without_timestamp = j!({"target":{"bundleId":"org.example.app"},
            "dyldBootstrap":{"status":"completed"}});
        assert!(debug_report_ready(&without_timestamp, "org.example.app", 101, true));
        assert!(!debug_report_ready(&without_timestamp, "org.example.app", 101, false));
        assert!(!debug_report_ready(&report, "org.example.other", 100, true));
        assert!(!debug_report_ready(
            &j!({"timestamp":100,"target":{"bundleId":"org.example.app"},
                "dyldBootstrap":{"status":""}}),
            "org.example.app",
            100,
            true
        ));
    }

    #[test]
    fn debug_run_fails_fast_on_current_layout_mismatch() {
        let report = j!({"timestamp":100,"target":{"bundleId":"org.example.app"},
            "targetImage":{"status":"layout-mismatch"},"dyldBootstrap":{"status":""}});
        assert!(debug_target_image_error(&report, "org.example.app", 100, false).is_some());
        assert!(debug_target_image_error(&report, "org.example.app", 101, false).is_none());
        assert!(debug_target_image_error(&report, "org.example.other", 100, true).is_none());
        assert!(debug_target_image_error(&report, "org.example.app", 101, true).is_some());
    }
}
