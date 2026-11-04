//! App-oriented frontend. Native target changes always go through the existing
//! prepare/build/sign/install pipeline; fast reuse is an explicit opt-in.
use super::{device, fixtures, json, root, write_json, Result};
use serde_json::{json as j, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const HELP: &str = "harmonios install <App.ipa|App.app> [--device ID] [--launch] [--guest-only]\nharmonios run <bundle-id> [--device ID] [--fast]\nharmonios debug <bundle-id> [run|collect|logs|status|threads|memory|crashes|screenshot|report|frames|analyze|stop]\nharmonios apps\n\nOptions: --device ID --bundle HOST_ID --output DIR --timeout SECONDS --no-screenshot\n         --fast: explicitly reuse the currently staged/signed host\n         --rebuild: prepare, incrementally build, sign and install (default)\n         --no-launch: install only (default); --launch: install and collect a run\n\nDebug defaults to run, saving the report, screenshot and timeout evidence.\nreport/analyze use the latest local report; logs/status/screenshot/stop use HDC.\nThe bundle-id is the guest's CFBundleIdentifier; --bundle is the Harmony host.";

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

fn check_fast(id: &str, entry: &Value) -> Result<()> {
    let staged = json(&manifest())?;
    if staged["bundleId"] != id || staged["sha256"] != entry["manifest"]["sha256"] {
        return Err(
            "--fast requires the same currently staged target; omit --fast to rebuild".into(),
        );
    }
    println!("==> fast reuse: assuming the selected device has this host build; omit --fast after code/device changes");
    Ok(())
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
    if command == "install" {
        if o.fast || o.rebuild {
            return Err(
                "install uses a fresh preparation; --fast/--rebuild are run/debug options".into(),
            );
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
        let m = json(&manifest())?;
        let id = m["bundleId"].as_str().ok_or("manifest missing bundleId")?;
        let cached = cache_app(&m)?;
        let out = output_dir(&o, id)?;
        let mut a = o.device_args(&out);
        a.extend(["--guest-id".into(), id.into()]);
        a.push("--no-launch".into());
        let result = if o.guest_only {
            device::push_guest(
                o.device.as_deref(),
                o.host.as_deref().unwrap_or("fun.oboard.hamintosh"),
            )
        } else {
            device::execute(&a, false)
        };
        // Retain a recoverable import even when deployment fails. 'installed'
        // explicitly distinguishes registration from a successful deployment.
        let previous_report = registry["apps"][id]["latestOutput"].clone();
        registry["apps"][id] = j!({"source":source,"cachedApp":cached,"manifest":m,"installed":result.is_ok(),"latestOperationOutput":out,"latestOutput":previous_report});
        if o.launch {
            registry["apps"][id]["latestOutput"] = j!(out);
        }
        save_registry(&registry)?;
        result?;
        if o.launch {
            a.retain(|v| v != "--no-launch");
            a.extend(["--skip-build".into(), "--skip-install".into()]);
            device::execute(&a, false)?;
            let report = json(&out.join("device-compat-report.json"))?;
            verify_report_target(&report, id)?;
            verify_report_fault(&report)?;
        }
        println!("==> installed {id}; start with: harmonios run {id}");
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
    if action == "run" {
        if o.fast {
            check_fast(input, &entry)?;
            a.extend(["--skip-build".into(), "--skip-install".into()]);
        } else {
            let cached = entry["cachedApp"]
                .as_str()
                .ok_or("registry missing cachedApp")?;
            fixtures::prepare_app(Path::new(cached))?;
        }
        if command == "run" {
            a.push("--launch-only".into());
        }
    }
    let result = device::execute(&a, action == "collect");
    registry["apps"][input]["latestOperationOutput"] = j!(out);
    if command == "debug" {
        registry["apps"][input]["latestOutput"] = j!(out);
    }
    save_registry(&registry)?;
    result?;
    if command == "debug" {
        let report = json(&out.join("device-compat-report.json"))?;
        verify_report_target(&report, input)?;
        verify_report_fault(&report)?;
    }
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
}
