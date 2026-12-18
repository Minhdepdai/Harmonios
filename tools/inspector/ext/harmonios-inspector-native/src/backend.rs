use crate::parsers::{
    build_hiperf_profile, http_status_text, infer_mime_type, parse_async_present_ms,
    parse_async_readback_ms, parse_continuous_frame, parse_darwin_traps, parse_dns_event,
    parse_frame_timeline, parse_gpu_audit, parse_hidumper_mem, parse_hilog_raw, parse_jpeg_size,
    parse_m2v_counts, parse_net_summary, parse_net_trace_json, parse_paint_stages,
    parse_presented_gpu_frame, parse_proc_stat_line, parse_render_stages, parse_sim_fps_1s,
    parse_touch_to_present, parse_webkit_net_event, round1, round2, split_url_host_path, GpuAudit,
    LogEntry, MemSnapshot, NetEvent, NetworkRequest, PaintStages, ProfilerResult, RenderStages,
    VpmPerfSnapshot,
};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const BUNDLE_NAME: &str = "fun.oboard.harmonios";
const REMOTE_MIRROR_PATH: &str = "/data/local/tmp/hm_inspector_mirror.jpeg";
const REMOTE_PERF_PREFIX: &str = "/data/local/tmp/hm_inspector_perf_";

fn now_sec() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn find_hdc() -> String {
    if let Ok(sdk) = std::env::var("DEVECO_SDK_HOME") {
        let p = PathBuf::from(sdk).join("default/openharmony/toolchains/hdc");
        if p.exists() {
            return p.to_string_lossy().into_owned();
        }
    }
    let candidates = [
        "/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc",
        "/opt/homebrew/bin/hdc",
        "/usr/local/bin/hdc",
    ];
    for c in candidates {
        if Path::new(c).exists() {
            return c.to_string();
        }
    }
    "hdc".to_string()
}

fn find_repo_root() -> Option<PathBuf> {
    let mut cur = std::env::current_dir().ok()?;
    for _ in 0..8 {
        if cur.join("runtime/Cargo.toml").exists() && cur.join("hmruntime").exists() {
            return Some(cur);
        }
        if !cur.pop() {
            break;
        }
    }
    // Fallback to compile-time manifest dir (tools/inspector/ext/harmonios-inspector-native)
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.ancestors().nth(4).map(|p| p.to_path_buf());
    root.filter(|p| p.join("runtime/Cargo.toml").exists())
}

