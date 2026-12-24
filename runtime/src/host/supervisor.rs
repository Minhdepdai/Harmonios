//! Dual-mode execution coordinator for Harmonios desktop/multi-device hosts.
//!
//! Preserves [`ExecutionMode::SingleProcess`] as the default zero-overhead
//! path while adding [`ExecutionMode::MultiProcess`], which supervises isolated
//! guest OS worker processes (e.g. `launchd`, `backboardd`, `SpringBoard`) in
//! parallel with per-process fault isolation and aggregated trap telemetry.

use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExecutionMode {
    #[default]
    SingleProcess,
    MultiProcess,
}

impl ExecutionMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "single" | "single-process" | "single_process" => Some(Self::SingleProcess),
            "multi" | "multi-process" | "multi_process" => Some(Self::MultiProcess),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::SingleProcess => "single-process",
            Self::MultiProcess => "multi-process",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceSpec {
    pub name: String,
    pub host_binary: PathBuf,
    pub guest_exe_path: String,
    pub pid: u32,
    pub max_traps: u64,
    pub run_ms: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceReport {
    pub name: String,
    pub guest_exe_path: String,
    pub pid: u32,
    pub exit_code: Option<i32>,
    pub status: String,
    pub detail: String,
    pub traps: u64,
    pub tls_traps: u64,
    pub pac_stripped: u64,
    pub elapsed_ms: u64,
    pub console: String,
    pub stderr_tail: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SupervisorReport {
    pub schema_version: u32,
    pub mode: ExecutionMode,
    pub elapsed_ms: u64,
    pub total_traps: u64,
    pub total_tls_traps: u64,
    pub hub_processes: usize,
    pub hub_services: usize,
    pub hub_mach_msgs: u64,
    pub services: Vec<ServiceReport>,
}

#[derive(Clone, Debug)]
pub struct MultiProcessConfig {
    pub emulator_bin: PathBuf,
    pub cache: PathBuf,
    pub cache_info: PathBuf,
    pub rootfs: Vec<PathBuf>,
    pub ipc_dir: Option<PathBuf>,
    pub probe_4cc664: bool,
    pub timeout_ms: u64,
    pub services: Vec<ServiceSpec>,
}

/// Runs a set of guest services as isolated OS processes in parallel and
/// returns an aggregated [`SupervisorReport`].
pub fn run_multi_process(config: &MultiProcessConfig) -> Result<SupervisorReport, String> {
    if config.services.is_empty() {
        return Err("multi-process mode requires at least one service".into());
    }
    let hub_server = if let Some(dir) = &config.ipc_dir {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("create ipc dir {}: {e}", dir.display()))?;
        let sock = dir.join("hub.sock");
        Some(crate::host::hub_relay::HubRelayServer::start(&sock)?)
    } else {
        None
    };
    let started = Instant::now();
    let deadline = started + Duration::from_millis(config.timeout_ms.max(1000));

    let mut handles = Vec::with_capacity(config.services.len());
    let children: Arc<Mutex<Vec<Option<Child>>>> = Arc::new(Mutex::new(Vec::new()));

    for spec in &config.services {
        let mut cmd = Command::new(&config.emulator_bin);
        cmd.arg(&spec.host_binary)
            .arg("--mode")
            .arg("single")
            .arg("--cache")
            .arg(&config.cache)
            .arg("--cache-info")
            .arg(&config.cache_info)
            .arg("--exe-path")
            .arg(&spec.guest_exe_path)
            .arg("--max-traps")
            .arg(spec.max_traps.to_string())
            .arg("--run-ms")
            .arg(spec.run_ms.to_string())
            .arg("--json")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for overlay in &config.rootfs {
            cmd.arg("--rootfs").arg(overlay);
        }
        if config.probe_4cc664 {
            cmd.env("HM_PROBE_4CC664", "1");
        }
        if let Some(dir) = &config.ipc_dir {
            cmd.env("HM_IPC_DIR", dir);
        }
        if let Some(hub) = &hub_server {
            cmd.env("HM_HUB_SOCK", hub.socket_path());
        }
        cmd.env("HM_SERVICE_NAME", &spec.name);
        cmd.env("HM_GUEST_PID", spec.pid.to_string());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("spawn service {} ({}): {e}", spec.name, spec.host_binary.display()))?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let stdout_buf = Arc::new(Mutex::new(String::new()));
        let stderr_tail = Arc::new(Mutex::new(Vec::<String>::new()));

        let out_reader = stdout.map(|pipe| {
            let buf = stdout_buf.clone();
            thread::spawn(move || {
                let reader = BufReader::new(pipe);
                for line in reader.lines().map_while(Result::ok) {
                    if let Ok(mut guard) = buf.lock() {
                        if !guard.is_empty() {
                            guard.push('\n');
                        }
                        guard.push_str(&line);
                    }
                }
            })
        });
        let cache_ready = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cache_ready_reader = cache_ready.clone();
        let err_reader = stderr.map(|pipe| {
            let tail = stderr_tail.clone();
            thread::spawn(move || {
                let reader = BufReader::new(pipe);
                for line in reader.lines().map_while(Result::ok) {
                    if line.contains("cache mapped") {
                        cache_ready_reader.store(true, std::sync::atomic::Ordering::Release);
                    }
                    if let Ok(mut guard) = tail.lock() {
                        guard.push(line);
                        if guard.len() > 24 {
                            guard.remove(0);
                        }
                    }
                }
            })
        });

        let index = {
            let mut list = children.lock().map_err(|_| "children mutex poisoned")?;
            let idx = list.len();
            list.push(Some(child));
            idx
        };

        handles.push((
            spec.clone(),
            index,
            stdout_buf,
            stderr_tail,
            out_reader,
            err_reader,
        ));

        // Wait for this child to finish reading the 6 GB DMG-backed cache
        // before spawning the next one so the APFS page cache stays warm
        // instead of thrashing under parallel reads.
        let wait_start = Instant::now();
        while !cache_ready.load(std::sync::atomic::Ordering::Acquire)
            && wait_start.elapsed() < Duration::from_secs(75)
            && Instant::now() < deadline
        {
            let exited = children
                .lock()
                .ok()
                .and_then(|mut list| list.get_mut(index).and_then(Option::as_mut).and_then(|c| c.try_wait().ok().flatten()))
                .is_some();
            if exited {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    let mut reports = Vec::with_capacity(handles.len());
    for (spec, index, stdout_buf, stderr_tail, out_reader, err_reader) in handles {
        let exit_code = loop {
            let status = {
                let mut list = children.lock().map_err(|_| "children mutex poisoned")?;
                match list.get_mut(index).and_then(Option::as_mut) {
                    Some(child) => child
                        .try_wait()
                        .map_err(|e| format!("wait service {}: {e}", spec.name))?,
                    None => None,
                }
            };
            if let Some(exit) = status {
                break exit.code();
            }
            if Instant::now() >= deadline {
                if let Ok(mut list) = children.lock() {
                    if let Some(Some(child)) = list.get_mut(index) {
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                }
                break None;
            }
            thread::sleep(Duration::from_millis(50));
        };
        if let Some(t) = out_reader {
            let _ = t.join();
        }
        if let Some(t) = err_reader {
            let _ = t.join();
        }

        let stdout_text = stdout_buf
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let tail = stderr_tail
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();

        let report = parse_service_report(&spec, exit_code, &stdout_text, tail);
        reports.push(report);
    }

    let total_traps = reports.iter().map(|r| r.traps).sum();
    let total_tls_traps = reports.iter().map(|r| r.tls_traps).sum();
    let (hub_processes, hub_services, hub_mach_msgs) = hub_server
        .as_ref()
        .map(|h| (h.process_count(), h.service_count(), h.mach_msg_count()))
        .unwrap_or((0, 0, 0));
    Ok(SupervisorReport {
        schema_version: 1,
        mode: ExecutionMode::MultiProcess,
        elapsed_ms: started.elapsed().as_millis() as u64,
        total_traps,
        total_tls_traps,
        hub_processes,
        hub_services,
        hub_mach_msgs,
        services: reports,
    })
}

fn parse_service_report(
    spec: &ServiceSpec,
    exit_code: Option<i32>,
    stdout: &str,
    stderr_tail: Vec<String>,
) -> ServiceReport {
    let parsed = stdout
        .lines()
        .rev()
        .find_map(|line| serde_json::from_str::<serde_json::Value>(line).ok());
    if let Some(json) = parsed {
        return ServiceReport {
            name: spec.name.clone(),
            guest_exe_path: spec.guest_exe_path.clone(),
            pid: spec.pid,
            exit_code,
            status: json
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("stopped")
                .to_string(),
            detail: json
                .get("detail")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            traps: json.get("traps").and_then(|v| v.as_u64()).unwrap_or(0),
            tls_traps: json.get("tlsTraps").and_then(|v| v.as_u64()).unwrap_or(0),
            pac_stripped: json
                .get("pacStripped")
                .or_else(|| json.pointer("/image/pacStripped"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            elapsed_ms: json.get("elapsedMs").and_then(|v| v.as_u64()).unwrap_or(0),
            console: json
                .get("console")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            stderr_tail,
        };
    }
    ServiceReport {
        name: spec.name.clone(),
        guest_exe_path: spec.guest_exe_path.clone(),
        pid: spec.pid,
        exit_code,
        status: if exit_code.is_none() {
            "running-timeout".into()
        } else {
            "stopped".into()
        },
        detail: if exit_code.is_none() {
            "service stayed alive until supervisor timeout".into()
        } else {
            "no JSON report emitted".into()
        },
        traps: 0,
        tls_traps: 0,
        pac_stripped: 0,
        elapsed_ms: 0,
        console: String::new(),
        stderr_tail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_execution_modes() {
        assert_eq!(ExecutionMode::parse("single"), Some(ExecutionMode::SingleProcess));
        assert_eq!(ExecutionMode::parse("single-process"), Some(ExecutionMode::SingleProcess));
        assert_eq!(ExecutionMode::parse("multi"), Some(ExecutionMode::MultiProcess));
        assert_eq!(ExecutionMode::parse("multi-process"), Some(ExecutionMode::MultiProcess));
        assert_eq!(ExecutionMode::parse("invalid"), None);
    }

    #[test]
    fn parses_child_service_json_report() {
        let spec = ServiceSpec {
            name: "launchd".into(),
            host_binary: PathBuf::from("/sbin/launchd"),
            guest_exe_path: "/sbin/launchd".into(),
            pid: 1,
            max_traps: 10000,
            run_ms: 500,
        };
        let out = r#"{"status":"returned","traps":7373,"tlsTraps":6879,"pacStripped":50605641,"elapsedMs":1147,"detail":"dispatch_main"}"#;
        let report = parse_service_report(&spec, Some(0), out, vec![]);
        assert_eq!(report.status, "returned");
        assert_eq!(report.traps, 7373);
        assert_eq!(report.tls_traps, 6879);
        assert_eq!(report.pac_stripped, 50605641);
    }
}