fn run_hdc(hdc: &str, target: Option<&str>, args: &[&str]) -> (bool, String, String) {
    let mut cmd = Command::new(hdc);
    if let Some(t) = target {
        if !t.is_empty() {
            cmd.arg("-t").arg(t);
        }
    }
    cmd.args(args);
    match cmd.output() {
        Ok(out) => (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        ),
        Err(e) => (false, String::new(), e.to_string()),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCandidate {
    pub target: String,
    pub model: String,
    pub host_pid: Option<u64>,
    pub online: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceListResponse {
    pub hdc_path: String,
    pub devices: Vec<DeviceCandidate>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricPoint {
    pub t: f64,
    pub pid: u64,
    pub fps: f64,
    pub proc_cpu: f64,
    pub sys_cpu: f64,
    pub threads: u64,
    pub total_pss_mb: f64,
    pub gl_mb: f64,
    pub graph_mb: f64,
    pub native_heap_mb: f64,
    pub gpu_used_mb: f64,
    pub vk_image_mb: f64,
    pub vk_buffer_mb: f64,
    pub vk_default_mb: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FramePoint {
    pub seq: u64,
    pub ts_ns: u64,
    pub dt_ms: f64,
    pub fps: f64,
    pub walk_ms: f64,
    pub flush_ms: f64,
    pub render_ms: f64,
    pub present_mode: String,
    pub wall: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadInfo {
    pub tid: u64,
    pub name: String,
    pub state: String,
    pub cpu: f64,
    pub total_ticks: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuestApp {
    pub module: String,
    pub ability: String,
    pub label: String,
    pub kind: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LatestCounters {
    pub guest: u64,
    pub paints: u64,
    pub tls: u64,
    pub signals: u64,
    pub timer_receives: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameStats {
    pub count: usize,
    pub avg_ms: f64,
    pub p95_ms: f64,
    pub jank_pct: f64,
    pub async_count: u64,
    pub sync_fallback_count: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorInfo {
    pub width: u32,
    pub height: u32,
    pub seq: u64,
    pub bytes: usize,
    pub capture_ms: u64,
    pub fps: f64,
    pub active: bool,
    pub error: String,
    pub base_url: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfilerStatusView {
    pub status: String,
    pub error: String,
    pub elapsed_sec: f64,
    pub duration: u32,
    pub has_result: bool,
    pub total_samples: u64,
    pub recorded_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectorState {
    pub connected: bool,
    pub target: String,
    pub devices: Vec<String>,
    pub bundle: String,
    pub host_pid: Option<u64>,
    pub nproc: u64,
    pub live_fps: f64,
    pub frame_stats: FrameStats,
    pub latest_paint: PaintStages,
    pub latest_render: RenderStages,
    pub latest_async_readback_ms: f64,
    pub latest_async_present_ms: f64,
    pub latest_gpu_audit: GpuAudit,
    pub latest_counters: LatestCounters,
    pub latest_mem: MemSnapshot,
    pub threads: Vec<ThreadInfo>,
    pub metrics_history: Vec<MetricPoint>,
    pub frame_history: Vec<FramePoint>,
    pub mirror: MirrorInfo,
    pub profiler: ProfilerStatusView,
    pub apps: Vec<GuestApp>,
    pub flags: BTreeMap<String, String>,
    pub vpm_perf: VpmPerfSnapshot,
}

struct MirrorCache {
    bytes: Vec<u8>,
    width: u32,
    height: u32,
    seq: u64,
    capture_ms: u64,
    fps: f64,
    last_ts: f64,
    error: String,
}

struct InnerState {
    hdc: String,
    repo_root: Option<PathBuf>,
    target: Option<String>,
    connected: bool,
    host_pid: Option<u64>,
    nproc: u64,
    apps: Vec<GuestApp>,
    flags: BTreeMap<String, String>,

    metrics_history: VecDeque<MetricPoint>,
    frame_history: VecDeque<FramePoint>,
    logs: VecDeque<LogEntry>,
    network_requests: VecDeque<NetworkRequest>,
    network_seq: u64,
    network_recording: bool,
    seen_frame_seqs: HashSet<u64>,
    last_frame_ts_ns: Option<u64>,
    last_frame_seq: u64,

    latest_paint: PaintStages,
    latest_render: RenderStages,
    latest_async_readback_ms: f64,
    latest_async_present_ms: f64,
    latest_gpu_audit: GpuAudit,
    latest_counters: LatestCounters,
    latest_mem: MemSnapshot,
    latest_threads: Vec<ThreadInfo>,
    sync_fallback_count: u64,
    async_present_count: u64,

    prev_sys_total: Option<u64>,
    prev_sys_idle: Option<u64>,
    prev_proc_ticks: Option<u64>,
    prev_thread_ticks: HashMap<u64, u64>,
    prev_sample_ts: f64,
    last_proc_cpu: f64,
    last_sys_cpu: f64,
    last_thread_count: u64,

    profiler_status: String,
    profiler_error: String,
    profiler_started_at: f64,
    profiler_duration: u32,
    profiler_result: Option<ProfilerResult>,

    vpm_perf: VpmPerfSnapshot,
    vpm_frame_seq: u64,
    last_sim_fps_ts: String,

    mirror_base_url: String,
}

impl InnerState {
    fn new() -> Self {
        Self {
            hdc: find_hdc(),
            repo_root: find_repo_root(),
            target: None,
            connected: false,
            host_pid: None,
            nproc: 8,
            apps: Vec::new(),
            flags: BTreeMap::new(),
            metrics_history: VecDeque::with_capacity(185),
            frame_history: VecDeque::with_capacity(145),
            logs: VecDeque::with_capacity(610),
            network_requests: VecDeque::with_capacity(512),
            network_seq: 0,
            network_recording: true,
            seen_frame_seqs: HashSet::new(),
            last_frame_ts_ns: None,
            last_frame_seq: 0,
            latest_paint: PaintStages::default(),
            latest_render: RenderStages::default(),
            latest_async_readback_ms: 0.0,
            latest_async_present_ms: 0.0,
            latest_gpu_audit: GpuAudit::default(),
            latest_counters: LatestCounters::default(),
            latest_mem: MemSnapshot::default(),
            latest_threads: Vec::new(),
            sync_fallback_count: 0,
            async_present_count: 0,
            prev_sys_total: None,
            prev_sys_idle: None,
            prev_proc_ticks: None,
            prev_thread_ticks: HashMap::new(),
            prev_sample_ts: 0.0,
            last_proc_cpu: 0.0,
            last_sys_cpu: 0.0,
            last_thread_count: 0,
            profiler_status: "idle".into(),
            profiler_error: String::new(),
            profiler_started_at: 0.0,
            profiler_duration: 5,
            profiler_result: None,
            vpm_perf: VpmPerfSnapshot::default(),
            vpm_frame_seq: 0,
            last_sim_fps_ts: String::new(),
            mirror_base_url: String::new(),
        }
    }

    fn reset_telemetry(&mut self) {
        self.host_pid = None;
        self.apps.clear();
        self.flags.clear();
        self.metrics_history.clear();
        self.frame_history.clear();
        self.logs.clear();
        self.network_requests.clear();
        self.network_seq = 0;
        self.network_recording = true;
        self.seen_frame_seqs.clear();
        self.last_frame_ts_ns = None;
        self.last_frame_seq = 0;
        self.latest_paint = PaintStages::default();
        self.latest_render = RenderStages::default();
        self.latest_async_readback_ms = 0.0;
        self.latest_async_present_ms = 0.0;
        self.latest_gpu_audit = GpuAudit::default();
        self.latest_counters = LatestCounters::default();
        self.latest_mem = MemSnapshot::default();
        self.latest_threads.clear();
        self.sync_fallback_count = 0;
        self.async_present_count = 0;
        self.prev_sys_total = None;
        self.prev_sys_idle = None;
        self.prev_proc_ticks = None;
        self.prev_thread_ticks.clear();
        self.prev_sample_ts = 0.0;
        self.last_proc_cpu = 0.0;
        self.last_sys_cpu = 0.0;
        self.last_thread_count = 0;
        self.profiler_status = "idle".into();
        self.profiler_error.clear();
        self.profiler_result = None;
        self.vpm_perf = VpmPerfSnapshot::default();
        self.vpm_frame_seq = 0;
        self.last_sim_fps_ts.clear();
    }

    fn compute_live_fps(&self) -> f64 {
        let now = now_sec();
        if self.vpm_perf.active && now - self.vpm_perf.updated_at <= 3.5 && self.vpm_perf.fps > 0.0 {
            return self.vpm_perf.fps;
        }
        let recent: Vec<&FramePoint> = self
            .frame_history
            .iter()
            .filter(|f| now - f.wall <= 2.0)
            .collect();
        if recent.len() >= 2 {
            let span = recent.last().unwrap().ts_ns.saturating_sub(recent[0].ts_ns);
            if span > 0 {
                return round1((recent.len() - 1) as f64 * 1_000_000_000.0 / span as f64);
            }
        }
        if let Some(last) = self.frame_history.back() {
            if now - last.wall <= 2.5 {
                return last.fps;
            }
        }
        0.0
    }
}

pub struct Backend {
    state: Mutex<InnerState>,
    mirror: Mutex<MirrorCache>,
    generation: AtomicU64,
    mem_sampling: AtomicBool,
    hilog_child: Mutex<Option<Child>>,
    last_hilog_rx_ms: AtomicU64,
    mirror_server_started: AtomicBool,
    mirror_active: AtomicBool,
    mirror_interval_ms: AtomicU64,
    mirror_wake: (Mutex<u64>, Condvar),
}

impl Backend {
    pub fn global() -> &'static Arc<Backend> {
        static INSTANCE: OnceLock<Arc<Backend>> = OnceLock::new();
        INSTANCE.get_or_init(|| {
            Arc::new(Backend {
                state: Mutex::new(InnerState::new()),
                mirror: Mutex::new(MirrorCache {
                    bytes: Vec::new(),
                    width: 1272,
                    height: 2860,
                    seq: 0,
                    capture_ms: 0,
                    fps: 0.0,
                    last_ts: 0.0,
                    error: String::new(),
                }),
                generation: AtomicU64::new(0),
                mem_sampling: AtomicBool::new(false),
                hilog_child: Mutex::new(None),
                last_hilog_rx_ms: AtomicU64::new(0),
                mirror_server_started: AtomicBool::new(false),
                mirror_active: AtomicBool::new(true),
                mirror_interval_ms: AtomicU64::new(150),
                mirror_wake: (Mutex::new(0), Condvar::new()),
            })
        })
    }

    pub fn wake_mirror(&self) {
        let (lock, cvar) = &self.mirror_wake;
        if let Ok(mut seq) = lock.lock() {
            *seq = seq.wrapping_add(1);
            cvar.notify_all();
        }
    }

    pub fn set_mirror_config(&self, active: bool, interval_ms: u32) {
        self.mirror_active.store(active, Ordering::Release);
        self.mirror_interval_ms
            .store((interval_ms as u64).clamp(80, 3000), Ordering::Release);
        self.wake_mirror();
    }

    pub fn get_mirror_meta_json(&self) -> String {
        let base_url = self.state.lock().unwrap().mirror_base_url.clone();
        let m = self.mirror.lock().unwrap();
        let info = MirrorInfo {
            width: m.width,
            height: m.height,
            seq: m.seq,
            bytes: m.bytes.len(),
            capture_ms: m.capture_ms,
            fps: m.fps,
            active: self.mirror_active.load(Ordering::Acquire),
            error: m.error.clone(),
            base_url,
        };
        serde_json::to_string(&info).unwrap_or_else(|_| "{}".into())
    }

    pub fn save_screenshot(&self) -> (bool, String, usize) {
        let (target, bytes) = {
            let st = self.state.lock().unwrap();
            let t = st.target.clone().unwrap_or_else(|| "device".into());
            let m = self.mirror.lock().unwrap();
            (t, m.bytes.clone())
        };
        if bytes.is_empty() {
            return (false, "no frame captured yet".into(), 0);
        }
        let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
        let downloads = PathBuf::from(&home).join("Downloads");
        let dir = if downloads.exists() {
            downloads
        } else {
            std::env::temp_dir()
        };
        let safe_target: String = target
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' })
            .collect();
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let out_path = dir.join(format!("harmony-{safe_target}-{ts}.jpeg"));
        match std::fs::write(&out_path, &bytes) {
            Ok(_) => (true, out_path.to_string_lossy().into_owned(), bytes.len()),
            Err(e) => (false, format!("write failed: {e}"), 0),
        }
    }

    fn ensure_mirror_server(self: &Arc<Self>) -> String {
        if !self.mirror_server_started.swap(true, Ordering::AcqRel) {
            if let Ok(listener) = TcpListener::bind("127.0.0.1:0") {
                if let Ok(addr) = listener.local_addr() {
                    let url = format!("http://127.0.0.1:{}", addr.port());
                    {
                        let mut st = self.state.lock().unwrap();
                        st.mirror_base_url = url.clone();
                    }
                    let backend = Arc::clone(self);
                    thread::Builder::new()
                        .name("hm-mirror-http".into())
                        .spawn(move || {
                            for stream in listener.incoming().flatten() {
                                let b = Arc::clone(&backend);
                                thread::spawn(move || {
                                    b.handle_mirror_http(stream);
                                });
                            }
                        })
                        .ok();
                    return url;
                }
            }
            self.mirror_server_started.store(false, Ordering::Release);
        }
        self.state.lock().unwrap().mirror_base_url.clone()
    }

    /// Serve the latest in-memory JPEG frame instantaneously (<1ms, never blocks on hdc).
    fn handle_mirror_http(&self, mut stream: std::net::TcpStream) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let mut req_buf = [0u8; 1024];
        let _ = stream.read(&mut req_buf);
        let (bytes, w, h, seq, err) = {
            let m = self.mirror.lock().unwrap();
            (m.bytes.clone(), m.width, m.height, m.seq, m.error.clone())
        };
        if bytes.is_empty() {
            let msg = if err.is_empty() { "waiting for first frame".into() } else { err };
            let body = format!("{{\"ok\":false,\"error\":\"{}\"}}", msg.replace('"', "'"));
            let resp = format!(
                "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
            return;
        }
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nCache-Control: no-store, no-cache\r\nAccess-Control-Allow-Origin: *\r\nX-Frame-Width: {}\r\nX-Frame-Height: {}\r\nX-Frame-Seq: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            w,
            h,
            seq,
            bytes.len()
        );
        let _ = stream.write_all(header.as_bytes());
        let _ = stream.write_all(&bytes);
    }

    /// Capture one JPEG frame via `snapshot_display -f ... -t jpeg` + `hdc file recv`
    /// without holding `self.mirror` mutex during I/O.
    fn capture_once(&self, hdc: &str, target: &str) {
        let started = Instant::now();
        // Match harmony-workbench-dsh: pass `-t jpeg` explicitly and never pass `-w`.
        let snap_cmd = format!("snapshot_display -f {REMOTE_MIRROR_PATH} -t jpeg");
        let (ok1, out1, err1) = run_hdc(hdc, Some(target), &["shell", &snap_cmd]);
        if !ok1 {
            let detail = if !err1.trim().is_empty() { err1.trim() } else { out1.trim() };
            let mut cache = self.mirror.lock().unwrap();
            cache.error = format!("snapshot_display failed: {detail}");
            return;
        }
        let tmp_path = std::env::temp_dir()
            .join(format!("hm_inspector_mirror_{}.jpeg", std::process::id()));
        let tmp_str = tmp_path.to_string_lossy().into_owned();
        let (ok2, out2, err2) = run_hdc(hdc, Some(target), &["file", "recv", REMOTE_MIRROR_PATH, &tmp_str]);
        if !ok2 || !tmp_path.exists() {
            let detail = if !err2.trim().is_empty() { err2.trim() } else { out2.trim() };
            let mut cache = self.mirror.lock().unwrap();
            cache.error = format!("file recv failed: {detail}");
            return;
        }
        match std::fs::read(&tmp_path) {
            Ok(data) if data.len() > 16 && data[0] == 0xff && data[1] == 0xd8 => {
                let (w, h) = parse_jpeg_size(&data);
                let elapsed_ms = started.elapsed().as_millis() as u64;
                let now = now_sec();
                let mut cache = self.mirror.lock().unwrap();
                if w > 0 && h > 0 {
                    cache.width = w;
                    cache.height = h;
                }
                let dt = now - cache.last_ts;
                if cache.last_ts > 0.0 && dt > 0.02 && dt < 10.0 {
                    let inst = 1.0 / dt;
                    cache.fps = if cache.fps <= 0.0 {
                        round1(inst)
                    } else {
                        round1(cache.fps * 0.65 + inst * 0.35)
                    };
                }
                cache.bytes = data;
                cache.seq += 1;
                cache.capture_ms = elapsed_ms;
                cache.last_ts = now;
                cache.error.clear();
            }
            Ok(_) => {
                let mut cache = self.mirror.lock().unwrap();
                cache.error = "captured frame is not a valid JPEG".into();
            }
            Err(e) => {
                let mut cache = self.mirror.lock().unwrap();
                cache.error = format!("read frame failed: {e}");
            }
        }
    }

    /// Dedicated background mirror capture loop (decoupled from HTTP serving).
    fn mirror_loop(self: &Arc<Self>, my_gen: u64, target: String) {
        let hdc = self.state.lock().unwrap().hdc.clone();
        let mut last_wake = {
            let (lock, _) = &self.mirror_wake;
            *lock.lock().unwrap()
        };
        while self.generation.load(Ordering::Acquire) == my_gen {
            let active = self.mirror_active.load(Ordering::Acquire);
            let current_wake = {
                let (lock, _) = &self.mirror_wake;
                *lock.lock().unwrap()
            };
            let triggered = current_wake != last_wake;
            if triggered {
                last_wake = current_wake;
            }
            if active || triggered {
                self.capture_once(&hdc, &target);
            }
            if self.generation.load(Ordering::Acquire) != my_gen {
                break;
            }
            let wait_ms = if self.mirror_active.load(Ordering::Acquire) {
                self.mirror_interval_ms.load(Ordering::Acquire).clamp(80, 3000)
            } else {
                450
            };
            let (lock, cvar) = &self.mirror_wake;
            let guard = lock.lock().unwrap();
            if *guard == last_wake {
                let _ = cvar.wait_timeout(guard, Duration::from_millis(wait_ms));
            }
        }
    }

    pub fn list_devices(&self) -> DeviceListResponse {
        let hdc = self.state.lock().unwrap().hdc.clone();
        let (ok, out, _) = run_hdc(&hdc, None, &["list", "targets"]);
        let mut devices = Vec::new();
        if ok {
            for raw in out.lines() {
                let target = raw.trim();
                if target.is_empty() || target.contains("[Empty]") || target == "Empty" {
                    continue;
                }
                // Query device model + active Harmonios PID in one fast shell command
                let probe = format!(
                    "echo MODEL=$(param get const.product.model 2>/dev/null); \
                     RAW=$(pidof {BUNDLE_NAME} 2>/dev/null); \
                     if [ -z \"$RAW\" ]; then RAW=$(ps -ef 2>/dev/null | grep -E '[f]un\\.oboard\\.harmonios($|[[:space:]])' | awk '{{print $2}}'); fi; \
                     set -- $RAW; echo PID=$1"
                );
                let (ok_p, out_p, _) = run_hdc(&hdc, Some(target), &["shell", &probe]);
                let mut model = String::new();
                let mut host_pid = None;
                if ok_p {
                    for line in out_p.lines() {
                        if let Some(m) = line.strip_prefix("MODEL=") {
                            model = m.trim().to_string();
                        } else if let Some(p) = line.strip_prefix("PID=") {
                            host_pid = p.trim().parse::<u64>().ok();
                        }
                    }
                }
                devices.push(DeviceCandidate {
                    target: target.to_string(),
                    model: if model.is_empty() {
                        "HarmonyOS Device".into()
                    } else {
                        model
                    },
                    host_pid,
                    online: ok_p,
                });
            }
        }
        DeviceListResponse {
            hdc_path: hdc,
            devices,
        }
    }

    pub fn connect_address(&self, addr: &str) -> (bool, String) {
        let hdc = self.state.lock().unwrap().hdc.clone();
        let (ok, out, err) = run_hdc(&hdc, None, &["tconn", addr.trim()]);
        let msg = format!("{out} {err}").trim().to_string();
        (ok && !msg.to_ascii_lowercase().contains("fail"), msg)
    }

    fn kill_hilog_child(&self) {
        if let Some(mut child) = self.hilog_child.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    pub fn disconnect_device(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.wake_mirror();
        self.kill_hilog_child();
        let (hdc, target) = {
            let mut st = self.state.lock().unwrap();
            let old = st.target.take();
            st.connected = false;
            st.reset_telemetry();
            (st.hdc.clone(), old)
        };
        if let Some(t) = target {
            thread::spawn(move || {
                let rm = format!("rm -f {REMOTE_MIRROR_PATH} {REMOTE_PERF_PREFIX}*");
                let _ = run_hdc(&hdc, Some(&t), &["shell", &rm]);
            });
        }
    }

    pub fn select_device(self: &Arc<Self>, target: String) -> (bool, String, String) {
        let mirror_url = self.ensure_mirror_server();
        let my_gen = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.kill_hilog_child();

        {
            let mut st = self.state.lock().unwrap();
            st.reset_telemetry();
            st.target = Some(target.clone());
            st.connected = true;
            st.mirror_base_url = mirror_url.clone();
        }
        {
            let mut m = self.mirror.lock().unwrap();
            m.bytes.clear();
            m.seq = 0;
            m.capture_ms = 0;
            m.fps = 0.0;
            m.last_ts = 0.0;
            m.error.clear();
        }
        self.wake_mirror();

        // Spawn dedicated non-blocking mirror capture thread
        let b_mirror = Arc::clone(self);
        let t_mirror = target.clone();
        thread::Builder::new()
            .name("hm-mirror-capture".into())
            .spawn(move || {
                b_mirror.mirror_loop(my_gen, t_mirror);
            })
            .ok();

        // Initial apps & flags load in background so select_device returns instantly
        let b_init = Arc::clone(self);
        thread::Builder::new()
            .name("hm-init".into())
            .spawn(move || {
                b_init.refresh_apps();
                b_init.refresh_flags();
            })
            .ok();

        // Spawn 1 Hz CPU / threads / hidumper sampler
        let b_samp = Arc::clone(self);
        let t_samp = target.clone();
        thread::Builder::new()
            .name("hm-sampler".into())
            .spawn(move || {
                b_samp.sampler_loop(my_gen, t_samp);
            })
            .ok();

        // Spawn live hilog streamer
        let b_log = Arc::clone(self);
        let t_log = target.clone();
        thread::Builder::new()
            .name("hm-hilog".into())
            .spawn(move || {
                b_log.hilog_loop(my_gen, t_log);
            })
            .ok();

        (true, target, mirror_url)
    }

    fn sampler_loop(self: &Arc<Self>, my_gen: u64, target: String) {
        let mut tick: u64 = 0;
        let hdc = self.state.lock().unwrap().hdc.clone();
        while self.generation.load(Ordering::Acquire) == my_gen {
            tick += 1;
            let cmd = format!(
                "RAW_PID=$(pidof {BUNDLE_NAME} 2>/dev/null); \
                 if [ -z \"$RAW_PID\" ]; then RAW_PID=$(ps -ef 2>/dev/null | grep -E '[f]un\\.oboard\\.harmonios($|[[:space:]])' | awk '{{print $2}}'); fi; \
                 set -- $RAW_PID; PID=$1; \
                 echo \"PID=$PID\"; \
                 echo \"NPROC=$(nproc 2>/dev/null || echo 8)\"; \
                 head -n 1 /proc/stat 2>/dev/null; \
                 if [ -n \"$PID\" ]; then \
                   echo \"PROC=$(cat /proc/$PID/stat 2>/dev/null)\"; \
                   for t in $(ls /proc/$PID/task 2>/dev/null); do echo \"TASK=$(cat /proc/$PID/task/$t/stat 2>/dev/null)\"; done; \
                 fi"
            );
            let (ok, out, _) = run_hdc(&hdc, Some(&target), &["shell", &cmd]);
            let now = now_sec();
            if ok && !out.is_empty() {
                self.ingest_cpu_sample(&out, now);
            }

            let pid = self.state.lock().unwrap().host_pid;
            if let Some(p) = pid {
                // Watchdog: wireless `hdc shell hilog` streams can stall silently without EOF.
                // If no hilog line arrived for >4s while host is alive, restart the stream and
                // pull a snapshot tail so telemetry keeps flowing without gaps.
                let last_rx = self.last_hilog_rx_ms.load(Ordering::Acquire);
                let cur_ms = now_ms();
                if last_rx > 0 && cur_ms.saturating_sub(last_rx) > 4000 {
                    self.last_hilog_rx_ms.store(cur_ms, Ordering::Release);
                    self.kill_hilog_child();
                    let (ok_h, out_h, _) =
                        run_hdc(&hdc, Some(&target), &["shell", "hilog -x -D 0x484d 2>&1 | tail -n 30"]);
                    if ok_h && !out_h.is_empty() && self.generation.load(Ordering::Acquire) == my_gen {
                        for line in out_h.lines() {
                            let trimmed = line.trim();
                            if !trimmed.is_empty() {
                                self.ingest_hilog_line(trimmed);
                            }
                        }
                    }
                }
                if tick % 2 == 1 && !self.mem_sampling.swap(true, Ordering::AcqRel) {
                    let b = Arc::clone(self);
                    let h = hdc.clone();
                    let tg = target.clone();
                    thread::spawn(move || {
                        let mem_cmd = format!("hidumper --mem {p} --show-gpumem");
                        let (ok_m, out_m, _) = run_hdc(&h, Some(&tg), &["shell", &mem_cmd]);
                        if ok_m && out_m.contains("Total") && b.generation.load(Ordering::Acquire) == my_gen {
                            let parsed = parse_hidumper_mem(&out_m);
                            let mut st = b.state.lock().unwrap();
                            st.latest_mem = parsed;
                        }
                        b.mem_sampling.store(false, Ordering::Release);
                    });
                }
            }

            {
                let mut st = self.state.lock().unwrap();
                if self.generation.load(Ordering::Acquire) != my_gen {
                    break;
                }
                let fps = st.compute_live_fps();
                let pt = MetricPoint {
                    t: round2(now),
                    pid: st.host_pid.unwrap_or(0),
                    fps,
                    proc_cpu: st.last_proc_cpu,
                    sys_cpu: st.last_sys_cpu,
                    threads: st.last_thread_count,
                    total_pss_mb: st.latest_mem.total_pss_mb,
                    gl_mb: st.latest_mem.gl_mb,
                    graph_mb: st.latest_mem.graph_mb,
                    native_heap_mb: st.latest_mem.native_heap_mb,
                    gpu_used_mb: st.latest_mem.gpu_used_mb,
                    vk_image_mb: st.latest_mem.vk_image_mb,
                    vk_buffer_mb: st.latest_mem.vk_buffer_mb,
                    vk_default_mb: st.latest_mem.vk_default_mb,
                };
                if st.metrics_history.len() >= 180 {
                    st.metrics_history.pop_front();
                }
                st.metrics_history.push_back(pt);
            }

            for _ in 0..10 {
                if self.generation.load(Ordering::Acquire) != my_gen {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    }

    fn ingest_cpu_sample(&self, output: &str, now: f64) {
        let mut pid: Option<u64> = None;
        let mut nproc: u64 = 8;
        let mut sys_total: Option<u64> = None;
        let mut sys_idle: Option<u64> = None;
        let mut proc_info = None;
        let mut tasks = Vec::new();

        for line in output.lines() {
            if let Some(rest) = line.strip_prefix("PID=") {
                pid = rest.split_whitespace().next().and_then(|s| s.parse().ok());
            } else if let Some(rest) = line.strip_prefix("NPROC=") {
                if let Ok(n) = rest.trim().parse::<u64>() {
                    if n > 0 {
                        nproc = n;
                    }
                }
            } else if line.starts_with("cpu ") {
                let nums: Vec<u64> = line
                    .split_whitespace()
                    .skip(1)
                    .filter_map(|s| s.parse::<u64>().ok())
                    .collect();
                if nums.len() >= 4 {
                    sys_total = Some(nums.iter().sum());
                    sys_idle = Some(nums[3] + nums.get(4).copied().unwrap_or(0));
                }
            } else if let Some(rest) = line.strip_prefix("PROC=") {
                proc_info = parse_proc_stat_line(rest);
            } else if let Some(rest) = line.strip_prefix("TASK=") {
                if let Some(ps) = parse_proc_stat_line(rest) {
                    tasks.push(ps);
                }
            }
        }

        let mut st = self.state.lock().unwrap();
        if pid != st.host_pid {
            st.host_pid = pid;
            st.prev_proc_ticks = None;
            st.prev_thread_ticks.clear();
        }
        st.nproc = nproc;

        let mut sys_cpu = 0.0;
        if let (Some(tot), Some(idle), Some(ptot), Some(pidle)) =
            (sys_total, sys_idle, st.prev_sys_total, st.prev_sys_idle)
        {
            let dt = tot.saturating_sub(ptot).max(1);
            let di = idle.saturating_sub(pidle);
            sys_cpu = round1(100.0 * dt.saturating_sub(di) as f64 / dt as f64);
        }
        st.prev_sys_total = sys_total;
        st.prev_sys_idle = sys_idle;

        let dt_wall = if st.prev_sample_ts > 0.0 {
            (now - st.prev_sample_ts).max(0.2)
        } else {
            1.0
        };
        st.prev_sample_ts = now;

        let mut proc_cpu = 0.0;
        if let Some(ref pi) = proc_info {
            let ticks = pi.utime + pi.stime;
            if let Some(prev) = st.prev_proc_ticks {
                if ticks >= prev {
                    let delta = ticks - prev;
                    proc_cpu = round1(((delta as f64 / (100.0 * dt_wall)) * 100.0).min(100.0 * nproc as f64));
                }
            }
            st.prev_proc_ticks = Some(ticks);
            st.last_thread_count = pi.threads;
        } else {
            st.last_thread_count = 0;
        }

        let mut new_ticks = HashMap::new();
        let mut thread_rows = Vec::new();
        for t in tasks {
            let ticks = t.utime + t.stime;
            new_ticks.insert(t.tid, ticks);
            let t_cpu = st
                .prev_thread_ticks
                .get(&t.tid)
                .filter(|&&prev| ticks >= prev)
                .map(|&prev| round1((((ticks - prev) as f64 / (100.0 * dt_wall)) * 100.0).min(100.0)))
                .unwrap_or(0.0);
            thread_rows.push(ThreadInfo {
                tid: t.tid,
                name: t.name,
                state: t.state,
                cpu: t_cpu,
                total_ticks: ticks,
            });
        }
        st.prev_thread_ticks = new_ticks;
        thread_rows.sort_by(|a, b| {
            b.cpu
                .partial_cmp(&a.cpu)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.total_ticks.cmp(&a.total_ticks))
        });
        thread_rows.truncate(18);
        st.latest_threads = thread_rows;
        st.last_proc_cpu = proc_cpu;
        st.last_sys_cpu = sys_cpu;
    }

    fn hilog_loop(self: &Arc<Self>, my_gen: u64, target: String) {
        let hdc = self.state.lock().unwrap().hdc.clone();
        while self.generation.load(Ordering::Acquire) == my_gen {
            let child = Command::new(&hdc)
                .arg("-t")
                .arg(&target)
                .arg("shell")
                .arg("hilog -D 0x484d")
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn();

            let Ok(mut child) = child else {
                thread::sleep(Duration::from_secs(1));
                continue;
            };
            let Some(stdout) = child.stdout.take() else {
                let _ = child.kill();
                thread::sleep(Duration::from_secs(1));
                continue;
            };
            *self.hilog_child.lock().unwrap() = Some(child);
            self.last_hilog_rx_ms.store(now_ms(), Ordering::Release);

            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                if self.generation.load(Ordering::Acquire) != my_gen {
                    break;
                }
                let Ok(raw) = line else { break };
                self.last_hilog_rx_ms.store(now_ms(), Ordering::Release);
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    self.ingest_hilog_line(trimmed);
                }
            }
            self.kill_hilog_child();
            if self.generation.load(Ordering::Acquire) != my_gen {
                break;
            }
            thread::sleep(Duration::from_millis(300));
        }
    }

    fn ingest_hilog_line(&self, line: &str) {
        let Some((entry, raw_msg)) = parse_hilog_raw(line) else {
            return;
        };
        let now = now_sec();
        let mut st = self.state.lock().unwrap();

        if entry.tag != "HarmoniosNetTrace"
            && !(entry.tag == "HarmoniosRender" && entry.msg.starts_with("PresentInternal: frame presented"))
        {
            if st.logs.len() >= 600 {
                st.logs.pop_front();
            }
            st.logs.push_back(entry.clone());
        }

        match entry.tag.as_str() {
            "HarmoniosNetTrace" => {
                if st.network_recording {
                    if let Some(ev) = parse_net_trace_json(&raw_msg) {
                        Self::apply_net_event(&mut st, ev, &entry.ts, now);
                    }
                }
            }
            "HarmoniosNet" => {
                if st.network_recording {
                    if let Some(ev) = parse_net_summary(&raw_msg) {
                        Self::apply_net_event(&mut st, ev, &entry.ts, now);
                    }
                }
            }
            "HarmoniosWebKit" => {
                if st.network_recording {
                    if let Some(ev) = parse_webkit_net_event(&raw_msg) {
                        Self::apply_net_event(&mut st, ev, &entry.ts, now);
                    }
                }
            }
            "HarmoniosDNS" => {
                if st.network_recording {
                    if let Some(ev) = parse_dns_event(&raw_msg) {
                        Self::apply_net_event(&mut st, ev, &entry.ts, now);
                    }
                }
            }
            "HarmoniosSim" => {
                if entry.msg.contains("SimFps1s ") {
                    // Deduplicate replayed ring-buffer lines when hilog stream reconnects
                    if !entry.ts.is_empty() && entry.ts <= st.last_sim_fps_ts {
                        return;
                    }
                    if parse_sim_fps_1s(&entry.msg, now, &mut st.vpm_perf) {
                        st.last_sim_fps_ts = entry.ts.clone();
                        st.vpm_frame_seq += 1;
                        let dt_ms = if st.vpm_perf.dt_p50_ms > 0.0 {
                            st.vpm_perf.dt_p50_ms
                        } else if st.vpm_perf.fps > 0.0 {
                            round2(1000.0 / st.vpm_perf.fps)
                        } else {
                            16.7
                        };
                        let mode = if st.vpm_perf.direct_scanout {
                            "DirectScanout".to_string()
                        } else {
                            "GpuComposite".to_string()
                        };
                        let fp = FramePoint {
                            seq: st.vpm_frame_seq,
                            ts_ns: (now * 1_000_000_000.0) as u64,
                            dt_ms,
                            fps: st.vpm_perf.fps,
                            walk_ms: st.vpm_perf.bb_enc_ms as f64,
                            flush_ms: st.vpm_perf.bb_draw_ms as f64,
                            render_ms: st.vpm_perf.bb_commit_ms as f64,
                            present_mode: mode.clone(),
                            wall: round2(now),
                        };
                        if st.frame_history.len() >= 140 {
                            st.frame_history.pop_front();
                        }
                        st.frame_history.push_back(fp);
                        st.async_present_count += st.vpm_perf.frames_1s as u64;
                        st.latest_paint.present_mode = mode;
                        st.latest_paint.present_ms = st.vpm_perf.present_p50_ms;
                        st.latest_render.draw_count = st.vpm_perf.draws_per_sec;
                        st.latest_render.pipeline_count = st.vpm_perf.passes_per_sec;
                        st.latest_counters.paints += st.vpm_perf.frames_1s as u64;
                    }
                } else if parse_touch_to_present(&entry.msg, &mut st.vpm_perf) {
                    // Updated touch_to_present_ms in vpm_perf
                } else if parse_presented_gpu_frame(&entry.msg, &mut st.vpm_perf) {
                    st.latest_paint.present_mode = if st.vpm_perf.direct_scanout {
                        "DirectScanout".into()
                    } else {
                        "GpuComposite".into()
                    };
                }
            }
            "HarmoniosM2vPerf" => {
                parse_m2v_counts(&entry.msg, &mut st.vpm_perf);
            }
            "HarmoniosClock" => {
                if let Some(paint) = parse_paint_stages(&entry.msg, now) {
                    if paint.present_mode == "async" {
                        st.async_present_count += 1;
                    } else {
                        st.sync_fallback_count += 1;
                    }
                    st.latest_paint = paint;
                } else if let Some(render) = parse_render_stages(&entry.msg, now) {
                    st.latest_render = render;
                } else if let Some(ms) = parse_async_readback_ms(&entry.msg) {
                    st.latest_async_readback_ms = ms;
                } else if let Some(ms) = parse_async_present_ms(&entry.msg) {
                    st.latest_async_present_ms = ms;
                }
            }
            "HarmoniosGpuAudit" => {
                if let Some(audit) = parse_gpu_audit(&entry.msg, now) {
                    st.latest_gpu_audit = audit;
                }
            }
            "HarmoniosScene" => {
                if let Some(pairs) = parse_frame_timeline(&entry.msg) {
                    for (seq, ts_ns) in pairs {
                        if st.seen_frame_seqs.contains(&seq) {
                            continue;
                        }
                        if seq < st.last_frame_seq {
                            st.seen_frame_seqs.clear();
                            st.last_frame_ts_ns = None;
                        }
                        st.seen_frame_seqs.insert(seq);
                        if st.seen_frame_seqs.len() > 1000 {
                            let mut sorted: Vec<u64> = st.seen_frame_seqs.iter().copied().collect();
                            sorted.sort_unstable();
                            let keep_from = sorted.len().saturating_sub(300);
                            st.seen_frame_seqs = sorted[keep_from..].iter().copied().collect();
                        }
                        let dt_ms = st
                            .last_frame_ts_ns
                            .filter(|&prev| ts_ns > prev)
                            .map(|prev| round2((ts_ns - prev) as f64 / 1_000_000.0))
                            .unwrap_or(0.0);
                        st.last_frame_ts_ns = Some(ts_ns);
                        st.last_frame_seq = seq;
                        if dt_ms > 0.0 && dt_ms < 2000.0 {
                            let fp = FramePoint {
                                seq,
                                ts_ns,
                                dt_ms,
                                fps: round1(1000.0 / dt_ms.max(1.0)),
                                walk_ms: st.latest_paint.walk_ms,
                                flush_ms: st.latest_paint.flush_ms,
                                render_ms: st.latest_paint.render_ms,
                                present_mode: if st.latest_paint.present_mode.is_empty() {
                                    "async".into()
                                } else {
                                    st.latest_paint.present_mode.clone()
                                },
                                wall: round2(now),
                            };
                            if st.frame_history.len() >= 140 {
                                st.frame_history.pop_front();
                            }
                            st.frame_history.push_back(fp);
                        }
                    }
                } else if let Some((guest, timers, paints, tls, sigs)) =
                    parse_continuous_frame(&entry.msg)
                {
                    st.latest_counters.guest = guest;
                    st.latest_counters.timer_receives = timers;
                    st.latest_counters.paints = paints;
                    if let Some(t) = tls {
                        st.latest_counters.tls = t;
                    }
                    if let Some(s) = sigs {
                        st.latest_counters.signals = s;
                    }
                }
            }
            _ => {
                parse_darwin_traps(&entry.msg, &mut st.vpm_perf);
            }
        }
    }

    pub fn refresh_apps(&self) -> Vec<GuestApp> {
        let (hdc, target) = {
            let st = self.state.lock().unwrap();
            (st.hdc.clone(), st.target.clone())
        };
        let Some(t) = target else {
            return Vec::new();
        };
        let cmd = format!("bm dump -n {BUNDLE_NAME}");
        let (ok, out, _) = run_hdc(&hdc, Some(&t), &["shell", &cmd]);
        if !ok {
            return self.state.lock().unwrap().apps.clone();
        }
        let Some(idx) = out.find('{') else {
            return self.state.lock().unwrap().apps.clone();
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&out[idx..]) else {
            return self.state.lock().unwrap().apps.clone();
        };
        let mut apps = Vec::new();
        if let Some(mods) = val.get("hapModuleInfos").and_then(|v| v.as_array()) {
            for m in mods {
                let mod_name = m.get("moduleName").and_then(|v| v.as_str()).unwrap_or("");
                let ab_name = m
                    .get("abilityInfos")
                    .and_then(|v| v.as_array())
                    .and_then(|arr| arr.first())
                    .and_then(|a| a.get("name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if mod_name.is_empty() || ab_name.is_empty() {
                    continue;
                }
                let is_guest = mod_name.starts_with("guest_");
                let label = if is_guest {
                    let mut parts: Vec<&str> = mod_name["guest_".len()..].split('_').collect();
                    if parts.len() > 1 && parts.last().is_some_and(|p| p.len() == 8) {
                        parts.pop();
                    }
                    parts
                        .into_iter()
                        .map(|p| {
                            let mut cs = p.chars();
                            match cs.next() {
                                Some(first) => format!("{}{}", first.to_uppercase(), cs.as_str()),
                                None => String::new(),
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                } else {
                    mod_name.to_string()
                };
                apps.push(GuestApp {
                    module: mod_name.to_string(),
                    ability: ab_name.to_string(),
                    label,
                    kind: if is_guest { "guest".into() } else { "host".into() },
                });
            }
        }
        apps.sort_by(|a, b| {
            let ka = if a.kind == "guest" { 0 } else { 1 };
            let kb = if b.kind == "guest" { 0 } else { 1 };
            ka.cmp(&kb).then_with(|| a.label.cmp(&b.label))
        });
        let mut st = self.state.lock().unwrap();
        st.apps = apps.clone();
        apps
    }

    pub fn refresh_flags(&self) -> BTreeMap<String, String> {
        let (hdc, target) = {
            let st = self.state.lock().unwrap();
            (st.hdc.clone(), st.target.clone())
        };
        let Some(t) = target else {
            return BTreeMap::new();
        };
        let names = [
            "harmonios-fast-sigtrap",
            "harmonios-performance",
            "harmonios-frame-diag",
            "harmonios-skip-display",
        ];
        let script = names
            .iter()
            .map(|n| {
                format!(
                    "printf \"{n}=\"; cat /data/app/el2/100/base/{BUNDLE_NAME}/files/{n} 2>/dev/null || echo \"(unset)\"; echo \"\""
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        let (ok, out, _) = run_hdc(&hdc, Some(&t), &["shell", &script]);
        let mut flags = BTreeMap::new();
        if ok {
            for line in out.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    if names.contains(&k) {
                        let val = v.trim();
                        flags.insert(
                            k.to_string(),
                            if val.is_empty() {
                                "(unset)".to_string()
                            } else {
                                val.to_string()
                            },
                        );
                    }
                }
            }
        }
        let mut st = self.state.lock().unwrap();
        st.flags = flags.clone();
        flags
    }

    pub fn set_flag(&self, name: &str, value: &str) -> (bool, String) {
        let allowed = [
            "harmonios-fast-sigtrap",
            "harmonios-performance",
            "harmonios-frame-diag",
            "harmonios-skip-display",
        ];
        if !allowed.contains(&name) {
            return (false, "unknown flag".into());
        }
        let (hdc, target) = {
            let st = self.state.lock().unwrap();
            (st.hdc.clone(), st.target.clone())
        };
        let Some(t) = target else {
            return (false, "no device selected".into());
        };
        let tmp = std::env::temp_dir().join(format!("hm_flag_{}_{}.txt", std::process::id(), name));
        if std::fs::write(&tmp, format!("{}\n", value.trim())).is_err() {
            return (false, "failed to write temp flag".into());
        }
        let dest = format!("data/storage/el2/base/files/{name}");
        let tmp_str = tmp.to_string_lossy().into_owned();
        let (ok, out, err) = run_hdc(&hdc, Some(&t), &["file", "send", "-b", BUNDLE_NAME, &tmp_str, &dest]);
        let _ = std::fs::remove_file(&tmp);
        self.refresh_flags();
        (ok, format!("{out} {err}").trim().to_string())
    }

    pub fn start_profile(self: &Arc<Self>, duration: u32, frequency: u32, tid: u32) -> (bool, String) {
        let (hdc, target, pid, repo_root) = {
            let mut st = self.state.lock().unwrap();
            if st.profiler_status == "recording" || st.profiler_status == "analyzing" {
                return (false, "profiler already running".into());
            }
            let Some(t) = st.target.clone() else {
                return (false, "no device selected".into());
            };
            let Some(p) = st.host_pid else {
                return (false, format!("{BUNDLE_NAME} is not running on device"));
            };
            let dur = duration.clamp(1, 20);
            st.profiler_status = "recording".into();
            st.profiler_error.clear();
            st.profiler_started_at = now_sec();
            st.profiler_duration = dur;
            (st.hdc.clone(), t, p, st.repo_root.clone())
        };

        let dur = duration.clamp(1, 20);
        let freq = frequency.clamp(100, 4000);
        let tid_opt = if tid > 0 { Some(tid as u64) } else { None };
        let b = Arc::clone(self);

        thread::Builder::new()
            .name("hm-hiperf".into())
            .spawn(move || {
                let ts = now_sec() as u64;
                let remote_file = format!("{REMOTE_PERF_PREFIX}{ts}.perf");
                let selector = match tid_opt {
                    Some(t) => format!("-t {t}"),
                    None => format!("-p {pid}"),
                };
                let rec_cmd = format!(
                    "hiperf record {selector} -d {dur} -f {freq} --clockid monotonic -s fp -o {remote_file}"
                );
                let (ok_rec, out_rec, err_rec) = run_hdc(&hdc, Some(&target), &["shell", &rec_cmd]);
                if !ok_rec {
                    let mut st = b.state.lock().unwrap();
                    st.profiler_status = "error".into();
                    st.profiler_error = format!("{err_rec} {out_rec}").trim().to_string();
                    let _ = run_hdc(&hdc, Some(&target), &["shell", &format!("rm -f {remote_file}")]);
                    return;
                }
                {
                    let mut st = b.state.lock().unwrap();
                    st.profiler_status = "analyzing".into();
                }
                let dump_cmd = format!("hiperf dump -i {remote_file}");
                let (ok_dump, dump_out, err_dump) = run_hdc(&hdc, Some(&target), &["shell", &dump_cmd]);
                let _ = run_hdc(&hdc, Some(&target), &["shell", &format!("rm -f {remote_file}")]);
                if !ok_dump || dump_out.is_empty() {
                    let mut st = b.state.lock().unwrap();
                    st.profiler_status = "error".into();
                    st.profiler_error = if err_dump.trim().is_empty() {
                        "hiperf dump empty".into()
                    } else {
                        err_dump.trim().to_string()
                    };
                    return;
                }
                let secs = ts % 86400;
                let rec_at = format!("{:02}:{:02}:{:02}", (secs / 3600 + 8) % 24, (secs % 3600) / 60, secs % 60);
                let parsed = build_hiperf_profile(
                    &dump_out,
                    repo_root.as_deref(),
                    pid,
                    tid_opt,
                    dur,
                    freq,
                    rec_at,
                );
                let mut st = b.state.lock().unwrap();
                st.profiler_result = Some(parsed);
                st.profiler_status = "ready".into();
            })
            .ok();

        (true, "recording started".into())
    }

    pub fn get_profile_result_json(&self) -> String {
        let st = self.state.lock().unwrap();
        serde_json::json!({
            "status": st.profiler_status,
            "error": st.profiler_error,
            "result": st.profiler_result,
        })
        .to_string()
    }

    pub fn run_shell_async(&self, shell_cmd: String) -> (bool, String) {
        let (hdc, target) = {
            let st = self.state.lock().unwrap();
            (st.hdc.clone(), st.target.clone())
        };
        let Some(t) = target else {
            return (false, "no device selected".into());
        };
        thread::spawn(move || {
            let _ = run_hdc(&hdc, Some(&t), &["shell", &shell_cmd]);
        });
        (true, "dispatched".into())
    }

    /// Run an input command (primary `uitest uiInput`, optional `uinput` fallback)
    /// asynchronously and immediately wake the mirror capture thread once done.
    pub fn run_input_async(
        self: &Arc<Self>,
        primary_cmd: String,
        fallback_cmd: Option<String>,
    ) -> (bool, String) {
        let (hdc, target) = {
            let st = self.state.lock().unwrap();
            (st.hdc.clone(), st.target.clone())
        };
        let Some(t) = target else {
            return (false, "no device selected".into());
        };
        let backend = Arc::clone(self);
        thread::spawn(move || {
            let (ok, out, err) = run_hdc(&hdc, Some(&t), &["shell", &primary_cmd]);
            let combined = format!("{out} {err}").to_ascii_lowercase();
            let looks_failed = !ok
                || combined.contains("unknown")
                || combined.contains("missing parameter")
                || combined.contains("error:")
                || combined.contains("fail");
            if looks_failed {
                if let Some(fb) = fallback_cmd {
                    let _ = run_hdc(&hdc, Some(&t), &["shell", &fb]);
                }
            }
            thread::sleep(Duration::from_millis(90));
            backend.wake_mirror();
        });
        (true, "dispatched".into())
    }

    pub fn get_logs_json(&self, tag: &str, level: &str, query: &str) -> String {
        let q = query.trim().to_ascii_lowercase();
        let st = self.state.lock().unwrap();
        let filtered: Vec<&LogEntry> = st
            .logs
            .iter()
            .filter(|r| {
                if !tag.is_empty() && tag != "All" && r.tag != tag {
                    return false;
                }
                if !level.is_empty() && level != "All" && r.level != level {
                    return false;
                }
                if !q.is_empty()
                    && !r.msg.to_ascii_lowercase().contains(&q)
                    && !r.tag.to_ascii_lowercase().contains(&q)
                {
                    return false;
                }
                true
            })
            .collect();
        let start = filtered.len().saturating_sub(200);
        serde_json::json!({ "logs": &filtered[start..] }).to_string()
    }

    pub fn clear_logs(&self) -> bool {
        self.state.lock().unwrap().logs.clear();
        true
    }

    fn apply_net_event(st: &mut InnerState, ev: NetEvent, ts: &str, now: f64) {
        let short_ts = ts.split_whitespace().nth(1).unwrap_or(ts).to_string();
        match ev {
            NetEvent::HttpReq {
                id,
                method,
                url,
                req_size,
                req_headers,
                req_body,
                req_body_binary,
            } => {
                let key = format!("http-{id}");
                if let Some(existing) = st.network_requests.iter_mut().rev().find(|r| r.id == key) {
                    if !req_headers.is_empty() {
                        existing.req_headers = req_headers;
                    }
                    if !req_body.is_empty() {
                        existing.req_body = req_body;
                        existing.req_body_binary = req_body_binary;
                    }
                    if req_size > 0 {
                        existing.req_size = req_size;
                    }
                    return;
                }
                let (host, path) = split_url_host_path(&url);
                st.network_seq += 1;
                if st.network_requests.len() >= 500 {
                    st.network_requests.pop_front();
                }
                st.network_requests.push_back(NetworkRequest {
                    id: key,
                    seq: st.network_seq,
                    source: "NSURLSession".into(),
                    resource_type: "xhr".into(),
                    method,
                    url,
                    host,
                    path,
                    status: 0,
                    status_text: "Pending".into(),
                    state: "pending".into(),
                    mime_type: "pending".into(),
                    req_size,
                    resp_size: 0,
                    started_at: now,
                    finished_at: None,
                    duration_ms: 0.0,
                    start_ts: short_ts,
                    error_code: 0,
                    error_msg: String::new(),
                    req_headers,
                    resp_headers: BTreeMap::new(),
                    req_body,
                    req_body_binary,
                    resp_body: String::new(),
                    resp_body_binary: false,
                });
            }
            NetEvent::HttpResp {
                id,
                status,
                resp_size,
                error_code,
                error_msg,
                resp_headers,
                resp_body,
                resp_body_binary,
            } => {
                let key = format!("http-{id}");
                if let Some(existing) = st.network_requests.iter_mut().rev().find(|r| r.id == key) {
                    existing.status = status;
                    existing.error_code = error_code;
                    if !error_msg.is_empty() {
                        existing.error_msg = error_msg;
                    }
                    existing.status_text = http_status_text(status, error_code);
                    existing.state = if error_code != 0 || status >= 400 {
                        "error".into()
                    } else {
                        "done".into()
                    };
                    existing.resp_size = resp_size;
                    if existing.finished_at.is_none() {
                        existing.finished_at = Some(now);
                        existing.duration_ms = round1(((now - existing.started_at).max(0.0)) * 1000.0);
                    }
                    if !resp_headers.is_empty() {
                        existing.resp_headers = resp_headers;
                    }
                    if !resp_body.is_empty() {
                        existing.resp_body = resp_body;
                        existing.resp_body_binary = resp_body_binary;
                    }
                    existing.mime_type = if error_code != 0 {
                        "error".into()
                    } else {
                        infer_mime_type(&existing.url, &existing.resp_headers, &existing.resp_body)
                    };
                    if existing.mime_type.contains("image") {
                        existing.resource_type = "img".into();
                    } else if existing.mime_type.contains("html") {
                        existing.resource_type = "doc".into();
                    }
                }
            }
            NetEvent::WebViewLoad { wv_id, url } => {
                let (host, path) = split_url_host_path(&url);
                st.network_seq += 1;
                if st.network_requests.len() >= 500 {
                    st.network_requests.pop_front();
                }
                let seq = st.network_seq;
                st.network_requests.push_back(NetworkRequest {
                    id: format!("wv-{wv_id}-{seq}"),
                    seq,
                    source: "WKWebView".into(),
                    resource_type: "doc".into(),
                    method: "LOAD".into(),
                    url,
                    host,
                    path,
                    status: 0,
                    status_text: "Loading".into(),
                    state: "pending".into(),
                    mime_type: "text/html".into(),
                    req_size: 0,
                    resp_size: 0,
                    started_at: now,
                    finished_at: None,
                    duration_ms: 0.0,
                    start_ts: short_ts,
                    error_code: 0,
                    error_msg: String::new(),
                    req_headers: BTreeMap::new(),
                    resp_headers: BTreeMap::new(),
                    req_body: String::new(),
                    req_body_binary: false,
                    resp_body: String::new(),
                    resp_body_binary: false,
                });
            }
            NetEvent::WebViewFinish { wv_id, url, title, failed } => {
                let prefix = format!("wv-{wv_id}-");
                if let Some(existing) = st
                    .network_requests
                    .iter_mut()
                    .rev()
                    .find(|r| r.id.starts_with(&prefix) && r.state == "pending")
                {
                    if !url.is_empty() {
                        let (host, path) = split_url_host_path(&url);
                        existing.url = url;
                        existing.host = host;
                        existing.path = path;
                    }
                    existing.finished_at = Some(now);
                    existing.duration_ms = round1(((now - existing.started_at).max(0.0)) * 1000.0);
                    if failed {
                        existing.status = 0;
                        existing.status_text = "Load Failed".into();
                        existing.state = "error".into();
                    } else {
                        existing.status = 200;
                        existing.status_text = if title.is_empty() {
                            "200 Loaded".into()
                        } else {
                            format!("200 {title}")
                        };
                        existing.state = "done".into();
                    }
                }
            }
            NetEvent::DnsLookup { host, service, ok, count, err_code } => {
                st.network_seq += 1;
                if st.network_requests.len() >= 500 {
                    st.network_requests.pop_front();
                }
                let seq = st.network_seq;
                let url = if service.is_empty() {
                    format!("dns://{host}")
                } else {
                    format!("dns://{host}:{service}")
                };
                st.network_requests.push_back(NetworkRequest {
                    id: format!("dns-{seq}"),
                    seq,
                    source: "DNS".into(),
                    resource_type: "dns".into(),
                    method: "DNS".into(),
                    url,
                    host: host.clone(),
                    path: if service.is_empty() { host } else { format!("{host}:{service}") },
                    status: if ok { 200 } else { 0 },
                    status_text: if ok {
                        format!("{count} addr")
                    } else {
                        format!("DNS Err ({err_code})")
                    },
                    state: if ok { "done".into() } else { "error".into() },
                    mime_type: "dns".into(),
                    req_size: 0,
                    resp_size: 0,
                    started_at: now,
                    finished_at: Some(now),
                    duration_ms: 1.0,
                    start_ts: short_ts,
                    error_code: if ok { 0 } else { err_code },
                    error_msg: if ok { String::new() } else { format!("getaddrinfo failed ({err_code})") },
                    req_headers: BTreeMap::new(),
                    resp_headers: BTreeMap::new(),
                    req_body: String::new(),
                    req_body_binary: false,
                    resp_body: String::new(),
                    resp_body_binary: false,
                });
            }
        }
    }

    pub fn get_network_requests_json(&self, filter_type: &str, query: &str) -> String {
        let q = query.trim().to_ascii_lowercase();
        let st = self.state.lock().unwrap();
        let filtered: Vec<&NetworkRequest> = st
            .network_requests
            .iter()
            .filter(|r| {
                match filter_type {
                    "all" | "All" | "" => {}
                    "xhr" => {
                        if r.resource_type != "xhr" {
                            return false;
                        }
                    }
                    "doc" => {
                        if r.resource_type != "doc" {
                            return false;
                        }
                    }
                    "dns" => {
                        if r.resource_type != "dns" {
                            return false;
                        }
                    }
                    "err" => {
                        if r.state != "error" {
                            return false;
                        }
                    }
                    other => {
                        if r.resource_type != other && !r.source.eq_ignore_ascii_case(other) {
                            return false;
                        }
                    }
                }
                if !q.is_empty() {
                    let status_s = r.status.to_string();
                    let hay_match = r.url.to_ascii_lowercase().contains(&q)
                        || r.host.to_ascii_lowercase().contains(&q)
                        || r.method.to_ascii_lowercase().contains(&q)
                        || r.status_text.to_ascii_lowercase().contains(&q)
                        || status_s.contains(&q)
                        || r.mime_type.to_ascii_lowercase().contains(&q);
                    if !hay_match {
                        return false;
                    }
                }
                true
            })
            .collect();
        serde_json::json!({
            "recording": st.network_recording,
            "total": st.network_requests.len(),
            "requests": filtered,
        })
        .to_string()
    }

    pub fn clear_network_requests(&self) -> bool {
        let mut st = self.state.lock().unwrap();
        st.network_requests.clear();
        true
    }

    pub fn set_network_recording(&self, enabled: bool) -> bool {
        let mut st = self.state.lock().unwrap();
        st.network_recording = enabled;
        enabled
    }

    pub fn get_state_json(&self) -> String {
        let st = self.state.lock().unwrap();
        let m = self.mirror.lock().unwrap();
        let frames: Vec<FramePoint> = st.frame_history.iter().cloned().collect();
        let mut dts: Vec<f64> = frames.iter().filter(|f| f.dt_ms > 0.0).map(|f| f.dt_ms).collect();
        let avg_ms = if dts.is_empty() {
            0.0
        } else {
            round1(dts.iter().sum::<f64>() / dts.len() as f64)
        };
        dts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let p95_ms = if dts.is_empty() {
            0.0
        } else {
            round1(dts[(dts.len() as f64 * 0.95).min((dts.len() - 1) as f64) as usize])
        };
        let jank_count = dts.iter().filter(|&&d| d > 33.4).count();
        let jank_pct = if dts.is_empty() {
            0.0
        } else {
            round1(100.0 * jank_count as f64 / dts.len() as f64)
        };
        let tail_start = frames.len().saturating_sub(100);
        let elapsed_sec = if st.profiler_status == "recording" || st.profiler_status == "analyzing" {
            round1((now_sec() - st.profiler_started_at).max(0.0))
        } else {
            0.0
        };

        let view = InspectorState {
            connected: st.connected,
            target: st.target.clone().unwrap_or_default(),
            devices: st.target.clone().into_iter().collect(),
            bundle: BUNDLE_NAME.into(),
            host_pid: st.host_pid,
            nproc: st.nproc,
            live_fps: st.compute_live_fps(),
            frame_stats: FrameStats {
                count: frames.len(),
                avg_ms,
                p95_ms,
                jank_pct,
                async_count: st.async_present_count,
                sync_fallback_count: st.sync_fallback_count,
            },
            latest_paint: st.latest_paint.clone(),
            latest_render: st.latest_render.clone(),
            latest_async_readback_ms: st.latest_async_readback_ms,
            latest_async_present_ms: st.latest_async_present_ms,
            latest_gpu_audit: st.latest_gpu_audit.clone(),
            latest_counters: st.latest_counters.clone(),
            latest_mem: st.latest_mem.clone(),
            threads: st.latest_threads.clone(),
            metrics_history: st.metrics_history.iter().cloned().collect(),
            frame_history: frames[tail_start..].to_vec(),
            mirror: MirrorInfo {
                width: m.width,
                height: m.height,
                seq: m.seq,
                bytes: m.bytes.len(),
                capture_ms: m.capture_ms,
                fps: m.fps,
                active: self.mirror_active.load(Ordering::Acquire),
                error: m.error.clone(),
                base_url: st.mirror_base_url.clone(),
            },
            profiler: ProfilerStatusView {
                status: st.profiler_status.clone(),
                error: st.profiler_error.clone(),
                elapsed_sec,
                duration: st.profiler_duration,
                has_result: st.profiler_result.is_some(),
                total_samples: st.profiler_result.as_ref().map(|r| r.total_samples).unwrap_or(0),
                recorded_at: st
                    .profiler_result
                    .as_ref()
                    .map(|r| r.recorded_at.clone())
                    .unwrap_or_default(),
            },
            apps: st.apps.clone(),
            flags: st.flags.clone(),
            vpm_perf: st.vpm_perf.clone(),
        };
        serde_json::to_string(&view).unwrap_or_else(|_| "{}".into())
    }
}
