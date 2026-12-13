//! Registry-backed IOKit, `IOMobileFramebufferShim`, `IOHIDEventService`, `AppleKeyStore`,
//! `IOPMrootDomain`, `AppleSMC`, `AppleAPFSContainer`, and `IOSurfaceRoot` kernel subsystem
//! for Full iOS Simulator Mode (`vpm_proc::is_simulator_mode() == true`).
//!
//! 100% Pure Rust. Zero Go, Zero Python.

use super::{Process, TrapFrame};
use crate::darwin::abi::{KernReturn, MachMsgReturn, ARM64_PAGE_MASK};
use crate::iokit_registry::{
    dict_set, parse_os_binary, parse_os_prop, serialize_os_binary, serialize_os_xml, OsValue,
    PLANE_IO_DEVICE_TREE, PLANE_IO_SERVICE,
};
use crate::iosurface::{create_shared_fd, host_mmap_shared_rw};
use crate::mig::ids::{IOKitRoutine, IOReturn};
use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};

const NDR: [u8; 8] = [0, 0, 0, 0, 1, 0, 0, 0];

const K_IO_RETURN_SUCCESS: i32 = 0;
const K_IO_RETURN_NO_MEMORY: i32 = 0xe000_02bd_u32 as i32;
const K_IO_RETURN_NO_RESOURCES: i32 = 0xe000_02be_u32 as i32;
const K_IO_RETURN_IPC_ERROR: i32 = 0xe000_02bf_u32 as i32;
const K_IO_RETURN_NO_DEVICE: i32 = 0xe000_02c0_u32 as i32;
const K_IO_RETURN_BAD_ARGUMENT: i32 = 0xe000_02c2_u32 as i32;
const K_IO_RETURN_UNSUPPORTED: i32 = 0xe000_02c7_u32 as i32;
const K_IO_RETURN_NO_SPACE: i32 = 0xe000_02db_u32 as i32;
const K_IO_RETURN_NOT_FOUND: i32 = 0xe000_02f0_u32 as i32;

const WRAPPED_KEY_MAGIC: u32 = 0x574b_4449; // 'IDKW'
const HID_EVENT_SERVICE_CLIENT_TYPE: u32 = 0x6573_7563; // 'esuc'
const HID_FAST_PATH_CLIENT_TYPE: u32 = 2;
const HID_QUEUE_BYTES: u64 = 0x10000;
const HID_QUEUE_SIZE: u32 = (HID_QUEUE_BYTES as u32) - 12 - 28;

const USAGE_PAGE_CONSUMER: u32 = 0x0C;
const USAGE_CONSUMER_CONTROL: u32 = 0x01;
const USAGE_PAGE_DIGITIZER: u32 = 0x0D;
const USAGE_TOUCH_SCREEN: u32 = 0x04;
const USAGE_PAGE_TELEPHONY: u32 = 0x0B;
const USAGE_TELEPHONY_PHONE: u32 = 0x01;
const USAGE_RINGER: u32 = 0x2E;

const USAGE_PAGE_APPLE_VENDOR_MOTION: u32 = 0xFF0C;
const USAGE_DEVICE_MOTION: u32 = 0x05;

/// Host frame presentation callback invoked synchronously/asynchronously on `IOMobileFramebuffer` `SwapEnd`.
pub type PresentSurfaceCallback = extern "C" fn(
    swap_id: u32,
    surface_id: u32,
    width: u32,
    height: u32,
    bytes_per_row: u32,
    pixel_format: u32,
    pixels: *const u8,
    byte_len: usize,
);

static PANEL_WIDTH: AtomicU32 = AtomicU32::new(1284);
static PANEL_HEIGHT: AtomicU32 = AtomicU32::new(2778);
static PANEL_PPI: AtomicU32 = AtomicU32::new(458);
static PANEL_REFRESH_HZ: AtomicU32 = AtomicU32::new(120);
static PANEL_ON: AtomicBool = AtomicBool::new(true);
static RINGER_ON: AtomicBool = AtomicBool::new(true);
static SWAP_COUNTER: AtomicU32 = AtomicU32::new(0);
static FRONT_SURFACE_ID: AtomicU32 = AtomicU32::new(0);

static BATTERY_PERCENT: AtomicU32 = AtomicU32::new(85);
static BATTERY_CHARGING: AtomicBool = AtomicBool::new(false);
static BATTERY_EXTERNAL: AtomicBool = AtomicBool::new(false);
static BATTERY_ENV_LOADED: AtomicBool = AtomicBool::new(false);

static PRESENT_CALLBACK: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Debug)]
pub struct RegNode {
    pub name: String,
    pub cls: String,
    pub chain: Vec<String>,
    pub id: u64,
    pub planes: u64,
    pub props: OsValue,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
}

pub struct SimRegistry {
    pub loaded: bool,
    pub ios_root: Option<PathBuf>,
    pub nodes: Vec<RegNode>,
    pub dt_root: Option<usize>,
    pub battery_node: Option<usize>,
}

impl Default for SimRegistry {
    fn default() -> Self {
        Self {
            loaded: false,
            ios_root: None,
            nodes: Vec::new(),
            dt_root: None,
            battery_node: None,
        }
    }
}

static REGISTRY: OnceLock<RwLock<SimRegistry>> = OnceLock::new();

fn registry_lock() -> &'static RwLock<SimRegistry> {
    REGISTRY.get_or_init(|| RwLock::new(SimRegistry::default()))
}

#[derive(Clone, Debug)]
enum IoHandle {
    IoMain,
    Object {
        node: usize,
    },
    Iterator {
        items: Vec<usize>,
        pos: usize,
    },
    Connect {
        node: usize,
        connect_type: u32,
        home_button: bool,
        report_queue_addr: u64,
        fast_path_addr: u64,
    },
}

struct HidServiceBinding {
    node: usize,
    usage_page: u32,
    usage: u32,
    shared_fd: i32,
    host_queue: *mut u32,
    guest_mappings: HashMap<u32, u64>,
    owner_pid: u32,
    notify_port: u32,
    input_time_ns: u64,
}

unsafe impl Send for HidServiceBinding {}

impl Drop for HidServiceBinding {
    fn drop(&mut self) {
        #[cfg(unix)]
        unsafe {
            extern "C" {
                fn munmap(addr: *mut c_void, len: usize) -> i32;
                fn close(fd: i32) -> i32;
            }
            if !self.host_queue.is_null() {
                let _ = munmap(self.host_queue.cast(), HID_QUEUE_BYTES as usize);
                self.host_queue = std::ptr::null_mut();
            }
            if self.shared_fd >= 0 {
                let _ = close(self.shared_fd);
                self.shared_fd = -1;
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
struct FingerContact {
    down: bool,
    from_edge: bool,
    x: f32,
    y: f32,
}

struct HidRuntime {
    services: Vec<HidServiceBinding>,
    fingers: [FingerContact; 5],
    hid_sys_fd: i32,
    hid_sys_mappings: HashMap<u32, u64>,
}

impl Default for HidRuntime {
    fn default() -> Self {
        Self {
            services: Vec::new(),
            fingers: [FingerContact::default(); 5],
            hid_sys_fd: -1,
            hid_sys_mappings: HashMap::new(),
        }
    }
}

static PORT_HANDLES: OnceLock<Mutex<HashMap<(u32, u32), IoHandle>>> = OnceLock::new();
static HID_RUNTIME: OnceLock<Mutex<HidRuntime>> = OnceLock::new();

fn handles_lock() -> &'static Mutex<HashMap<(u32, u32), IoHandle>> {
    PORT_HANDLES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn hid_lock() -> &'static Mutex<HidRuntime> {
    HID_RUNTIME.get_or_init(|| Mutex::new(HidRuntime::default()))
}

fn monotonic_now_ns() -> u64 {
    #[cfg(unix)]
    unsafe {
        #[repr(C)]
        struct Timespec {
            tv_sec: i64,
            tv_nsec: i64,
        }
        extern "C" {
            fn clock_gettime(clk_id: i32, tp: *mut Timespec) -> i32;
        }
        #[cfg(target_os = "macos")]
        const CLOCK_MONOTONIC_ID: i32 = 6;
        #[cfg(not(target_os = "macos"))]
        const CLOCK_MONOTONIC_ID: i32 = 1;
        let mut ts = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        if clock_gettime(CLOCK_MONOTONIC_ID, &mut ts) == 0 {
            return (ts.tv_sec.max(0) as u64)
                .saturating_mul(1_000_000_000)
                .saturating_add(ts.tv_nsec.max(0) as u64);
        }
    }
    0
}

fn mach_time_of(floor: &mut u64, host_ns: u64) -> u64 {
    let now = monotonic_now_ns();
    let mut at = now;
    if host_ns != 0 && host_ns <= now && now - host_ns < 250_000_000 {
        at = host_ns;
    }
    if at < *floor {
        at = *floor;
    }
    *floor = at;
    at
}

fn ensure_battery_from_env() {
    if BATTERY_ENV_LOADED.swap(true, Ordering::AcqRel) {
        return;
    }
    if let Ok(lvl) = std::env::var("HM_BATTERY_LEVEL") {
        if let Ok(pct) = lvl.trim().parse::<u32>() {
            BATTERY_PERCENT.store(pct.clamp(1, 100), Ordering::Release);
        }
    }
    if let Ok(chg) = std::env::var("HM_BATTERY_CHARGING") {
        let on = matches!(chg.trim(), "1" | "true" | "TRUE" | "yes");
        BATTERY_CHARGING.store(on, Ordering::Release);
        BATTERY_EXTERNAL.store(on, Ordering::Release);
    }
}

/// Return the currently configured Simulator `ios-root` directory (without trailing `/`),
/// or an empty string if none is configured.
pub fn current_ios_root() -> String {
    let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
    reg.ios_root
        .as_ref()
        .map(|p| p.to_string_lossy().trim_end_matches('/').to_string())
        .unwrap_or_default()
}

/// Configure `ios-root` path and host `XComponent` panel dimensions/refresh rate.
pub fn configure_root_and_panel(
    ios_root: Option<&Path>,
    width: u32,
    height: u32,
    ppi: u32,
    refresh_hz: u32,
) {
    if width > 0 && height > 0 {
        PANEL_WIDTH.store(width, Ordering::Release);
        PANEL_HEIGHT.store(height, Ordering::Release);
    }
    if ppi > 0 {
        PANEL_PPI.store(ppi, Ordering::Release);
    }
    if refresh_hz > 0 {
        PANEL_REFRESH_HZ.store(refresh_hz, Ordering::Release);
    }
    let mut reg = registry_lock().write().unwrap_or_else(|e| e.into_inner());
    if let Some(root) = ios_root {
        let changed = reg.ios_root.as_deref() != Some(root);
        reg.ios_root = Some(root.to_path_buf());
        if changed {
            reg.loaded = false;
            reg.nodes.clear();
            reg.dt_root = None;
            reg.battery_node = None;
        }
    }
    if reg.loaded {
        sync_display_timing(&mut reg);
    }
    drop(reg);
    #[cfg(unix)]
    if let Some(root) = ios_root {
        super::sim_socket::reset_for_boot(root.to_string_lossy().trim_end_matches('/'));
    }
}

/// Load an already-constructed `OsValue` registry root (used by unit tests and custom setups).
pub fn load_registry_from_value(root: &OsValue) {
    let mut reg = registry_lock().write().unwrap_or_else(|e| e.into_inner());
    reg.nodes.clear();
    reg.dt_root = None;
    reg.battery_node = None;
    add_node_recursive(&mut reg, root, None);
    post_process_registry(&mut reg);
    reg.loaded = true;
}

pub fn set_present_callback(cb: Option<PresentSurfaceCallback>) {
    PRESENT_CALLBACK.store(cb.map(|f| f as usize).unwrap_or(0), Ordering::Release);
}

pub fn front_surface_id() -> u32 {
    FRONT_SURFACE_ID.load(Ordering::Acquire)
}

pub fn cleanup_process(pid: u32) {
    {
        let mut map = handles_lock().lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|&(p, _), _| p != pid);
    }
    {
        let mut hid = hid_lock().lock().unwrap_or_else(|e| e.into_inner());
        hid.hid_sys_mappings.remove(&pid);
        for svc in &mut hid.services {
            svc.guest_mappings.remove(&pid);
            if svc.owner_pid == pid {
                svc.owner_pid = 0;
                svc.notify_port = 0;
            }
        }
    }
}

fn ensure_registry_loaded() {
    {
        let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
        if reg.loaded {
            return;
        }
    }
    let mut reg = registry_lock().write().unwrap_or_else(|e| e.into_inner());
    if reg.loaded {
        return;
    }
    ensure_battery_from_env();
    reg.nodes.clear();
    reg.dt_root = None;
    reg.battery_node = None;

    let mut loaded_from_file = false;
    if let Some(root_dir) = reg.ios_root.clone() {
        let id_path = root_dir.join("System/Library/Caches/idroid/identity");
        if let Ok(text) = std::fs::read_to_string(&id_path) {
            for line in text.lines() {
                if let Some(panel) = line.strip_prefix("panel=") {
                    let (wh, ppi_opt) = match panel.split_once('@') {
                        Some((a, b)) => (a, b.parse::<u32>().ok()),
                        None => (panel, None),
                    };
                    if let Some((ws, hs)) = wh.split_once('x') {
                        if let (Ok(w), Ok(h)) = (ws.parse::<u32>(), hs.parse::<u32>()) {
                            if PANEL_WIDTH.load(Ordering::Acquire) == 0 {
                                PANEL_WIDTH.store(w, Ordering::Release);
                                PANEL_HEIGHT.store(h, Ordering::Release);
                            }
                        }
                    }
                    if let Some(p) = ppi_opt {
                        if PANEL_PPI.load(Ordering::Acquire) == 0 {
                            PANEL_PPI.store(p, Ordering::Release);
                        }
                    }
                }
            }
        }
        let reg_path = root_dir.join("System/Library/Caches/idroid/registry.bin");
        if let Ok(bytes) = std::fs::read(&reg_path) {
            if let Ok(val) = parse_os_binary(&bytes) {
                add_node_recursive(&mut reg, &val, None);
                loaded_from_file = true;
            }
        }
    }

    if !loaded_from_file {
        build_fallback_minimal_registry(&mut reg);
    }

    post_process_registry(&mut reg);
    reg.loaded = true;
}

fn build_fallback_minimal_registry(reg: &mut SimRegistry) {
    let w = PANEL_WIDTH.load(Ordering::Acquire).max(1170);
    let h = PANEL_HEIGHT.load(Ordering::Acquire).max(2532);
    let ppi = PANEL_PPI.load(Ordering::Acquire).max(458);
    let root = RegNode {
        name: "Root".to_string(),
        cls: "IORegistryEntry".to_string(),
        chain: vec!["IORegistryEntry".to_string(), "OSObject".to_string()],
        id: 0x1_0000_0100,
        planes: PLANE_IO_SERVICE | PLANE_IO_DEVICE_TREE,
        props: OsValue::Dict(Vec::new()),
        parent: None,
        children: vec![1, 2],
    };
    let arm_pe = RegNode {
        name: "D28AP".to_string(),
        cls: "AppleARMPE".to_string(),
        chain: vec![
            "AppleARMPE".to_string(),
            "IOPlatformExpertDevice".to_string(),
            "IOService".to_string(),
            "IORegistryEntry".to_string(),
            "OSObject".to_string(),
        ],
        id: 0x1_0000_0101,
        planes: PLANE_IO_SERVICE,
        props: OsValue::dict(vec![("IOClass", OsValue::str("AppleARMPE"))]),
        parent: Some(0),
        children: vec![3, 4, 5, 6, 7, 8, 9],
    };
    let dt_root = RegNode {
        name: "device-tree".to_string(),
        cls: "IOPlatformExpertDevice".to_string(),
        chain: vec![
            "IOPlatformExpertDevice".to_string(),
            "IOService".to_string(),
            "IORegistryEntry".to_string(),
            "OSObject".to_string(),
        ],
        id: 0x1_0000_0102,
        planes: PLANE_IO_DEVICE_TREE,
        props: OsValue::dict(vec![("model", OsValue::data(b"iPhone14,8\0".to_vec()))]),
        parent: Some(0),
        children: vec![10],
    };
    let io_res = RegNode {
        name: "IOResources".to_string(),
        cls: "IOResources".to_string(),
        chain: vec![
            "IOResources".to_string(),
            "IOService".to_string(),
            "IORegistryEntry".to_string(),
            "OSObject".to_string(),
        ],
        id: 0x1_0000_0103,
        planes: PLANE_IO_SERVICE,
        props: OsValue::dict(vec![
            ("IOClass", OsValue::str("IOResources")),
            ("IOKit", OsValue::str("IOKit")),
        ]),
        parent: Some(1),
        children: Vec::new(),
    };
    let surf_root = RegNode {
        name: "IOSurfaceRoot".to_string(),
        cls: "IOSurfaceRoot".to_string(),
        chain: vec![
            "IOSurfaceRoot".to_string(),
            "IOCoreSurfaceRoot".to_string(),
            "IOService".to_string(),
            "IORegistryEntry".to_string(),
            "OSObject".to_string(),
        ],
        id: 0x1_0000_0104,
        planes: PLANE_IO_SERVICE,
        props: OsValue::dict(vec![("IOClass", OsValue::str("IOSurfaceRoot"))]),
        parent: Some(1),
        children: Vec::new(),
    };
    let disp0 = RegNode {
        name: "IOMobileFramebuffer".to_string(),
        cls: "IOMobileFramebufferShim".to_string(),
        chain: vec![
            "IOMobileFramebufferShim".to_string(),
            "IOMobileFramebufferAP".to_string(),
            "IOMobileFramebuffer".to_string(),
            "IOFramebuffer".to_string(),
            "IOService".to_string(),
            "IORegistryEntry".to_string(),
            "OSObject".to_string(),
        ],
        id: 0x1_0000_0105,
        planes: PLANE_IO_SERVICE,
        props: OsValue::dict(vec![
            ("IOClass", OsValue::str("IOMobileFramebufferShim")),
            ("IOMFBDisplayRefresh", OsValue::num32(120)),
            ("NormalModeHeight", OsValue::num32(h)),
            ("NormalModeWidth", OsValue::num32(w)),
            ("DotPitch", OsValue::num32(ppi)),
            (
                "TimingElements",
                OsValue::Array(vec![OsValue::dict(vec![
                    (
                        "HorizontalAttributes",
                        OsValue::dict(vec![
                            ("Active", OsValue::num32(w)),
                            ("Total", OsValue::num32(w + 80)),
                        ]),
                    ),
                    (
                        "VerticalAttributes",
                        OsValue::dict(vec![
                            ("Active", OsValue::num32(h)),
                            ("Total", OsValue::num32(h + 60)),
                        ]),
                    ),
                ])]),
            ),
        ]),
        parent: Some(1),
        children: Vec::new(),
    };
    let aks = RegNode {
        name: "AppleKeyStore".to_string(),
        cls: "AppleKeyStore".to_string(),
        chain: vec![
            "AppleKeyStore".to_string(),
            "IOService".to_string(),
            "IORegistryEntry".to_string(),
            "OSObject".to_string(),
        ],
        id: 0x1_0000_0106,
        planes: PLANE_IO_SERVICE,
        props: OsValue::dict(vec![("IOClass", OsValue::str("AppleKeyStore"))]),
        parent: Some(1),
        children: Vec::new(),
    };
    let pm = RegNode {
        name: "IOPMrootDomain".to_string(),
        cls: "IOPMrootDomain".to_string(),
        chain: vec![
            "IOPMrootDomain".to_string(),
            "IOService".to_string(),
            "IORegistryEntry".to_string(),
            "OSObject".to_string(),
        ],
        id: 0x1_0000_0107,
        planes: PLANE_IO_SERVICE,
        props: OsValue::dict(vec![("IOClass", OsValue::str("IOPMrootDomain"))]),
        parent: Some(1),
        children: Vec::new(),
    };
    let touch = RegNode {
        name: "AppleMultitouchDevice".to_string(),
        cls: "IOHIDEventDriver".to_string(),
        chain: vec![
            "IOHIDEventDriver".to_string(),
            "IOHIDEventService".to_string(),
            "IOService".to_string(),
            "IORegistryEntry".to_string(),
            "OSObject".to_string(),
        ],
        id: 0x1_0000_0108,
        planes: PLANE_IO_SERVICE,
        props: OsValue::dict(vec![
            ("PrimaryUsagePage", OsValue::num32(USAGE_PAGE_DIGITIZER)),
            ("PrimaryUsage", OsValue::num32(USAGE_TOUCH_SCREEN)),
            ("DisplayIntegrated", OsValue::Bool(true)),
            ("Built-In", OsValue::Bool(true)),
        ]),
        parent: Some(1),
        children: Vec::new(),
    };
    let buttons = RegNode {
        name: "AppleHIDKeyboardEventDriverV2".to_string(),
        cls: "AppleHIDKeyboardEventDriverV2".to_string(),
        chain: vec![
            "AppleHIDKeyboardEventDriverV2".to_string(),
            "IOHIDEventDriver".to_string(),
            "IOHIDEventService".to_string(),
            "IOService".to_string(),
            "IORegistryEntry".to_string(),
            "OSObject".to_string(),
        ],
        id: 0x1_0000_0109,
        planes: PLANE_IO_SERVICE,
        props: OsValue::dict(vec![
            ("PrimaryUsagePage", OsValue::num32(USAGE_PAGE_CONSUMER)),
            ("PrimaryUsage", OsValue::num32(USAGE_CONSUMER_CONTROL)),
            ("Built-In", OsValue::Bool(true)),
        ]),
        parent: Some(1),
        children: Vec::new(),
    };
    let chosen = RegNode {
        name: "chosen".to_string(),
        cls: "IORegistryEntry".to_string(),
        chain: vec!["IORegistryEntry".to_string(), "OSObject".to_string()],
        id: 0x1_0000_010a,
        planes: PLANE_IO_DEVICE_TREE,
        props: OsValue::dict(vec![(
            "display-scale",
            OsValue::data(3u32.to_le_bytes().to_vec()),
        )]),
        parent: Some(2),
        children: Vec::new(),
    };
    reg.dt_root = Some(2);
    reg.nodes = vec![
        root, arm_pe, dt_root, io_res, surf_root, disp0, aks, pm, touch, buttons, chosen,
    ];
}

fn add_node_recursive(reg: &mut SimRegistry, v: &OsValue, parent: Option<usize>) -> usize {
    let idx = reg.nodes.len();
    let name = v
        .get("name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let cls = v
        .get("class")
        .and_then(|x| x.as_str())
        .unwrap_or("IORegistryEntry")
        .to_string();
    let chain = v
        .get("chain")
        .and_then(|x| x.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|c| c.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let id = v.get("id").and_then(|x| x.integer()).unwrap_or(0);
    let planes = v.get("planes").and_then(|x| x.integer()).unwrap_or(0);
    let props = v
        .get("props")
        .cloned()
        .unwrap_or_else(|| OsValue::Dict(Vec::new()));

    reg.nodes.push(RegNode {
        name: name.clone(),
        cls,
        chain,
        id,
        planes,
        props,
        parent,
        children: Vec::new(),
    });
    if name == "device-tree" && reg.dt_root.is_none() {
        reg.dt_root = Some(idx);
    }
    if let Some(children) = v.get("children").and_then(|x| x.as_array()) {
        let mut child_indices = Vec::with_capacity(children.len());
        for ch in children {
            let ci = add_node_recursive(reg, ch, Some(idx));
            child_indices.push(ci);
        }
        reg.nodes[idx].children = child_indices;
    }
    idx
}

fn node_conforms(node: &RegNode, cls: &str) -> bool {
    node.cls == cls || node.chain.iter().any(|c| c == cls)
}

fn post_process_registry(reg: &mut SimRegistry) {
    let ppi = PANEL_PPI.load(Ordering::Acquire);
    let scale: u8 = if ppi > 0 && ppi < 260 { 2 } else { 3 };
    if scale != 3 {
        for n in &mut reg.nodes {
            if n.name == "chosen" {
                if let Some(d) = n.props.as_dict_mut() {
                    for (k, val) in d.iter_mut() {
                        if k == "display-scale" {
                            if let OsValue::Data(bytes) = val {
                                if bytes.len() == 4 {
                                    bytes[0] = scale;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    sync_display_timing(reg);
    size_disk(reg);
    add_virtual_services(reg);
    for (idx, n) in reg.nodes.iter().enumerate() {
        if node_conforms(n, "IOPMPowerSource") {
            reg.battery_node = Some(idx);
            break;
        }
    }
    add_network_stack(reg);
    add_smc(reg);
    add_haptics(reg);
}

fn sync_display_timing(reg: &mut SimRegistry) {
    let w = PANEL_WIDTH.load(Ordering::Acquire);
    let h = PANEL_HEIGHT.load(Ordering::Acquire);
    let ppi = PANEL_PPI.load(Ordering::Acquire).max(227);
    let hz = PANEL_REFRESH_HZ.load(Ordering::Acquire);
    if w == 0 || h == 0 {
        return;
    }
    for n in &mut reg.nodes {
        if n.cls != "IOMobileFramebufferShim" {
            continue;
        }
        let Some(props) = n.props.as_dict_mut() else {
            continue;
        };
        dict_set(props, "NormalModeWidth", OsValue::num32(w));
        dict_set(props, "NormalModeHeight", OsValue::num32(h));
        dict_set(props, "DotPitch", OsValue::num32(ppi));
        dict_set(
            props,
            "IOFBTransform",
            OsValue::num32(if w > h { 0 } else { 3 }),
        );
        if hz > 0 {
            dict_set(props, "IOMFBDisplayRefresh", OsValue::num32(hz));
        }
        for (k, v) in props.iter_mut() {
            if k == "TimingElements" {
                if let OsValue::Array(arr) = v {
                    if let Some(OsValue::Dict(elem)) = arr.first_mut() {
                        let rate16 = (hz as u64) << 16;
                        for (ek, ev) in elem.iter_mut() {
                            if ek == "HorizontalAttributes" {
                                if let Some(ha) = ev.as_dict_mut() {
                                    dict_set(ha, "Active", OsValue::num32(w));
                                    dict_set(ha, "Total", OsValue::num32(w + 80));
                                    if hz > 0 {
                                        dict_set(
                                            ha,
                                            "SyncRate",
                                            OsValue::Number {
                                                bits: 32,
                                                raw: rate16,
                                            },
                                        );
                                        dict_set(
                                            ha,
                                            "PreciseSyncRate",
                                            OsValue::Number {
                                                bits: 32,
                                                raw: rate16,
                                            },
                                        );
                                    }
                                }
                            } else if ek == "VerticalAttributes" {
                                if let Some(va) = ev.as_dict_mut() {
                                    dict_set(va, "Active", OsValue::num32(h));
                                    dict_set(va, "Total", OsValue::num32(h + 60));
                                    if hz > 0 {
                                        dict_set(
                                            va,
                                            "SyncRate",
                                            OsValue::Number {
                                                bits: 32,
                                                raw: rate16,
                                            },
                                        );
                                        dict_set(
                                            va,
                                            "PreciseSyncRate",
                                            OsValue::Number {
                                                bits: 32,
                                                raw: rate16,
                                            },
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            } else if k == "DisplayAttributes" {
                if let Some(da) = v.as_dict_mut() {
                    for (dk, dv) in da.iter_mut() {
                        if dk == "ProductAttributes" {
                            if let Some(pa) = dv.as_dict_mut() {
                                let w_cm = ((w as u64) * 254 / (ppi as u64 * 100)).max(1) as u32;
                                let h_cm = ((h as u64) * 254 / (ppi as u64 * 100)).max(1) as u32;
                                dict_set(pa, "MaxHorizontalImageSize", OsValue::num32(w_cm));
                                dict_set(pa, "MaxVerticalImageSize", OsValue::num32(h_cm));
                            }
                        }
                    }
                }
            }
        }
    }
}

fn size_disk(reg: &mut SimRegistry) {
    #[cfg(unix)]
    if let Some(ref root) = reg.ios_root {
        let var_dir = root.join("private/var");
        let target = if var_dir.exists() {
            var_dir
        } else {
            root.clone()
        };
        if let Ok(c_path) = std::ffi::CString::new(target.to_string_lossy().as_bytes()) {
            #[repr(C)]
            struct Statvfs {
                f_bsize: u64,
                f_frsize: u64,
                f_blocks: u64,
                _rest: [u64; 16],
            }
            extern "C" {
                fn statvfs(path: *const c_char, buf: *mut Statvfs) -> i32;
            }
            let mut sv: Statvfs = unsafe { std::mem::zeroed() };
            if unsafe { statvfs(c_path.as_ptr(), &mut sv) } == 0 && sv.f_blocks > 0 {
                let unit = if sv.f_frsize > 0 {
                    sv.f_frsize
                } else {
                    sv.f_bsize.max(4096)
                };
                let disk_bytes = sv.f_blocks.saturating_mul(unit);
                if disk_bytes > 0 {
                    for n in &mut reg.nodes {
                        if n.cls == "IOMedia" {
                            if let Some(d) = n.props.as_dict_mut() {
                                dict_set(d, "Size", OsValue::num64(disk_bytes));
                            }
                        }
                    }
                }
            }
        }
    }
}

fn max_entry_id(reg: &SimRegistry) -> u64 {
    reg.nodes
        .iter()
        .map(|n| n.id)
        .max()
        .unwrap_or(0x1_0000_0100)
}

fn add_virtual_services(reg: &mut SimRegistry) {
    if reg.nodes.iter().any(|n| n.cls == "IOHIDResource") {
        return;
    }
    let Some(platform) = reg.nodes.iter().position(|n| n.cls == "AppleARMPE") else {
        return;
    };
    let id = max_entry_id(reg) + 1;
    let idx = reg.nodes.len();
    reg.nodes.push(RegNode {
        name: "IOHIDResource".to_string(),
        cls: "IOHIDResource".to_string(),
        chain: vec![
            "IOHIDResource".to_string(),
            "IOService".to_string(),
            "IORegistryEntry".to_string(),
            "OSObject".to_string(),
        ],
        id,
        planes: PLANE_IO_SERVICE,
        props: OsValue::Dict(Vec::new()),
        parent: Some(platform),
        children: Vec::new(),
    });
    reg.nodes[platform].children.push(idx);
}

fn add_network_stack(reg: &mut SimRegistry) {
    let have_stack = reg.nodes.iter().any(|n| n.cls == "IONetworkStack");
    let have_iface = reg
        .nodes
        .iter()
        .any(|n| node_conforms(n, "IONetworkInterface"));
    let resources = reg.nodes.iter().position(|n| n.cls == "IOResources");
    let platform = reg.nodes.iter().position(|n| n.cls == "AppleARMPE");
    let mut top = max_entry_id(reg);

    if !have_stack {
        if let Some(res_idx) = resources {
            top += 1;
            let idx = reg.nodes.len();
            reg.nodes.push(RegNode {
                name: "IONetworkStack".to_string(),
                cls: "IONetworkStack".to_string(),
                chain: vec![
                    "IONetworkStack".to_string(),
                    "IOService".to_string(),
                    "IORegistryEntry".to_string(),
                    "OSObject".to_string(),
                ],
                id: top,
                planes: PLANE_IO_SERVICE,
                props: OsValue::dict(vec![
                    ("IOClass", OsValue::str("IONetworkStack")),
                    ("IOProviderClass", OsValue::str("IOResources")),
                    ("IOMatchCategory", OsValue::str("IONetworkStack")),
                    ("IOUserClientClass", OsValue::str("IONetworkStackUserClient")),
                ]),
                parent: Some(res_idx),
                children: Vec::new(),
            });
            reg.nodes[res_idx].children.push(idx);
        }
    }

    if !have_iface {
        if let Some(plat_idx) = platform {
            const EN0_MAC: [u8; 6] = [0x02, 0xd2, 0x7a, 0x00, 0x00, 0x01];
            top += 1;
            let bus_idx = reg.nodes.len();
            reg.nodes.push(RegNode {
                name: "idroid-net".to_string(),
                cls: "IOService".to_string(),
                chain: vec![
                    "IOService".to_string(),
                    "IORegistryEntry".to_string(),
                    "OSObject".to_string(),
                ],
                id: top,
                planes: PLANE_IO_SERVICE,
                props: OsValue::dict(vec![("name", OsValue::str("ethernet"))]),
                parent: Some(plat_idx),
                children: Vec::new(),
            });
            reg.nodes[plat_idx].children.push(bus_idx);

            top += 1;
            let ctl_idx = reg.nodes.len();
            reg.nodes.push(RegNode {
                name: "IOEthernetController".to_string(),
                cls: "IOEthernetController".to_string(),
                chain: vec![
                    "IOEthernetController".to_string(),
                    "IONetworkController".to_string(),
                    "IOService".to_string(),
                    "IORegistryEntry".to_string(),
                    "OSObject".to_string(),
                ],
                id: top,
                planes: PLANE_IO_SERVICE,
                props: OsValue::dict(vec![
                    ("IOClass", OsValue::str("IOEthernetController")),
                    ("IOProviderClass", OsValue::str("IOService")),
                    ("IOMACAddress", OsValue::data(EN0_MAC.to_vec())),
                    ("IOBuiltin", OsValue::Bool(true)),
                ]),
                parent: Some(bus_idx),
                children: Vec::new(),
            });
            reg.nodes[bus_idx].children.push(ctl_idx);

            top += 1;
            let if_idx = reg.nodes.len();
            reg.nodes.push(RegNode {
                name: "en0".to_string(),
                cls: "IOEthernetInterface".to_string(),
                chain: vec![
                    "IOEthernetInterface".to_string(),
                    "IONetworkInterface".to_string(),
                    "IOService".to_string(),
                    "IORegistryEntry".to_string(),
                    "OSObject".to_string(),
                ],
                id: top,
                planes: PLANE_IO_SERVICE,
                props: OsValue::dict(vec![
                    ("IOClass", OsValue::str("IOEthernetInterface")),
                    ("IOProviderClass", OsValue::str("IOEthernetController")),
                    ("BSD Name", OsValue::str("en0")),
                    ("IOInterfaceNamePrefix", OsValue::str("en")),
                    ("IOInterfaceUnit", OsValue::num64(0)),
                    ("IOInterfaceType", OsValue::num64(6)),
                    ("IOBuiltin", OsValue::Bool(true)),
                    ("IOPrimaryInterface", OsValue::Bool(true)),
                    ("IOMACAddress", OsValue::data(EN0_MAC.to_vec())),
                ]),
                parent: Some(ctl_idx),
                children: Vec::new(),
            });
            reg.nodes[ctl_idx].children.push(if_idx);
        }
    }
}

fn add_smc(reg: &mut SimRegistry) {
    if reg.nodes.iter().any(|n| node_conforms(n, "AppleSMC")) {
        return;
    }
    let Some(parent) = reg.nodes.iter().position(|n| n.cls == "IOResources") else {
        return;
    };
    let id = max_entry_id(reg) + 1;
    let idx = reg.nodes.len();
    reg.nodes.push(RegNode {
        name: "AppleSMCKeysEndpoint".to_string(),
        cls: "AppleSMCKeysEndpoint".to_string(),
        chain: vec![
            "AppleSMCKeysEndpoint".to_string(),
            "AppleSMC".to_string(),
            "IOService".to_string(),
            "IORegistryEntry".to_string(),
            "OSObject".to_string(),
        ],
        id,
        planes: PLANE_IO_SERVICE,
        props: OsValue::dict(vec![
            ("IOClass", OsValue::str("AppleSMCKeysEndpoint")),
            ("IOProviderClass", OsValue::str("IOResources")),
            ("IOUserClientClass", OsValue::str("AppleSMCClient")),
        ]),
        parent: Some(parent),
        children: Vec::new(),
    });
    reg.nodes[parent].children.push(idx);
}

fn add_haptics(reg: &mut SimRegistry) {
    if reg.nodes.iter().any(|n| n.cls == "AHSFirmwareReadyNotifier") {
        return;
    }
    let Some(parent) = reg
        .nodes
        .iter()
        .position(|n| n.name == "haptics-support-interface")
    else {
        return;
    };
    let id = max_entry_id(reg) + 1;
    let idx = reg.nodes.len();
    reg.nodes.push(RegNode {
        name: "AHSFirmwareReadyNotifier".to_string(),
        cls: "AHSFirmwareReadyNotifier".to_string(),
        chain: vec![
            "AHSFirmwareReadyNotifier".to_string(),
            "IOService".to_string(),
            "IORegistryEntry".to_string(),
            "OSObject".to_string(),
        ],
        id,
        planes: PLANE_IO_SERVICE,
        props: OsValue::dict(vec![(
            "IOClass",
            OsValue::str("AHSFirmwareReadyNotifier"),
        )]),
        parent: Some(parent),
        children: Vec::new(),
    });
    reg.nodes[parent].children.push(idx);
}

fn overlay_live_battery(props: &OsValue) -> OsValue {
    let mut snap = props.clone();
    let pct = BATTERY_PERCENT.load(Ordering::Acquire).clamp(1, 100) as u64;
    let charging = BATTERY_CHARGING.load(Ordering::Acquire);
    let external = BATTERY_EXTERNAL.load(Ordering::Acquire) || charging;
    let full: u64 = 4325;
    let left: u64 = full * pct / 100;

    if let Some(d) = snap.as_dict_mut() {
        dict_set(d, "BatteryInstalled", OsValue::Bool(true));
        dict_set(d, "ExternalConnected", OsValue::Bool(external));
        dict_set(d, "AppleRawExternalConnected", OsValue::Bool(external));
        dict_set(d, "ExternalChargeCapable", OsValue::Bool(external));
        dict_set(d, "IsCharging", OsValue::Bool(charging));
        dict_set(d, "FullyCharged", OsValue::Bool(pct >= 100 && external));
        dict_set(d, "AtCriticalLevel", OsValue::Bool(pct <= 1));
        dict_set(d, "CurrentCapacity", OsValue::num64(pct));
        dict_set(d, "AppleRawCurrentCapacity", OsValue::num64(left));
        for (k, v) in d.iter_mut() {
            if k == "BatteryData" {
                if let Some(bd) = v.as_dict_mut() {
                    dict_set(bd, "AppleRawCurrentCapacity", OsValue::num64(left));
                    dict_set(bd, "StateOfCharge", OsValue::num64(pct));
                }
            }
        }
    }
    snap
}

fn node_props_snapshot(reg: &SimRegistry, idx: usize) -> OsValue {
    if reg.battery_node == Some(idx) {
        overlay_live_battery(&reg.nodes[idx].props)
    } else {
        reg.nodes[idx].props.clone()
    }
}

fn plane_bit(plane: &str) -> u64 {
    if plane == "IODeviceTree" {
        PLANE_IO_DEVICE_TREE
    } else {
        PLANE_IO_SERVICE
    }
}

fn children_in(reg: &SimRegistry, idx: usize, bit: u64) -> Vec<usize> {
    reg.nodes[idx]
        .children
        .iter()
        .copied()
        .filter(|&c| (reg.nodes[c].planes & bit) != 0)
        .collect()
}

fn name_matches(node: &RegNode, want: &str) -> bool {
    if node.name == want {
        return true;
    }
    if let Some((prefix, _)) = want.split_once('@') {
        if node.name == prefix {
            return true;
        }
    }
    if let Some(compat) = node.props.get("compatible").and_then(|v| v.as_bytes()) {
        for part in compat.split(|&b| b == 0) {
            if !part.is_empty() && part == want.as_bytes() {
                return true;
            }
        }
    }
    if let Some(nm) = node.props.get("name").and_then(|v| v.as_bytes()) {
        let mut trimmed = nm;
        while trimmed.last() == Some(&0) {
            trimmed = &trimmed[..trimmed.len() - 1];
        }
        if trimmed == want.as_bytes() {
            return true;
        }
    }
    false
}

fn entry_from_path(reg: &SimRegistry, path: &str) -> Option<usize> {
    let (plane, rest_raw) = match path.split_once(':') {
        Some((p, r)) => (p, r),
        None => ("IOService", path),
    };
    if plane == "IOPower" {
        let last = rest_raw.rsplit('/').next().unwrap_or(rest_raw);
        return reg
            .nodes
            .iter()
            .position(|n| (n.planes & PLANE_IO_SERVICE) != 0 && (n.name == last || n.cls == last));
    }
    let bit = plane_bit(plane);
    let mut cur = if bit == PLANE_IO_DEVICE_TREE {
        reg.dt_root?
    } else {
        0usize
    };
    if cur >= reg.nodes.len() {
        return None;
    }
    let rest_owned;
    let rest = if bit == PLANE_IO_DEVICE_TREE && !rest_raw.is_empty() && !rest_raw.starts_with('/') {
        // Resolve DeviceTree aliases when present (e.g. `IODeviceTree:chosen`).
        rest_owned = format!("/{rest_raw}");
        rest_owned.as_str()
    } else {
        rest_raw
    };
    for comp in rest.split('/') {
        if comp.is_empty() {
            continue;
        }
        let found = children_in(reg, cur, bit)
            .into_iter()
            .find(|&c| name_matches(&reg.nodes[c], comp) || reg.nodes[c].cls == comp)?;
        cur = found;
    }
    Some(cur)
}

fn path_of_entry(reg: &SimRegistry, idx: usize, plane: &str) -> String {
    let bit = plane_bit(plane);
    let stop = if bit == PLANE_IO_DEVICE_TREE {
        reg.dt_root
    } else {
        Some(0)
    };
    let mut comps = Vec::new();
    let mut cur = Some(idx);
    while let Some(c) = cur {
        if Some(c) == stop {
            break;
        }
        comps.push(reg.nodes[c].name.as_str());
        cur = reg.nodes[c].parent;
    }
    if comps.is_empty() {
        format!("{plane}:/")
    } else {
        comps.reverse();
        format!("{plane}:/{}", comps.join("/"))
    }
}

fn prop_dict_match(props: &OsValue, want: &OsValue) -> bool {
    let Some(entries) = want.as_dict() else {
        return false;
    };
    entries
        .iter()
        .all(|(k, v)| props.get(k).is_some_and(|have| have.os_equal(v)))
}

fn entry_matches(reg: &SimRegistry, idx: usize, m: &OsValue) -> bool {
    let node = &reg.nodes[idx];
    if let Some(v) = m.get("IOProviderClass").and_then(|x| x.as_str()) {
        if !node_conforms(node, v) {
            return false;
        }
    }
    if let Some(v) = m.get("IOClass").and_then(|x| x.as_str()) {
        if !node_conforms(node, v) {
            return false;
        }
    }
    if let Some(v) = m.get("IONameMatch") {
        let mut any = false;
        if let Some(s) = v.as_str() {
            any = name_matches(node, s);
        } else if let Some(arr) = v.as_array() {
            any = arr
                .iter()
                .any(|x| x.as_str().is_some_and(|s| name_matches(node, s)));
        }
        if !any {
            return false;
        }
    }
    let props = node_props_snapshot(reg, idx);
    if let Some(v) = m.get("IOPropertyMatch") {
        if v.as_dict().is_some() {
            if !prop_dict_match(&props, v) {
                return false;
            }
        } else if let Some(arr) = v.as_array() {
            if !arr.iter().any(|x| prop_dict_match(&props, x)) {
                return false;
            }
        }
    }
    if let Some(s) = m.get("IOPropertyExistsMatch").and_then(|x| x.as_str()) {
        if props.get(s).is_none() {
            return false;
        }
    }
    if let Some(s) = m.get("IOPathMatch").and_then(|x| x.as_str()) {
        if entry_from_path(reg, s) != Some(idx) {
            return false;
        }
    }
    if let Some(want_id) = m.get("IORegistryEntryID").and_then(|x| x.integer()) {
        if want_id != node.id {
            return false;
        }
    }
    if let Some(parent_m) = m.get("IOParentMatch") {
        let Some(p_idx) = node.parent else {
            return false;
        };
        if !entry_matches(reg, p_idx, parent_m) {
            return false;
        }
    }
    if let Some(res_key) = m.get("IOResourceMatch").and_then(|x| x.as_str()) {
        let Some(res_idx) = reg.nodes.iter().position(|n| n.cls == "IOResources") else {
            return false;
        };
        if reg.nodes[res_idx].props.get(res_key).is_none() {
            return false;
        }
    }

    const SPECIAL_KEYS: &[&str] = &[
        "IOProviderClass",
        "IOClass",
        "IONameMatch",
        "IOPropertyMatch",
        "IOPropertyExistsMatch",
        "IOPathMatch",
        "IORegistryEntryID",
        "IOParentMatch",
        "IOResourceMatch",
        "IOMatchCategory",
        "IOProbeScore",
        "IOKitDebug",
        "IOUserClientClass",
        "IOMatchedPersonality",
        "IONameMatched",
        "IOMatchedAtBoot",
        "IOServiceMatchDeferred",
    ];
    if let Some(entries) = m.as_dict() {
        for (k, v) in entries {
            if SPECIAL_KEYS.contains(&k.as_str()) {
                continue;
            }
            if k == "IOLocationMatch" {
                return false;
            }
            let prop_key = if k == "IOBSDName" {
                "BSD Name"
            } else {
                k.as_str()
            };
            if !props.get(prop_key).is_some_and(|have| have.os_equal(v)) {
                return false;
            }
        }
    }
    true
}

fn match_all(reg: &SimRegistry, m: &OsValue) -> Vec<usize> {
    (0..reg.nodes.len())
        .filter(|&i| entry_matches(reg, i, m))
        .collect()
}

/// Resolve `/dev/disk*` or `/dev/rdisk*` against `IOMedia` entries in `registry.bin`.
/// Returns `(is_raw, darwin_rdev, optional_disk_image_path)`.
pub fn resolve_disk_node(dev_name: &str) -> Option<(bool, u32, Option<PathBuf>)> {
    let (raw, base) = match dev_name.strip_prefix('r') {
        Some(rest) => (true, rest),
        None => (false, dev_name),
    };
    if !base.starts_with("disk") {
        return None;
    }
    ensure_registry_loaded();
    let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
    for n in &reg.nodes {
        let Some(bsd) = n.props.get("BSD Name").and_then(|v| v.as_str()) else {
            continue;
        };
        if bsd != base {
            continue;
        }
        let Some(major) = n.props.get("BSD Major").and_then(|v| v.integer()) else {
            continue;
        };
        let Some(minor) = n.props.get("BSD Minor").and_then(|v| v.integer()) else {
            continue;
        };
        let rdev = ((major as u32) << 24) | (minor as u32);
        let img = reg.ios_root.as_ref().and_then(|root| {
            root.parent()
                .map(|parent| parent.join("disks").join(base))
        });
        return Some((raw, rdev, img));
    }
    None
}

fn alloc_handle_port(process: &Process, handle: IoHandle) -> u32 {
    let Some(port) = process.ports.construct_send() else {
        return 0;
    };
    // Keep one kernel send ref so subsequent calls or duplicate lookups remain valid,
    // while `MOVE_SEND` in the MIG reply hands the caller its own send right.
    let mut map = handles_lock().lock().unwrap_or_else(|e| e.into_inner());
    map.insert((process.pid, port), handle);
    port
}

fn alloc_object_port(process: &Process, node: Option<usize>) -> u32 {
    match node {
        Some(idx) => alloc_handle_port(process, IoHandle::Object { node: idx }),
        None => 0,
    }
}

fn alloc_iterator_port(process: &Process, items: Vec<usize>) -> u32 {
    alloc_handle_port(process, IoHandle::Iterator { items, pos: 0 })
}

fn lookup_handle(process: &Process, port: u32) -> Option<IoHandle> {
    if port == 0 {
        return None;
    }
    {
        let map = handles_lock().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(h) = map.get(&(process.pid, port)) {
            return Some(h.clone());
        }
    }
    if port == process.io_main_port.load(Ordering::Acquire) {
        return Some(IoHandle::IoMain);
    }
    if port == process.io_registry_port.load(Ordering::Acquire) {
        return Some(IoHandle::Object { node: 0 });
    }
    if port == process.io_display_service_port.load(Ordering::Acquire) {
        ensure_registry_loaded();
        let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
        let idx = reg
            .nodes
            .iter()
            .position(|n| n.cls == "IOMobileFramebufferShim")
            .unwrap_or(0);
        return Some(IoHandle::Object { node: idx });
    }
    None
}

pub(crate) fn is_iokit_port(process: &Process, port: u32) -> bool {
    lookup_handle(process, port).is_some()
}

/// Fast-path `iokit_user_client_trap` (`-100`).
pub(crate) fn user_client_trap(
    process: &Process,
    connect_port: u32,
    index: u32,
    args: &[u64; 6],
) -> u64 {
    ensure_registry_loaded();
    let Some(IoHandle::Connect { node, .. }) = lookup_handle(process, connect_port) else {
        return K_IO_RETURN_BAD_ARGUMENT as u32 as u64;
    };
    let is_iosurface = {
        let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
        reg.nodes
            .get(node)
            .is_some_and(|n| n.cls == "IOSurfaceRoot" || node_conforms(n, "IOCoreSurfaceRoot"))
    };
    if is_iosurface {
        return crate::iosurface::table().trap(process, index, args);
    }
    K_IO_RETURN_UNSUPPORTED as u32 as u64
}

// ---- HidEvent wire structures (`IOHIDEventCreateWithBytes`) ----

#[repr(C, packed)]
#[derive(Clone, Copy, Default)]
struct HidEventHeader {
    timestamp: u64,
    sender: u64,
    options: u32,
    attribute_length: u32,
    event_count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct HidDigitizerEventData {
    size: u32,
    event_type: u32,
    options: u32,
    depth: u8,
    reserved: [u8; 3],
    x: f64,
    y: f64,
    z: f64,
    transducer_index: u32,
    transducer_type: u32,
    identity: u32,
    event_mask: u32,
    child_event_mask: u32,
    button_mask: u32,
    tip_pressure: f64,
    barrel_pressure: f64,
    twist: f64,
    orientation_type: u32,
    pad: u32,
    quality: f64,
    density: f64,
    irregularity: f64,
    major_radius: f64,
    minor_radius: f64,
    accuracy: f64,
    generation: u32,
    will_update_mask: u32,
    did_update_mask: u32,
    pad2: u32,
}

#[repr(C, packed)]
#[derive(Clone, Copy, Default)]
struct HidDigitizerElement {
    h: HidEventHeader,
    e: HidDigitizerEventData,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct HidKeyboardEventData {
    size: u32,
    event_type: u32,
    options: u32,
    depth: u8,
    reserved: [u8; 3],
    usage_page: u16,
    usage: u16,
    down: u32,
    flags: u32,
    press_count: u32,
}

#[repr(C, packed)]
#[derive(Clone, Copy, Default)]
struct HidKeyboardElement {
    h: HidEventHeader,
    e: HidKeyboardEventData,
}

const _: [(); 28] = [(); std::mem::size_of::<HidEventHeader>()];
const _: [(); 160] = [(); std::mem::size_of::<HidDigitizerEventData>()];
const _: [(); 188] = [(); std::mem::size_of::<HidDigitizerElement>()];
const _: [(); 32] = [(); std::mem::size_of::<HidKeyboardEventData>()];
const _: [(); 60] = [(); std::mem::size_of::<HidKeyboardElement>()];

fn ensure_hid_service_locked<'a>(
    hid: &'a mut HidRuntime,
    reg: &SimRegistry,
    node: usize,
) -> &'a mut HidServiceBinding {
    if let Some(pos) = hid.services.iter().position(|s| s.node == node) {
        return &mut hid.services[pos];
    }
    let props = &reg.nodes[node].props;
    let usage_page = props
        .get("PrimaryUsagePage")
        .and_then(|v| v.integer())
        .unwrap_or(0) as u32;
    let usage = props
        .get("PrimaryUsage")
        .and_then(|v| v.integer())
        .unwrap_or(0) as u32;
    hid.services.push(HidServiceBinding {
        node,
        usage_page,
        usage,
        shared_fd: -1,
        host_queue: std::ptr::null_mut(),
        guest_mappings: HashMap::new(),
        owner_pid: 0,
        notify_port: 0,
        input_time_ns: 0,
    });
    hid.services.last_mut().unwrap()
}

fn hid_enqueue_bytes(svc: &mut HidServiceBinding, data: &[u8]) {
    if svc.host_queue.is_null() || svc.notify_port == 0 || svc.owner_pid == 0 {
        return;
    }
    let size = data.len() as u32;
    let entry = size.saturating_add(4);
    unsafe {
        let head_atom = &*(svc.host_queue.add(1) as *const AtomicU32);
        let tail_atom = &*(svc.host_queue.add(2) as *const AtomicU32);
        let head = head_atom.load(Ordering::Acquire);
        let tail = tail_atom.load(Ordering::Acquire);
        let entries_base = svc.host_queue.add(3) as *mut u8;

        let new_tail = if tail >= head {
            if tail + entry <= HID_QUEUE_SIZE {
                std::ptr::copy_nonoverlapping(
                    size.to_le_bytes().as_ptr(),
                    entries_base.add(tail as usize),
                    4,
                );
                std::ptr::copy_nonoverlapping(
                    data.as_ptr(),
                    entries_base.add(tail as usize + 4),
                    data.len(),
                );
                tail + entry
            } else if head > entry {
                std::ptr::copy_nonoverlapping(size.to_le_bytes().as_ptr(), entries_base, 4);
                if HID_QUEUE_SIZE - tail >= 4 {
                    std::ptr::copy_nonoverlapping(
                        size.to_le_bytes().as_ptr(),
                        entries_base.add(tail as usize),
                        4,
                    );
                }
                std::ptr::copy_nonoverlapping(data.as_ptr(), entries_base.add(4), data.len());
                entry
            } else {
                return;
            }
        } else if head - tail > entry {
            std::ptr::copy_nonoverlapping(
                size.to_le_bytes().as_ptr(),
                entries_base.add(tail as usize),
                4,
            );
            std::ptr::copy_nonoverlapping(
                data.as_ptr(),
                entries_base.add(tail as usize + 4),
                data.len(),
            );
            tail + entry
        } else {
            return;
        };

        tail_atom.store(new_tail, Ordering::Release);
        if tail == head_atom.load(Ordering::Acquire) {
            // Queue transitioned empty -> non-empty: deliver a 24-byte Mach notification
            // to `backboardd`'s `IOSharedDataQueue` notification receive port!
            let mut msg = vec![0u8; 24];
            msg[0..4].copy_from_slice(&0x1100u32.to_le_bytes()); // MOVE_SEND local
            msg[4..8].copy_from_slice(&24u32.to_le_bytes());
            msg[12..16].copy_from_slice(&svc.notify_port.to_le_bytes());
            let _ = crate::mach_hub::MachHub::global().send_kernel_notification(
                svc.owner_pid,
                svc.notify_port,
                msg,
            );
        }
    }
}

/// Inject a multi-touch contact (`finger` 0..4, `phase` 0=Down, 1=Move, 2=Up, 3=Cancel,
/// `x`/`y` normalized `0.0..=1.0`, `time_ns` host monotonic ns or `0`).
pub fn inject_hid_touch(finger: u32, phase: u32, x: f32, y: f32, time_ns: u64) {
    if finger >= 5 || phase > 3 {
        return;
    }
    ensure_registry_loaded();
    let sender_id = {
        let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
        let mut hid = hid_lock().lock().unwrap_or_else(|e| e.into_inner());
        let Some(svc_idx) = hid
            .services
            .iter()
            .position(|s| s.usage_page == USAGE_PAGE_DIGITIZER && s.usage == USAGE_TOUCH_SCREEN)
        else {
            return;
        };
        let node_id = reg
            .nodes
            .get(hid.services[svc_idx].node)
            .map(|n| n.id)
            .unwrap_or(0x1_0000_0108);

        let f_idx = finger as usize;
        // Synthesize lift/cancel if duplicate Down, or ignore orphan Move/Up.
        if phase == 0 && hid.fingers[f_idx].down {
            hid.fingers[f_idx].down = false;
        } else if phase != 0 && !hid.fingers[f_idx].down {
            return;
        }

        let cx = x.clamp(0.0, 1.0);
        let cy = y.clamp(0.0, 1.0);
        hid.fingers[f_idx].x = cx;
        hid.fingers[f_idx].y = cy;
        hid.fingers[f_idx].down = phase < 2;

        const K_RANGE: u32 = 1;
        const K_TOUCH: u32 = 2;
        const K_POSITION: u32 = 4;
        const K_CANCEL: u32 = 1 << 7;
        const K_FROM_EDGE_TIP: u32 = 1 << 11;
        const K_OPT_ABSOLUTE: u32 = 1;
        const K_OPT_RANGE: u32 = 1 << 16;
        const K_OPT_TOUCH: u32 = 1 << 17;
        const K_OPT_DISPLAY_INTEGRATED: u32 = 1 << 19;
        const K_DIGITIZER: u32 = 11;
        const K_HAND: u32 = 3;
        const K_FINGER: u32 = 2;

        let pw = PANEL_WIDTH.load(Ordering::Acquire).max(1) as f32;
        let ph = PANEL_HEIGHT.load(Ordering::Acquire).max(1) as f32;
        let ppi = PANEL_PPI.load(Ordering::Acquire).max(227) as f32;
        // 2.5 mm rim threshold so bottom-edge Home swipe & top-right Control Center swipe
        // reliably set `kIOHIDDigitizerEventFromEdgeTip` across HarmonyOS curved/bezel screens!
        let rim_x = (2.5 / 25.4) * ppi / pw;
        let rim_y = (2.5 / 25.4) * ppi / ph;
        if phase == 0 {
            hid.fingers[f_idx].from_edge =
                cx < rim_x || cx > 1.0 - rim_x || cy < rim_y || cy > 1.0 - rim_y;
        }
        let mut change = if phase == 1 {
            K_POSITION
        } else {
            K_RANGE | K_TOUCH
        };
        if phase == 3 {
            change |= K_CANCEL;
        }
        if hid.fingers[f_idx].from_edge {
            change |= K_FROM_EDGE_TIP;
        }
        let any_down = hid.fingers.iter().any(|g| g.down);
        let ts = mach_time_of(&mut hid.services[svc_idx].input_time_ns, time_ns);

        let mut elements = [HidDigitizerElement::default(); 6];
        let head_opts = K_OPT_ABSOLUTE | if any_down { K_OPT_RANGE | K_OPT_TOUCH } else { 0 };
        let head = HidEventHeader {
            timestamp: ts,
            sender: node_id,
            options: head_opts,
            attribute_length: 0,
            event_count: 0,
        };
        let mut hand = HidDigitizerEventData {
            size: std::mem::size_of::<HidDigitizerEventData>() as u32,
            event_type: K_DIGITIZER,
            options: head_opts | K_OPT_DISPLAY_INTEGRATED,
            x: cx as f64,
            y: cy as f64,
            transducer_type: K_HAND,
            event_mask: change & !K_FROM_EDGE_TIP,
            ..Default::default()
        };

        let mut count = 1usize;
        for k in 0..5usize {
            let g = hid.fingers[k];
            let changed = k == f_idx;
            if !g.down && !changed {
                continue;
            }
            let e_opts = K_OPT_ABSOLUTE | if g.down { K_OPT_RANGE | K_OPT_TOUCH } else { 0 };
            let e_mask = if changed { change } else { 0 };
            let finger_ev = HidDigitizerEventData {
                size: std::mem::size_of::<HidDigitizerEventData>() as u32,
                event_type: K_DIGITIZER,
                options: e_opts,
                depth: 1,
                x: g.x as f64,
                y: g.y as f64,
                transducer_index: (k + 1) as u32,
                transducer_type: K_FINGER,
                identity: (k + 2) as u32,
                event_mask: e_mask,
                orientation_type: 2,
                quality: 1.0,
                density: 1.0,
                irregularity: 1.0,
                major_radius: 5.0,
                minor_radius: 5.0,
                ..Default::default()
            };
            hand.child_event_mask |= e_mask;
            elements[count].h = HidEventHeader {
                options: e_opts,
                ..head
            };
            elements[count].e = finger_ev;
            count += 1;
        }
        elements[0].h = head;
        elements[0].e = hand;
        for elem in elements.iter_mut().take(count) {
            elem.h.event_count = count as u32;
        }

        let byte_len = count * std::mem::size_of::<HidDigitizerElement>();
        let raw_bytes =
            unsafe { std::slice::from_raw_parts(elements.as_ptr().cast::<u8>(), byte_len) };
        hid_enqueue_bytes(&mut hid.services[svc_idx], raw_bytes);
        node_id
    };
    let _ = sender_id;
}

/// Inject a hardware button event (e.g. `usage_page=0x0C, usage=0x40` for Home,
/// `0x30` for Lock/Power, `0xE9`/`0xEA` for Volume Up/Down).
pub fn inject_hid_button(usage_page: u32, usage: u32, down: bool, time_ns: u64) {
    ensure_registry_loaded();
    let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
    let mut hid = hid_lock().lock().unwrap_or_else(|e| e.into_inner());
    if usage_page == USAGE_PAGE_TELEPHONY && usage == USAGE_RINGER {
        RINGER_ON.store(down, Ordering::Release);
    }
    let target_pair = if usage_page == USAGE_PAGE_TELEPHONY && usage == USAGE_RINGER {
        (USAGE_PAGE_TELEPHONY, USAGE_TELEPHONY_PHONE)
    } else {
        (USAGE_PAGE_CONSUMER, USAGE_CONSUMER_CONTROL)
    };
    let Some(svc_idx) = hid
        .services
        .iter()
        .position(|s| (s.usage_page, s.usage) == target_pair)
    else {
        return;
    };
    let node_id = reg
        .nodes
        .get(hid.services[svc_idx].node)
        .map(|n| n.id)
        .unwrap_or(0x1_0000_0109);
    let ts = mach_time_of(&mut hid.services[svc_idx].input_time_ns, time_ns);
    let elem = HidKeyboardElement {
        h: HidEventHeader {
            timestamp: ts,
            sender: node_id,
            options: 1,
            attribute_length: 0,
            event_count: 1,
        },
        e: HidKeyboardEventData {
            size: std::mem::size_of::<HidKeyboardEventData>() as u32,
            event_type: 3, // kIOHIDEventTypeKeyboard
            options: 1,
            depth: 0,
            reserved: [0; 3],
            usage_page: usage_page as u16,
            usage: usage as u16,
            down: u32::from(down),
            flags: 0,
            press_count: 1,
        },
    };
    let raw_bytes = unsafe {
        std::slice::from_raw_parts(
            (&elem as *const HidKeyboardElement).cast::<u8>(),
            std::mem::size_of::<HidKeyboardElement>(),
        )
    };
    hid_enqueue_bytes(&mut hid.services[svc_idx], raw_bytes);
}

// ---- MIG Request & Reply Wire Helpers ----

#[inline]
fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

#[inline]
fn read_u64(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

struct ParsedMigRequest<'a> {
    id: u32,
    remote: u32,
    local: u32,
    ports: [u32; 8],
    nports: usize,
    ool_addr: u64,
    ool_size: u32,
    has_ool: bool,
    data: &'a [u8],
}

impl<'a> ParsedMigRequest<'a> {
    fn parse(raw: &'a [u8]) -> Option<Self> {
        if raw.len() < 24 {
            return None;
        }
        let bits = read_u32(raw, 0)?;
        let remote = read_u32(raw, 8)?;
        let local = read_u32(raw, 12)?;
        let id = read_u32(raw, 20)?;
        let mut pos = 24usize;
        let mut ports = [0u32; 8];
        let mut nports = 0usize;
        let mut ool_addr = 0u64;
        let mut ool_size = 0u32;
        let mut has_ool = false;

        if (bits & 0x8000_0000) != 0 {
            let count = read_u32(raw, pos)? as usize;
            pos += 4;
            if count > 64 {
                return None;
            }
            for _ in 0..count {
                if pos + 12 > raw.len() {
                    return None;
                }
                let dtype = raw[pos + 11];
                if dtype == 0 {
                    // MACH_MSG_PORT_DESCRIPTOR (12 bytes)
                    if nports < ports.len() {
                        ports[nports] = read_u32(raw, pos)?;
                        nports += 1;
                    }
                    pos += 12;
                } else {
                    // OOL / OOL_PORTS / GUARDED_PORT (16 bytes)
                    if pos + 16 > raw.len() {
                        return None;
                    }
                    if dtype == 1 && !has_ool {
                        ool_addr = read_u64(raw, pos)?;
                        ool_size = read_u32(raw, pos + 12)?;
                        has_ool = true;
                    }
                    pos += 16;
                }
            }
        }
        let data = if raw.len() >= pos + 8 {
            &raw[pos + 8..]
        } else {
            &raw[raw.len()..]
        };
        Some(Self {
            id,
            remote,
            local,
            ports,
            nports,
            ool_addr,
            ool_size,
            has_ool,
            data,
        })
    }
}

struct InlineReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> InlineReader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn u32(&mut self) -> Option<u32> {
        let v = read_u32(self.buf, self.pos)?;
        self.pos += 4;
        Some(v)
    }

    fn u64(&mut self) -> Option<u64> {
        let v = read_u64(self.buf, self.pos)?;
        self.pos += 8;
        Some(v)
    }

    fn cstr(&mut self) -> Option<String> {
        let _offset = self.u32()?;
        let n = self.u32()? as usize;
        let padded = (n.checked_add(3)?) & !3;
        let slice = self.buf.get(self.pos..self.pos.checked_add(n)?)?;
        self.pos = self.pos.checked_add(padded)?;
        let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        Some(String::from_utf8_lossy(&slice[..end]).into_owned())
    }

    fn inband(&mut self) -> Option<Vec<u8>> {
        let n = self.u32()? as usize;
        let padded = (n.checked_add(3)?) & !3;
        let slice = self.buf.get(self.pos..self.pos.checked_add(n)?)?;
        self.pos = self.pos.checked_add(padded)?;
        Some(slice.to_vec())
    }

    fn scalars(&mut self) -> Option<Vec<u64>> {
        let n = self.u32()? as usize;
        if n > 64 {
            return None;
        }
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.u64()?);
        }
        Some(out)
    }

    fn interest(&mut self, wide: bool) -> Option<(String, [u64; 8])> {
        let offset = self.u32()?;
        let size = self.u32()? as usize;
        if offset != 0 || size == 0 {
            return None;
        }
        let padded = (size.checked_add(3)?) & !3;
        let slice = self.buf.get(self.pos..self.pos.checked_add(size)?)?;
        if slice.last() != Some(&0) {
            return None;
        }
        self.pos = self.pos.checked_add(padded)?;
        let kind = String::from_utf8_lossy(&slice[..size - 1]).into_owned();
        let count = self.u32()? as usize;
        if count > 8 {
            return None;
        }
        let mut refs = [0u64; 8];
        for slot in refs.iter_mut().take(count) {
            *slot = if wide {
                self.u64()?
            } else {
                self.u32()? as u64
            };
        }
        Some((kind, refs))
    }
}

struct ReplySpec {
    ret: i32,
    ports: Vec<u32>,
    port_disposition: u32,
    has_ool: bool,
    ool_bytes: Vec<u8>,
    payload: Vec<u8>,
}

impl Default for ReplySpec {
    fn default() -> Self {
        Self {
            ret: K_IO_RETURN_SUCCESS,
            ports: Vec::new(),
            port_disposition: 17, // MACH_MSG_TYPE_MOVE_SEND
            has_ool: false,
            ool_bytes: Vec::new(),
            payload: Vec::new(),
        }
    }
}

impl ReplySpec {
    fn push_u32(&mut self, v: u32) {
        self.payload.extend_from_slice(&v.to_le_bytes());
    }

    fn push_u64(&mut self, v: u64) {
        self.payload.extend_from_slice(&v.to_le_bytes());
    }

    fn pad4(&mut self) {
        while (self.payload.len() & 3) != 0 {
            self.payload.push(0);
        }
    }

    fn push_cstr(&mut self, s: &str) {
        let bytes = s.as_bytes();
        let n = bytes.len() + 1;
        self.push_u32(0);
        self.push_u32(n as u32);
        self.payload.extend_from_slice(bytes);
        self.payload.push(0);
        self.pad4();
    }

    fn push_inband(&mut self, bytes: &[u8]) {
        self.push_u32(bytes.len() as u32);
        self.payload.extend_from_slice(bytes);
        self.pad4();
    }

    fn set_ool(&mut self, bytes: Vec<u8>) {
        self.has_ool = true;
        self.ool_bytes = bytes;
    }

    fn encode(self, process: &Process, id: u32, local_reply_port: u32, trailer_len: usize) -> Result<Vec<u8>, u32> {
        let complex = self.ret == 0 && (!self.ports.is_empty() || self.has_ool);
        let mut out = Vec::with_capacity(128 + self.payload.len() + trailer_len);
        let bits: u32 = (18u32 << 8) | if complex { 0x8000_0000 } else { 0 };
        out.extend_from_slice(&bits.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // patched below
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&local_reply_port.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(id + 100).to_le_bytes());

        if !complex {
            out.extend_from_slice(&NDR);
            out.extend_from_slice(&(self.ret as u32).to_le_bytes());
            out.extend_from_slice(&self.payload);
        } else {
            let desc_count = self.ports.len() as u32 + u32::from(self.has_ool);
            out.extend_from_slice(&desc_count.to_le_bytes());
            for port_name in self.ports {
                out.extend_from_slice(&port_name.to_le_bytes());
                out.extend_from_slice(&0u32.to_le_bytes());
                let desc_bits = self.port_disposition << 16;
                out.extend_from_slice(&desc_bits.to_le_bytes());
            }
            if self.has_ool {
                let ool_len = self.ool_bytes.len() as u32;
                let mut guest_addr = 0u64;
                if ool_len > 0 {
                    let Some(vm_map) = process.vm_map else {
                        return Err(MachMsgReturn::RcvInvalidData.code());
                    };
                    let Some(write_cb) = process.copy_out else {
                        return Err(MachMsgReturn::RcvInvalidData.code());
                    };
                    let rounded = ((ool_len as u64) + 0x3fff) & !0x3fff;
                    let kr = unsafe {
                        vm_map(
                            process.host_context,
                            &mut guest_addr,
                            rounded,
                            ARM64_PAGE_MASK,
                            1, // VM_FLAGS_ANYWHERE
                            3, // PROT_READ | PROT_WRITE
                        )
                    };
                    if kr != KernReturn::Success.code() || guest_addr == 0 {
                        return Err(MachMsgReturn::RcvInvalidData.code());
                    }
                    if unsafe {
                        write_cb(
                            process.host_context,
                            guest_addr,
                            self.ool_bytes.as_ptr(),
                            self.ool_bytes.len(),
                        )
                    } != 0
                    {
                        if let Some(dealloc) = process.vm_deallocate {
                            unsafe {
                                let _ = dealloc(process.host_context, guest_addr, rounded);
                            }
                        }
                        return Err(MachMsgReturn::RcvInvalidData.code());
                    }
                }
                let mut d = [0u8; 16];
                d[0..8].copy_from_slice(&guest_addr.to_le_bytes());
                d[8] = 1; // deallocate = true (receiver owns VM copy)
                d[9] = 0; // physical/virtual copy
                d[11] = 1; // MACH_MSG_OOL_DESCRIPTOR
                d[12..16].copy_from_slice(&ool_len.to_le_bytes());
                out.extend_from_slice(&d);
            }
            if !self.payload.is_empty() {
                out.extend_from_slice(&NDR);
                out.extend_from_slice(&self.payload);
            }
        }

        let msg_size = out.len() as u32;
        out[4..8].copy_from_slice(&msg_size.to_le_bytes());

        // Append requested Mach receive trailer (`format 0`, kernel sender `{0, 1}`).
        let t_len = trailer_len.max(8);
        let base = out.len();
        out.resize(base + t_len, 0);
        out[base + 4..base + 8].copy_from_slice(&(t_len as u32).to_le_bytes());
        if t_len >= 20 {
            out[base + 16..base + 20].copy_from_slice(&1u32.to_le_bytes());
        }
        if t_len >= 60 && local_reply_port != 0 {
            if let Ok(ctx) = process.ports.get_context(local_reply_port) {
                out[base + 52..base + 60].copy_from_slice(&ctx.to_le_bytes());
            }
        }
        Ok(out)
    }
}

fn requested_trailer_len(options: u64) -> usize {
    match (options >> 24) & 0xff {
        0 => 8,
        1 => 12,
        2 => 20,
        3 => 52,
        4 => 60,
        5..=7 => 68,
        _ => 8,
    }
}

fn prop_raw_bytes(v: &OsValue) -> Option<Vec<u8>> {
    match v {
        OsValue::Data(b) => Some(b.clone()),
        OsValue::String(s) => {
            let mut b = s.as_bytes().to_vec();
            b.push(0);
            Some(b)
        }
        OsValue::Number { bits, raw } => {
            if *bits <= 32 {
                Some((*raw as u32).to_le_bytes().to_vec())
            } else {
                Some(raw.to_le_bytes().to_vec())
            }
        }
        OsValue::Bool(flag) => {
            if *flag {
                Some(b"Yes\0".to_vec())
            } else {
                Some(b"No\0".to_vec())
            }
        }
        _ => None,
    }
}

fn accepting_user_client(cls: &str) -> bool {
    matches!(
        cls,
        "AppleMobileFileIntegrity"
            | "IOKitDiagnostics"
            | "AppleSEPManager"
            | "AppleKeyStore"
            | "IOPMrootDomain"
            | "IOMobileFramebufferShim"
            | "IOHIDSystem"
            | "IONetworkStack"
    )
}

fn handle_home_button_method(
    process: &Process,
    connect_port: u32,
    selector: u32,
    scalars: &[u64],
    inband: &[u8],
) -> i32 {
    const HOME_REPORT_DESC: [u8; 25] = [
        0x05, 0x0c, 0x09, 0x01, 0xa1, 0x01, 0x09, 0x40, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95,
        0x01, 0x81, 0x02, 0x75, 0x07, 0x95, 0x01, 0x81, 0x01, 0xc0,
    ];
    match selector {
        0 => {
            let Ok(props) = parse_os_prop(inband) else {
                return K_IO_RETURN_BAD_ARGUMENT;
            };
            let Some(OsValue::Data(desc)) = props.get("ReportDescriptor") else {
                return K_IO_RETURN_UNSUPPORTED;
            };
            if desc.as_slice() != HOME_REPORT_DESC {
                return K_IO_RETURN_UNSUPPORTED;
            }
            let mut map = handles_lock().lock().unwrap_or_else(|e| e.into_inner());
            if let Some(IoHandle::Connect { home_button, .. }) =
                map.get_mut(&(process.pid, connect_port))
            {
                *home_button = true;
            }
            0
        }
        1 => {
            let mut map = handles_lock().lock().unwrap_or_else(|e| e.into_inner());
            if let Some(IoHandle::Connect { home_button, .. }) =
                map.get_mut(&(process.pid, connect_port))
            {
                *home_button = false;
            }
            0
        }
        2 => {
            let is_hb = {
                let map = handles_lock().lock().unwrap_or_else(|e| e.into_inner());
                matches!(
                    map.get(&(process.pid, connect_port)),
                    Some(IoHandle::Connect {
                        home_button: true,
                        ..
                    })
                )
            };
            if !is_hb {
                return K_IO_RETURN_NO_DEVICE;
            }
            if inband.len() != 1 || scalars.len() != 1 {
                return K_IO_RETURN_BAD_ARGUMENT;
            }
            inject_hid_button(
                USAGE_PAGE_CONSUMER,
                0x40,
                (inband[0] & 1) != 0,
                scalars[0],
            );
            0
        }
        4 => {
            let is_hb = {
                let map = handles_lock().lock().unwrap_or_else(|e| e.into_inner());
                matches!(
                    map.get(&(process.pid, connect_port)),
                    Some(IoHandle::Connect {
                        home_button: true,
                        ..
                    })
                )
            };
            if is_hb {
                0
            } else {
                K_IO_RETURN_NO_DEVICE
            }
        }
        _ => K_IO_RETURN_UNSUPPORTED,
    }
}

fn present_iosurface_swap(swap_id: u32, surface_id: u32) {
    if surface_id == 0 {
        return;
    }
    FRONT_SURFACE_ID.store(surface_id, Ordering::Release);
    let raw_cb = PRESENT_CALLBACK.load(Ordering::Acquire);
    if raw_cb == 0 {
        return;
    }
    let cb: PresentSurfaceCallback = unsafe { std::mem::transmute(raw_cb) };
    let _ = crate::iosurface::table().with_surface_pixels(surface_id, |props, pixels| {
        static LOGGED_SWAPS: AtomicU32 = AtomicU32::new(0);
        let n = LOGGED_SWAPS.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= 5 {
            eprintln!(
                "[iokit-sim] IOMobileFramebuffer SwapEnd #{n}: swap_id={swap_id} surface_id={surface_id} {}x{} bpr={} fmt=0x{:x}",
                props.width, props.height, props.bytes_per_row, props.pixel_format
            );
        }
        cb(
            swap_id,
            surface_id,
            props.width as u32,
            props.height as u32,
            props.bytes_per_row as u32,
            props.pixel_format,
            pixels.as_ptr(),
            pixels.len(),
        );
    });
}

fn serve_iokit_request(
    process: &Process,
    handle: IoHandle,
    rq: &ParsedMigRequest<'_>,
) -> Option<ReplySpec> {
    ensure_registry_loaded();
    let mut rd = InlineReader::new(rq.data);
    let mut out = ReplySpec::default();
    let node_opt = match handle {
        IoHandle::Object { node } => Some(node),
        IoHandle::IoMain => Some(0),
        _ => None,
    };

    match rq.id {
        2877 => {
            // io_server_version
            out.push_u64(0x0000_0000_1348_0000);
            Some(out)
        }
        2830 => {
            // io_object_get_retain_count
            out.push_u32(1);
            Some(out)
        }
        2800 => {
            // io_object_get_class
            match handle {
                IoHandle::Iterator { .. } => out.push_cstr("IOUserIterator"),
                IoHandle::Connect { .. } => out.push_cstr("IOUserClient"),
                IoHandle::Object { .. } | IoHandle::IoMain if node_opt.is_some() => {
                    let idx = match handle {
                        IoHandle::Object { node } => node,
                        _ => 0,
                    };
                    let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
                    if let Some(n) = reg.nodes.get(idx) {
                        out.push_cstr(&n.cls);
                    } else {
                        out.ret = K_IO_RETURN_BAD_ARGUMENT;
                    }
                }
                _ => out.ret = K_IO_RETURN_BAD_ARGUMENT,
            }
            Some(out)
        }
        2801 => {
            // io_object_conforms_to
            let cls = rd.cstr()?;
            let ok = if let Some(idx) = node_opt {
                let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
                reg.nodes.get(idx).is_some_and(|n| node_conforms(n, &cls))
            } else {
                false
            };
            out.push_u32(u32::from(ok));
            Some(out)
        }
        2860 => {
            // io_object_get_superclass
            let cls = rd.cstr()?;
            let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
            let mut sup = None;
            for nd in &reg.nodes {
                for w in nd.chain.windows(2) {
                    if w[0] == cls {
                        sup = Some(w[1].clone());
                        break;
                    }
                }
                if sup.is_some() {
                    break;
                }
            }
            if let Some(s) = sup {
                out.push_cstr(&s);
            } else {
                out.ret = K_IO_RETURN_NOT_FOUND;
            }
            Some(out)
        }
        2861 => {
            // io_object_get_bundle_identifier
            let _cls = rd.cstr()?;
            out.push_cstr("com.apple.kernel.iokit");
            Some(out)
        }
        2802 => {
            // io_iterator_next
            let mut next_node = None;
            {
                let mut map = handles_lock().lock().unwrap_or_else(|e| e.into_inner());
                if let Some(IoHandle::Iterator { items, pos }) =
                    map.get_mut(&(process.pid, rq.remote))
                {
                    if *pos < items.len() {
                        next_node = Some(items[*pos]);
                        *pos += 1;
                    }
                }
            }
            out.ports.push(alloc_object_port(process, next_node));
            Some(out)
        }
        2803 => {
            // io_iterator_reset
            let mut map = handles_lock().lock().unwrap_or_else(|e| e.into_inner());
            if let Some(IoHandle::Iterator { pos, .. }) = map.get_mut(&(process.pid, rq.remote)) {
                *pos = 0;
            }
            Some(out)
        }
        2834 => {
            // io_iterator_is_valid
            out.push_u32(1);
            Some(out)
        }
        2844 | 2882 | 2858 => {
            // io_service_match_property_table(_bin, _ool)
            let Some(idx) = node_opt else {
                out.ret = K_IO_RETURN_BAD_ARGUMENT;
                return Some(out);
            };
            let raw_match = if rq.id == 2844 {
                rd.cstr()?.into_bytes()
            } else if rq.id == 2882 {
                rd.inband()?
            } else {
                if !rq.has_ool || rq.ool_addr == 0 || rq.ool_size > 1_048_576 {
                    out.ret = K_IO_RETURN_BAD_ARGUMENT;
                    return Some(out);
                }
                let read_cb = process.copy_in?;
                let mut b = vec![0u8; rq.ool_size as usize];
                if unsafe {
                    read_cb(
                        process.host_context,
                        rq.ool_addr,
                        b.as_mut_ptr(),
                        b.len(),
                    )
                } != 0
                {
                    out.ret = K_IO_RETURN_BAD_ARGUMENT;
                    return Some(out);
                }
                b
            };
            let Ok(m) = parse_os_prop(&raw_match) else {
                out.ret = K_IO_RETURN_BAD_ARGUMENT;
                return Some(out);
            };
            let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
            let matched = reg.nodes.get(idx).is_some() && entry_matches(&reg, idx, &m);
            out.push_u32(u32::from(matched));
            Some(out)
        }
        2873 | 2804 | 2880 | 2881 | 2874 | 2857 => {
            // io_service_get_matching_service(s)(_bin, _ool)
            let raw_match = if rq.id == 2873 || rq.id == 2804 {
                rd.cstr()?.into_bytes()
            } else if rq.id == 2880 || rq.id == 2881 {
                rd.inband()?
            } else {
                if !rq.has_ool || rq.ool_addr == 0 || rq.ool_size > 1_048_576 {
                    out.ret = K_IO_RETURN_BAD_ARGUMENT;
                    return Some(out);
                }
                let read_cb = process.copy_in?;
                let mut b = vec![0u8; rq.ool_size as usize];
                if unsafe {
                    read_cb(
                        process.host_context,
                        rq.ool_addr,
                        b.as_mut_ptr(),
                        b.len(),
                    )
                } != 0
                {
                    out.ret = K_IO_RETURN_BAD_ARGUMENT;
                    return Some(out);
                }
                b
            };
            let Ok(m) = parse_os_prop(&raw_match) else {
                out.ret = K_IO_RETURN_BAD_ARGUMENT;
                return Some(out);
            };
            let found = {
                let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
                match_all(&reg, &m)
            };
            if matches!(rq.id, 2873 | 2880 | 2874) {
                out.ports
                    .push(alloc_object_port(process, found.first().copied()));
                if rq.id == 2874 {
                    out.push_u32(0); // result
                }
            } else {
                out.ports.push(alloc_iterator_port(process, found));
                if rq.id == 2857 {
                    out.push_u32(0); // result
                }
            }
            Some(out)
        }
        2883 | 2884 | 2849 | 2868 | 2859 | 2870 => {
            // io_service_add_notification(_bin, _64, _ool)
            let notif_type = rd.cstr()?;
            let raw_match = if rq.id == 2849 || rq.id == 2868 {
                rd.cstr()?.into_bytes()
            } else if rq.id == 2883 || rq.id == 2884 {
                rd.inband()?
            } else {
                if rq.has_ool && rq.ool_addr != 0 && rq.ool_size <= 1_048_576 {
                    let read_cb = process.copy_in?;
                    let mut b = vec![0u8; rq.ool_size as usize];
                    if unsafe {
                        read_cb(
                            process.host_context,
                            rq.ool_addr,
                            b.as_mut_ptr(),
                            b.len(),
                        )
                    } == 0
                    {
                        b
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                }
            };
            let found = if matches!(
                notif_type.as_str(),
                "IOServiceFirstPublish"
                    | "IOServicePublish"
                    | "IOServiceFirstMatch"
                    | "IOServiceMatched"
            ) {
                if let Ok(m) = parse_os_prop(&raw_match) {
                    let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
                    match_all(&reg, &m)
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            out.ports.push(alloc_iterator_port(process, found));
            if matches!(rq.id, 2859 | 2870) {
                out.push_u32(0);
            }
            Some(out)
        }
        2850 | 2869 => {
            // io_service_add_interest_notification(_64)
            if rq.nports != 1 || rd.interest(rq.id == 2869).is_none() {
                out.ret = K_IO_RETURN_BAD_ARGUMENT;
                return Some(out);
            }
            out.ports.push(alloc_iterator_port(process, Vec::new()));
            Some(out)
        }
        2809 | 2886 => {
            // io_registry_entry_from_path(_ool)
            let path = if rq.id == 2809 {
                rd.cstr()?
            } else {
                let inline = rd.cstr().unwrap_or_default();
                if !inline.is_empty() {
                    inline
                } else if rq.has_ool && rq.ool_addr != 0 && rq.ool_size <= 65536 {
                    let read_cb = process.copy_in?;
                    let mut b = vec![0u8; rq.ool_size as usize];
                    if unsafe {
                        read_cb(
                            process.host_context,
                            rq.ool_addr,
                            b.as_mut_ptr(),
                            b.len(),
                        )
                    } != 0
                    {
                        out.ret = K_IO_RETURN_BAD_ARGUMENT;
                        return Some(out);
                    }
                    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
                    String::from_utf8_lossy(&b[..end]).into_owned()
                } else {
                    String::new()
                }
            };
            let found = {
                let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
                entry_from_path(&reg, &path)
            };
            out.ports.push(alloc_object_port(process, found));
            if rq.id == 2886 {
                out.push_u32(0);
            }
            Some(out)
        }
        2827 => {
            // io_registry_get_root_entry
            out.ports.push(alloc_object_port(process, Some(0)));
            Some(out)
        }
        2887 => {
            // io_device_tree_entry_exists_with_name
            let nm = rd.cstr()?;
            let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
            let exists = reg
                .nodes
                .iter()
                .any(|n| (n.planes & PLANE_IO_DEVICE_TREE) != 0 && n.name == nm);
            out.push_u32(u32::from(exists));
            Some(out)
        }
        2810 | 2843 => {
            // io_registry_entry_get_name(_in_plane)
            let Some(idx) = node_opt else {
                out.ret = K_IO_RETURN_BAD_ARGUMENT;
                return Some(out);
            };
            let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
            if let Some(n) = reg.nodes.get(idx) {
                out.push_cstr(&n.name);
            } else {
                out.ret = K_IO_RETURN_BAD_ARGUMENT;
            }
            Some(out)
        }
        2854 => {
            // io_registry_entry_get_location_in_plane
            let Some(idx) = node_opt else {
                out.ret = K_IO_RETURN_BAD_ARGUMENT;
                return Some(out);
            };
            let plane = rd.cstr()?;
            let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
            let Some(parent) = reg.nodes.get(idx).and_then(|n| n.parent) else {
                out.ret = K_IO_RETURN_NOT_FOUND;
                return Some(out);
            };
            let sibs = children_in(&reg, parent, plane_bit(&plane));
            let pos = sibs.iter().position(|&s| s == idx).unwrap_or(0);
            out.push_cstr(&format!("{}", pos + 1));
            Some(out)
        }
        2826 | 2885 => {
            // io_registry_entry_get_path(_ool)
            let Some(idx) = node_opt else {
                out.ret = K_IO_RETURN_BAD_ARGUMENT;
                return Some(out);
            };
            let plane = rd.cstr()?;
            let p = {
                let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
                if idx >= reg.nodes.len() {
                    out.ret = K_IO_RETURN_BAD_ARGUMENT;
                    return Some(out);
                }
                path_of_entry(&reg, idx, &plane)
            };
            if rq.id == 2885 {
                let mut bytes = p.into_bytes();
                bytes.push(0);
                out.push_cstr("");
                out.set_ool(bytes);
            } else {
                out.push_cstr(&p);
            }
            Some(out)
        }
        2829 => {
            // io_registry_entry_in_plane
            let plane = rd.cstr()?;
            let in_p = if let Some(idx) = node_opt {
                let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
                reg.nodes
                    .get(idx)
                    .is_some_and(|n| (n.planes & plane_bit(&plane)) != 0)
            } else {
                false
            };
            out.push_u32(u32::from(in_p));
            Some(out)
        }
        2871 => {
            // io_registry_entry_get_registry_entry_id
            let entry_id = if let Some(idx) = node_opt {
                let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
                reg.nodes.get(idx).map(|n| n.id).unwrap_or(0)
            } else {
                0
            };
            out.push_u64(entry_id);
            Some(out)
        }
        2813 | 2814 | 2833 | 2806 => {
            // child/parent/entry/registry create_iterator
            let plane = rd.cstr()?;
            let bit = plane_bit(&plane);
            let items = {
                let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
                let mut res = Vec::new();
                if rq.id == 2813 {
                    if let Some(idx) = node_opt {
                        if idx < reg.nodes.len() {
                            res = children_in(&reg, idx, bit);
                        }
                    }
                } else if rq.id == 2814 {
                    if let Some(idx) = node_opt {
                        if let Some(p) = reg.nodes.get(idx).and_then(|n| n.parent) {
                            res.push(p);
                        }
                    }
                } else {
                    let options = rd.u32().unwrap_or(0);
                    let start_opt = if rq.id == 2806 {
                        if bit == PLANE_IO_DEVICE_TREE {
                            reg.dt_root
                        } else {
                            Some(0)
                        }
                    } else {
                        node_opt
                    };
                    if let Some(start) = start_opt {
                        if start < reg.nodes.len() {
                            let mut queue = std::collections::VecDeque::from(children_in(
                                &reg, start, bit,
                            ));
                            while let Some(c) = queue.pop_front() {
                                res.push(c);
                                if (options & 1) != 0 {
                                    for k in children_in(&reg, c, bit) {
                                        queue.push_back(k);
                                    }
                                }
                            }
                        }
                    }
                }
                res
            };
            out.ports.push(alloc_iterator_port(process, items));
            Some(out)
        }
        2812 => {
            // io_registry_entry_get_property_bytes
            let Some(idx) = node_opt else {
                out.ret = K_IO_RETURN_BAD_ARGUMENT;
                return Some(out);
            };
            let nm = rd.cstr()?;
            let cap = rd.u32()? as usize;
            let prop_opt = {
                let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
                if idx >= reg.nodes.len() {
                    out.ret = K_IO_RETURN_BAD_ARGUMENT;
                    return Some(out);
                }
                let snap = node_props_snapshot(&reg, idx);
                snap.get(&nm).cloned()
            };
            let Some(val) = prop_opt else {
                out.ret = K_IO_RETURN_NO_RESOURCES;
                return Some(out);
            };
            let Some(bytes) = prop_raw_bytes(&val) else {
                out.ret = K_IO_RETURN_BAD_ARGUMENT;
                return Some(out);
            };
            if bytes.len() > cap {
                out.ret = K_IO_RETURN_IPC_ERROR;
                return Some(out);
            }
            out.push_inband(&bytes);
            Some(out)
        }
        2805 | 2879 | 2889 | 2855 => {
            // get_property (XML/bin/bin_buf/recursively)
            let Some(idx) = node_opt else {
                out.ret = K_IO_RETURN_BAD_ARGUMENT;
                return Some(out);
            };
            let (_plane, nm, options) = if rq.id == 2805 {
                (String::new(), rd.cstr()?, 0u32)
            } else {
                (rd.cstr()?, rd.cstr()?, rd.u32()?)
            };
            let found_val = {
                let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
                if idx >= reg.nodes.len() {
                    out.ret = K_IO_RETURN_BAD_ARGUMENT;
                    return Some(out);
                }
                let mut cur = Some(idx);
                let mut got = None;
                while let Some(c) = cur {
                    let snap = node_props_snapshot(&reg, c);
                    if let Some(v) = snap.get(&nm) {
                        got = Some(v.clone());
                        break;
                    }
                    cur = if (options & 2) != 0 {
                        reg.nodes[c].parent
                    } else {
                        None
                    };
                }
                got
            };
            let Some(val) = found_val else {
                out.ret = K_IO_RETURN_NOT_FOUND;
                return Some(out);
            };
            let bytes = if rq.id == 2805 || rq.id == 2855 {
                let mut x = serialize_os_xml(&val).into_bytes();
                x.push(0);
                x
            } else {
                serialize_os_binary(&val)
            };
            if rq.id == 2889 {
                let buf = rd.u64()?;
                let bufsize = rd.u64()? as usize;
                if buf != 0 && bufsize >= bytes.len() {
                    let write_cb = process.copy_out?;
                    if unsafe {
                        write_cb(process.host_context, buf, bytes.as_ptr(), bytes.len())
                    } != 0
                    {
                        out.ret = K_IO_RETURN_IPC_ERROR;
                        return Some(out);
                    }
                    out.set_ool(Vec::new());
                    out.push_u64(bytes.len() as u64);
                    out.push_u32(0);
                    return Some(out);
                }
                let len = bytes.len() as u32;
                out.set_ool(bytes);
                out.push_u64(0);
                out.push_u32(len);
                return Some(out);
            }
            let len = bytes.len() as u32;
            out.set_ool(bytes);
            out.push_u32(len);
            Some(out)
        }
        2811 | 2878 | 2888 => {
            // get_properties (XML / _bin / _bin_buf)
            let Some(idx) = node_opt else {
                out.ret = K_IO_RETURN_BAD_ARGUMENT;
                return Some(out);
            };
            let all = {
                let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
                if idx >= reg.nodes.len() {
                    out.ret = K_IO_RETURN_BAD_ARGUMENT;
                    return Some(out);
                }
                let snap = node_props_snapshot(&reg, idx);
                if snap.as_dict().is_some() {
                    snap
                } else {
                    OsValue::Dict(Vec::new())
                }
            };
            let bytes = if rq.id == 2811 {
                let mut x = serialize_os_xml(&all).into_bytes();
                x.push(0);
                x
            } else {
                serialize_os_binary(&all)
            };
            if rq.id == 2888 {
                let buf = rd.u64()?;
                let bufsize = rd.u64()? as usize;
                if buf != 0 && bufsize >= bytes.len() {
                    let write_cb = process.copy_out?;
                    if unsafe {
                        write_cb(process.host_context, buf, bytes.as_ptr(), bytes.len())
                    } != 0
                    {
                        out.ret = K_IO_RETURN_IPC_ERROR;
                        return Some(out);
                    }
                    out.set_ool(Vec::new());
                    out.push_u64(bytes.len() as u64);
                    out.push_u32(0);
                    return Some(out);
                }
                let len = bytes.len() as u32;
                out.set_ool(bytes);
                out.push_u64(0);
                out.push_u32(len);
                return Some(out);
            }
            let len = bytes.len() as u32;
            out.set_ool(bytes);
            out.push_u32(len);
            Some(out)
        }
        2862 => {
            // io_service_open_extended(owningTask, connect_type, ndr, properties)
            let Some(idx) = node_opt else {
                out.ret = K_IO_RETURN_BAD_ARGUMENT;
                return Some(out);
            };
            let connect_type = rd.u32()?;
            let (is_hid_event, is_motion) = {
                let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
                let Some(n) = reg.nodes.get(idx) else {
                    out.ret = K_IO_RETURN_BAD_ARGUMENT;
                    return Some(out);
                };
                let is_ev = node_conforms(n, "IOHIDEventService");
                let page = n
                    .props
                    .get("PrimaryUsagePage")
                    .and_then(|v| v.integer())
                    .unwrap_or(0) as u32;
                let usage = n
                    .props
                    .get("PrimaryUsage")
                    .and_then(|v| v.integer())
                    .unwrap_or(0) as u32;
                (
                    is_ev,
                    page == USAGE_PAGE_APPLE_VENDOR_MOTION && usage == USAGE_DEVICE_MOTION,
                )
            };
            if is_hid_event {
                if connect_type == HID_FAST_PATH_CLIENT_TYPE {
                    if !is_motion {
                        out.ret = K_IO_RETURN_UNSUPPORTED;
                        return Some(out);
                    }
                } else if connect_type != HID_EVENT_SERVICE_CLIENT_TYPE {
                    out.ret = K_IO_RETURN_UNSUPPORTED;
                    return Some(out);
                } else {
                    let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
                    let mut hid = hid_lock().lock().unwrap_or_else(|e| e.into_inner());
                    let _ = ensure_hid_service_locked(&mut hid, &reg, idx);
                }
            }
            let conn_port = alloc_handle_port(
                process,
                IoHandle::Connect {
                    node: idx,
                    connect_type,
                    home_button: false,
                    report_queue_addr: 0,
                    fast_path_addr: 0,
                },
            );
            {
                let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
                if let Some(n) = reg.nodes.get(idx) {
                    super::xpc::console_line(
                        process,
                        format_args!(
                            "SimIOServiceOpen: pid={} cls={} name={} type=0x{connect_type:x} -> port=0x{conn_port:x}",
                            process.pid, n.cls, n.name
                        ),
                    );
                }
            }
            out.ports.push(conn_port);
            out.push_u32(0); // result = KERN_SUCCESS
            Some(out)
        }
        2863 => {
            // io_connect_map_memory_into_task(memory_type, task, address, size, flags)
            let IoHandle::Connect {
                node,
                connect_type,
                home_button,
                mut report_queue_addr,
                mut fast_path_addr,
            } = handle
            else {
                out.ret = K_IO_RETURN_UNSUPPORTED;
                return Some(out);
            };
            let mtype = rd.u32()?;
            let (conforms_hid_sys, conforms_hid_ev) = {
                let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
                let Some(n) = reg.nodes.get(node) else {
                    out.ret = K_IO_RETURN_BAD_ARGUMENT;
                    return Some(out);
                };
                (
                    node_conforms(n, "IOHIDSystem"),
                    node_conforms(n, "IOHIDEventService"),
                )
            };

            if connect_type == HID_FAST_PATH_CLIENT_TYPE {
                if mtype != 0 {
                    out.ret = K_IO_RETURN_UNSUPPORTED;
                    return Some(out);
                }
                if fast_path_addr == 0 {
                    let Some(vm_map) = process.vm_map else {
                        out.ret = K_IO_RETURN_NO_MEMORY;
                        return Some(out);
                    };
                    let mut addr = 0u64;
                    let kr = unsafe {
                        vm_map(
                            process.host_context,
                            &mut addr,
                            HID_QUEUE_BYTES,
                            ARM64_PAGE_MASK,
                            1,
                            3,
                        )
                    };
                    if kr != 0 || addr == 0 {
                        out.ret = K_IO_RETURN_NO_MEMORY;
                        return Some(out);
                    }
                    fast_path_addr = addr;
                    let mut map = handles_lock().lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(IoHandle::Connect {
                        fast_path_addr: fp,
                        ..
                    }) = map.get_mut(&(process.pid, rq.remote))
                    {
                        *fp = addr;
                    }
                }
                out.push_u64(fast_path_addr);
                out.push_u64(HID_QUEUE_BYTES);
                return Some(out);
            }

            if conforms_hid_sys {
                // Shared `EvGlobals` 64 KiB page for WindowServer `IOHIDCreateSharedMemory`.
                let mut hid = hid_lock().lock().unwrap_or_else(|e| e.into_inner());
                if let Some(&existing) = hid.hid_sys_mappings.get(&process.pid) {
                    out.push_u64(existing);
                    out.push_u64(HID_QUEUE_BYTES);
                    return Some(out);
                }
                if hid.hid_sys_fd < 0 {
                    if let Some(fd) = create_shared_fd(HID_QUEUE_BYTES) {
                        hid.hid_sys_fd = fd;
                    }
                }
                let addr = if hid.hid_sys_fd >= 0 {
                    if let Some(map_file) = process.map_file {
                        let mut a = 0u64;
                        let kr = unsafe {
                            map_file(
                                process.host_context,
                                &mut a,
                                HID_QUEUE_BYTES,
                                hid.hid_sys_fd as u32,
                                0,
                                3, // PROT_RW
                                1, // MAP_SHARED
                            )
                        };
                        if kr == 0 {
                            a
                        } else {
                            0
                        }
                    } else {
                        0
                    }
                } else {
                    0
                };
                let final_addr = if addr != 0 {
                    addr
                } else if let Some(vm_map) = process.vm_map {
                    let mut a = 0u64;
                    let kr = unsafe {
                        vm_map(
                            process.host_context,
                            &mut a,
                            HID_QUEUE_BYTES,
                            ARM64_PAGE_MASK,
                            1,
                            3,
                        )
                    };
                    if kr == 0 {
                        a
                    } else {
                        0
                    }
                } else {
                    0
                };
                if final_addr == 0 {
                    out.ret = K_IO_RETURN_NO_MEMORY;
                    return Some(out);
                }
                hid.hid_sys_mappings.insert(process.pid, final_addr);
                out.push_u64(final_addr);
                out.push_u64(HID_QUEUE_BYTES);
                return Some(out);
            }

            if mtype != 0 {
                out.ret = K_IO_RETURN_UNSUPPORTED;
                return Some(out);
            }

            if home_button {
                if report_queue_addr == 0 {
                    let Some(vm_map) = process.vm_map else {
                        out.ret = K_IO_RETURN_NO_MEMORY;
                        return Some(out);
                    };
                    let mut addr = 0u64;
                    let kr = unsafe {
                        vm_map(
                            process.host_context,
                            &mut addr,
                            HID_QUEUE_BYTES,
                            ARM64_PAGE_MASK,
                            1,
                            3,
                        )
                    };
                    if kr != 0 || addr == 0 {
                        out.ret = K_IO_RETURN_NO_MEMORY;
                        return Some(out);
                    }
                    if let Some(write_cb) = process.copy_out {
                        unsafe {
                            let _ = write_cb(
                                process.host_context,
                                addr,
                                HID_QUEUE_SIZE.to_le_bytes().as_ptr(),
                                4,
                            );
                        }
                    }
                    report_queue_addr = addr;
                    let mut map = handles_lock().lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(IoHandle::Connect {
                        report_queue_addr: rq_a,
                        ..
                    }) = map.get_mut(&(process.pid, rq.remote))
                    {
                        *rq_a = addr;
                    }
                }
                out.push_u64(report_queue_addr);
                out.push_u64(HID_QUEUE_BYTES);
                return Some(out);
            }

            if !conforms_hid_ev {
                out.ret = K_IO_RETURN_UNSUPPORTED;
                return Some(out);
            }

            // Map `IOSharedDataQueue` (`MAP_SHARED`) into both host and `backboardd`!
            let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
            let mut hid = hid_lock().lock().unwrap_or_else(|e| e.into_inner());
            let svc = ensure_hid_service_locked(&mut hid, &reg, node);
            if let Some(&existing) = svc.guest_mappings.get(&process.pid) {
                out.push_u64(existing);
                out.push_u64(HID_QUEUE_BYTES);
                return Some(out);
            }
            if svc.shared_fd < 0 {
                let Some(fd) = create_shared_fd(HID_QUEUE_BYTES) else {
                    out.ret = K_IO_RETURN_NO_MEMORY;
                    return Some(out);
                };
                let Some(host_ptr) = (unsafe { host_mmap_shared_rw(fd, HID_QUEUE_BYTES as usize) })
                else {
                    #[cfg(unix)]
                    unsafe {
                        extern "C" {
                            fn close(fd: i32) -> i32;
                        }
                        let _ = close(fd);
                    }
                    out.ret = K_IO_RETURN_NO_MEMORY;
                    return Some(out);
                };
                let q_ptr = host_ptr.cast::<u32>();
                unsafe {
                    *q_ptr = HID_QUEUE_SIZE;
                }
                svc.shared_fd = fd;
                svc.host_queue = q_ptr;
            }
            let mut guest_addr = 0u64;
            if let Some(map_file) = process.map_file {
                let kr = unsafe {
                    map_file(
                        process.host_context,
                        &mut guest_addr,
                        HID_QUEUE_BYTES,
                        svc.shared_fd as u32,
                        0,
                        3, // PROT_READ | PROT_WRITE
                        1, // MAP_SHARED
                    )
                };
                if kr != 0 || guest_addr == 0 {
                    out.ret = K_IO_RETURN_NO_MEMORY;
                    return Some(out);
                }
            } else if let Some(vm_map) = process.vm_map {
                // Unit-test fallback when `map_file` callback isn't wired.
                let kr = unsafe {
                    vm_map(
                        process.host_context,
                        &mut guest_addr,
                        HID_QUEUE_BYTES,
                        ARM64_PAGE_MASK,
                        1,
                        3,
                    )
                };
                if kr != 0 || guest_addr == 0 {
                    out.ret = K_IO_RETURN_NO_MEMORY;
                    return Some(out);
                }
                if let Some(write_cb) = process.copy_out {
                    unsafe {
                        let _ = write_cb(
                            process.host_context,
                            guest_addr,
                            HID_QUEUE_SIZE.to_le_bytes().as_ptr(),
                            4,
                        );
                    }
                }
            } else {
                out.ret = K_IO_RETURN_NO_MEMORY;
                return Some(out);
            }
            svc.guest_mappings.insert(process.pid, guest_addr);
            out.push_u64(guest_addr);
            out.push_u64(HID_QUEUE_BYTES);
            Some(out)
        }
        2864 => {
            // io_connect_unmap_memory_from_task
            let mut fp_to_free = 0u64;
            {
                let mut map = handles_lock().lock().unwrap_or_else(|e| e.into_inner());
                if let Some(IoHandle::Connect { fast_path_addr, .. }) =
                    map.get_mut(&(process.pid, rq.remote))
                {
                    fp_to_free = *fast_path_addr;
                    *fast_path_addr = 0;
                }
            }
            if fp_to_free != 0 {
                if let Some(dealloc) = process.vm_deallocate {
                    unsafe {
                        let _ = dealloc(process.host_context, fp_to_free, HID_QUEUE_BYTES);
                    }
                }
            }
            Some(out)
        }
        2818 | 2867 => {
            // io_connect_set_notification_port(_64)
            if let IoHandle::Connect { node, .. } = handle {
                let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
                if reg
                    .nodes
                    .get(node)
                    .is_some_and(|n| node_conforms(n, "IOHIDEventService"))
                {
                    let mut hid = hid_lock().lock().unwrap_or_else(|e| e.into_inner());
                    let svc = ensure_hid_service_locked(&mut hid, &reg, node);
                    svc.owner_pid = process.pid;
                    svc.notify_port = if rq.nports > 0 { rq.ports[0] } else { 0 };
                }
            }
            Some(out)
        }
        2828 | 2821 | 2816 | 2832 | 2890 | 2851 => {
            // set_properties, connect_set_properties, service_close, wait_quiet, acknowledge_notification
            if rq.id == 2816 {
                let mut rq_to_free = 0u64;
                let mut fp_to_free = 0u64;
                {
                    let mut map = handles_lock().lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(IoHandle::Connect {
                        home_button,
                        report_queue_addr,
                        fast_path_addr,
                        ..
                    }) = map.get_mut(&(process.pid, rq.remote))
                    {
                        rq_to_free = *report_queue_addr;
                        fp_to_free = *fast_path_addr;
                        *report_queue_addr = 0;
                        *fast_path_addr = 0;
                        *home_button = false;
                    }
                }
                if let Some(dealloc) = process.vm_deallocate {
                    if rq_to_free != 0 {
                        unsafe {
                            let _ = dealloc(process.host_context, rq_to_free, HID_QUEUE_BYTES);
                        }
                    }
                    if fp_to_free != 0 {
                        unsafe {
                            let _ = dealloc(process.host_context, fp_to_free, HID_QUEUE_BYTES);
                        }
                    }
                }
            }
            if rq.id == 2828 || rq.id == 2821 {
                out.push_u32(0); // result
            }
            Some(out)
        }
        2831 => {
            // io_service_get_busy_state
            out.push_u32(0);
            Some(out)
        }
        2856 => {
            // io_service_get_state
            out.push_u64(0x3); // kIOServiceRegisteredState | kIOServiceMatchedState
            out.push_u32(0);
            out.push_u64(0);
            Some(out)
        }
        2820 => {
            // io_connect_add_client
            out.ret = K_IO_RETURN_BAD_ARGUMENT;
            Some(out)
        }
        2817 => {
            // io_connect_get_service
            if let IoHandle::Connect { node, .. } = handle {
                out.ports.push(alloc_object_port(process, Some(node)));
            } else {
                out.ret = K_IO_RETURN_BAD_ARGUMENT;
            }
            Some(out)
        }
        2865 | 2866 | 2872 => {
            // io_connect_method, io_connect_async_method, io_connect_method_var_output
            let IoHandle::Connect {
                node,
                connect_type,
                fast_path_addr,
                ..
            } = handle
            else {
                out.ret = K_IO_RETURN_BAD_ARGUMENT;
                return Some(out);
            };
            let is_async = rq.id == 2866;
            let is_var_output = rq.id == 2872;
            if is_async {
                let nref = rd.u32()?;
                for _ in 0..nref.min(8) {
                    let _ = rd.u64()?;
                }
            }
            let selector = rd.u32()?;
            let scalars = rd.scalars()?;
            let mut inband = rd.inband()?;
            let ool_in = rd.u64()?;
            let ool_in_size = rd.u64()?;
            if ool_in != 0 && ool_in_size != 0 && ool_in_size <= (64 << 20) {
                let read_cb = process.copy_in?;
                let mut buf = vec![0u8; ool_in_size as usize];
                if unsafe {
                    read_cb(
                        process.host_context,
                        ool_in,
                        buf.as_mut_ptr(),
                        buf.len(),
                    )
                } != 0
                {
                    out.ret = K_IO_RETURN_BAD_ARGUMENT;
                    return Some(out);
                }
                inband = buf;
            }
            let mut inband_out = rd.u32()? as usize;
            let scalar_out = (rd.u32()? as usize).min(16);
            let (ool_out_addr, ool_out_cap) = if is_var_output {
                (0u64, 0u64)
            } else {
                (rd.u64()?, rd.u64()?)
            };

            let (cls, conforms_smc, conforms_hid_ev, primary_page, primary_usage, node_id) = {
                let reg = registry_lock().read().unwrap_or_else(|e| e.into_inner());
                let Some(n) = reg.nodes.get(node) else {
                    out.ret = K_IO_RETURN_BAD_ARGUMENT;
                    return Some(out);
                };
                let page = n
                    .props
                    .get("PrimaryUsagePage")
                    .and_then(|v| v.integer())
                    .unwrap_or(0) as u32;
                let usage = n
                    .props
                    .get("PrimaryUsage")
                    .and_then(|v| v.integer())
                    .unwrap_or(0) as u32;
                (
                    n.cls.clone(),
                    node_conforms(n, "AppleSMC"),
                    node_conforms(n, "IOHIDEventService"),
                    page,
                    usage,
                    n.id,
                )
            };

            if !is_var_output && inband_out > 4096 {
                inband_out = 4096;
            }
            let mut obytes = vec![0u8; inband_out.min(4096)];
            let mut oscal = vec![0u64; scalar_out];
            let mut ool_written = 0u64;
            let mut var_ool_reply: Option<Vec<u8>> = None;

            if cls == "IOHIDResource" {
                out.ret = if is_async {
                    K_IO_RETURN_UNSUPPORTED
                } else {
                    handle_home_button_method(process, rq.remote, selector, &scalars, &inband)
                };
                if out.ret != 0 {
                    return Some(out);
                }
            } else if cls == "AppleAPFSContainer"
                && selector == 9
                && inband.len() >= 4
                && inband_out >= 2
            {
                let idx = u32::from_le_bytes(inband[0..4].try_into().unwrap()) as usize;
                const ROLES: [u16; 7] = [0x1, 0x40, 0x10, 0x8, 0xC0, 0x100, 0x140];
                if idx >= ROLES.len() {
                    out.ret = K_IO_RETURN_NOT_FOUND;
                    return Some(out);
                }
                obytes[0..2].copy_from_slice(&ROLES[idx].to_le_bytes());
            } else if connect_type == HID_FAST_PATH_CLIENT_TYPE {
                if selector > 2 {
                    out.ret = K_IO_RETURN_UNSUPPORTED;
                    return Some(out);
                }
                if selector == 2 && fast_path_addr != 0 {
                    if let Some(write_cb) = process.copy_out {
                        unsafe {
                            let zero = 0u32.to_le_bytes();
                            let _ = write_cb(process.host_context, fast_path_addr, zero.as_ptr(), 4);
                        }
                    }
                }
            } else if (cls == "IOSurfaceRoot" || cls == "IOCoreSurfaceRoot") && is_async {
                // Async surface notifications accepted silently.
            } else if cls == "IOSurfaceRoot" || cls == "IOCoreSurfaceRoot" {
                let (r, ret_scalars, mut so) =
                    crate::iosurface::table().method(process, selector, &scalars, &inband);
                if r != 0 {
                    out.ret = r;
                    return Some(out);
                }
                for (i, &val) in ret_scalars.iter().enumerate() {
                    if i < oscal.len() {
                        oscal[i] = val;
                    }
                }
                if is_var_output && so.len() > 4096 {
                    var_ool_reply = Some(so);
                    inband_out = 0;
                    obytes.clear();
                } else if ool_out_addr != 0 && ool_out_cap > 0 {
                    if (so.len() as u64) > ool_out_cap {
                        out.ret = K_IO_RETURN_BAD_ARGUMENT;
                        return Some(out);
                    }
                    if !so.is_empty() {
                        let write_cb = process.copy_out?;
                        if unsafe {
                            write_cb(process.host_context, ool_out_addr, so.as_ptr(), so.len())
                        } != 0
                        {
                            out.ret = K_IO_RETURN_BAD_ARGUMENT;
                            return Some(out);
                        }
                    }
                    ool_written = so.len() as u64;
                    inband_out = 0;
                    obytes.clear();
                } else {
                    if so.len() > inband_out {
                        so.truncate(inband_out);
                    }
                    if !so.is_empty() || matches!(selector, 0 | 4 | 13 | 34) {
                        inband_out = so.len();
                        obytes = so;
                    }
                }
            } else if cls == "IOMobileFramebufferShim" {
                let pw = PANEL_WIDTH.load(Ordering::Acquire);
                let ph = PANEL_HEIGHT.load(Ordering::Acquire);
                let ppi = PANEL_PPI.load(Ordering::Acquire).max(227);
                if selector == 8 && scalar_out >= 2 {
                    oscal[0] = pw as u64;
                    oscal[1] = ph as u64;
                } else if selector == 28 && scalar_out >= 1 {
                    oscal[0] = ppi as u64;
                } else if selector == 29 && inband_out >= 8 {
                    let w_mm = (pw as f32) * 25.4 / (ppi as f32);
                    let h_mm = (ph as f32) * 25.4 / (ppi as f32);
                    obytes[0..4].copy_from_slice(&w_mm.to_le_bytes());
                    obytes[4..8].copy_from_slice(&h_mm.to_le_bytes());
                } else if selector == 12 && !scalars.is_empty() {
                    PANEL_ON.store(scalars[0] != 0, Ordering::Release);
                } else if selector == 18 && scalar_out >= 1 {
                    oscal[0] = 1;
                } else if selector == 25 && scalar_out >= 1 {
                    oscal[0] = u64::from(PANEL_ON.load(Ordering::Acquire));
                } else if selector == 4 && scalar_out >= 1 {
                    let sid = SWAP_COUNTER
                        .fetch_add(1, Ordering::Relaxed)
                        .wrapping_add(1);
                    oscal[0] = sid as u64;
                } else if selector == 5 && inband.len() >= 0xac {
                    let swap_id = u32::from_le_bytes(inband[0x98..0x9c].try_into().unwrap());
                    let mut chosen_surface = 0u32;
                    for layer in 1..=4usize {
                        let off = 0x98 + layer * 4;
                        let sid = u32::from_le_bytes(inband[off..off + 4].try_into().unwrap());
                        if sid == 0 {
                            continue;
                        }
                        if layer > 1 {
                            let is_full = crate::iosurface::table()
                                .with_surface_pixels(sid, |props, _| {
                                    props.width >= (pw as u64) / 2
                                        && props.height >= (ph as u64) / 2
                                })
                                .unwrap_or(false);
                            if !is_full {
                                continue;
                            }
                        }
                        chosen_surface = sid;
                        break;
                    }
                    if chosen_surface != 0 {
                        present_iosurface_swap(swap_id, chosen_surface);
                    }
                }
            } else if conforms_smc {
                const SMC_BLOCK: usize = 0xa8;
                const SMC_RESULT: usize = 0x28;
                const SMC_COMMAND: usize = 0x2a;
                const SMC_GET_KEY_FROM_INDEX: u8 = 8;
                const SMC_KEY_NOT_FOUND: u8 = 0x84;
                const SMC_KEY_INDEX_RANGE_ERROR: u8 = 0xb8;
                if selector > 2 {
                    out.ret = K_IO_RETURN_UNSUPPORTED;
                    return Some(out);
                }
                if selector == 2 {
                    if inband.len() < SMC_BLOCK || inband_out < SMC_BLOCK {
                        out.ret = K_IO_RETURN_BAD_ARGUMENT;
                        return Some(out);
                    }
                    inband_out = SMC_BLOCK;
                    obytes.resize(SMC_BLOCK, 0);
                    obytes.copy_from_slice(&inband[..SMC_BLOCK]);
                    obytes[SMC_RESULT] = if inband[SMC_COMMAND] == SMC_GET_KEY_FROM_INDEX {
                        SMC_KEY_INDEX_RANGE_ERROR
                    } else {
                        SMC_KEY_NOT_FOUND
                    };
                }
            } else if cls == "AppleKeyStore" && selector == 7 && scalar_out >= 1 {
                // `aks_get_lock_state`: no passcode (2) | unlocked since boot (4).
                oscal[0] = 2 | 4;
            } else if cls == "AppleKeyStore"
                && selector == 10
                && !inband.is_empty()
                && inband.len() <= 64
            {
                // `aks_wrap_key`
                if inband_out < 8 + inband.len() {
                    out.ret = K_IO_RETURN_NO_SPACE;
                    return Some(out);
                }
                let key_cls = scalars.get(1).copied().unwrap_or(0) as u32;
                inband_out = 8 + inband.len();
                obytes.resize(inband_out, 0);
                obytes[0..4].copy_from_slice(&WRAPPED_KEY_MAGIC.to_le_bytes());
                obytes[4..8].copy_from_slice(&key_cls.to_le_bytes());
                obytes[8..].copy_from_slice(&inband);
                if scalar_out >= 1 {
                    oscal[0] = key_cls as u64;
                }
            } else if cls == "AppleKeyStore" && selector == 11 {
                // `aks_unwrap_key`
                let wanted_cls = scalars.get(1).copied().unwrap_or(0) as u32;
                if inband.len() <= 8 || inband_out < inband.len() - 8 {
                    out.ret = K_IO_RETURN_BAD_ARGUMENT;
                    return Some(out);
                }
                let magic = u32::from_le_bytes(inband[0..4].try_into().unwrap());
                let have_cls = u32::from_le_bytes(inband[4..8].try_into().unwrap());
                if magic != WRAPPED_KEY_MAGIC || have_cls != wanted_cls {
                    out.ret = K_IO_RETURN_BAD_ARGUMENT;
                    return Some(out);
                }
                inband_out = inband.len() - 8;
                obytes = inband[8..].to_vec();
            } else if cls == "IOPMrootDomain" && selector == 17 && scalar_out >= 1 {
                // `kPMRequestIdleSleepRevert` -> 1 (system awake)
                oscal[0] = 1;
            } else if conforms_hid_ev {
                if selector == 2 {
                    let elem_size = std::mem::size_of::<HidKeyboardElement>();
                    let mut match_ev = HidKeyboardEventData::default();
                    if inband.len() >= elem_size {
                        unsafe {
                            std::ptr::copy_nonoverlapping(
                                inband.as_ptr().add(std::mem::size_of::<HidEventHeader>()),
                                (&mut match_ev as *mut HidKeyboardEventData).cast::<u8>(),
                                std::mem::size_of::<HidKeyboardEventData>(),
                            );
                        }
                    }
                    if primary_page != USAGE_PAGE_TELEPHONY
                        || primary_usage != USAGE_TELEPHONY_PHONE
                        || scalars.first().copied() != Some(3)
                        || match_ev.usage_page as u32 != USAGE_PAGE_TELEPHONY
                        || match_ev.usage as u32 != USAGE_RINGER
                    {
                        out.ret = K_IO_RETURN_UNSUPPORTED;
                        return Some(out);
                    }
                    let elem = HidKeyboardElement {
                        h: HidEventHeader {
                            timestamp: monotonic_now_ns(),
                            sender: node_id,
                            options: 1,
                            attribute_length: 0,
                            event_count: 1,
                        },
                        e: HidKeyboardEventData {
                            size: std::mem::size_of::<HidKeyboardEventData>() as u32,
                            event_type: 3,
                            options: 1,
                            depth: 0,
                            reserved: [0; 3],
                            usage_page: USAGE_PAGE_TELEPHONY as u16,
                            usage: USAGE_RINGER as u16,
                            down: u32::from(RINGER_ON.load(Ordering::Acquire)),
                            flags: 0,
                            press_count: 0,
                        },
                    };
                    let raw = unsafe {
                        std::slice::from_raw_parts(
                            (&elem as *const HidKeyboardElement).cast::<u8>(),
                            elem_size,
                        )
                    };
                    if ool_out_addr != 0 && ool_out_cap > 0 {
                        if ool_out_cap < elem_size as u64 {
                            out.ret = K_IO_RETURN_BAD_ARGUMENT;
                            return Some(out);
                        }
                        let write_cb = process.copy_out?;
                        if unsafe {
                            write_cb(process.host_context, ool_out_addr, raw.as_ptr(), elem_size)
                        } != 0
                        {
                            out.ret = K_IO_RETURN_BAD_ARGUMENT;
                            return Some(out);
                        }
                        ool_written = elem_size as u64;
                        inband_out = 0;
                        obytes.clear();
                    } else {
                        if inband_out < elem_size {
                            out.ret = K_IO_RETURN_BAD_ARGUMENT;
                            return Some(out);
                        }
                        inband_out = elem_size;
                        obytes = raw.to_vec();
                    }
                } else if selector > 1 {
                    out.ret = K_IO_RETURN_UNSUPPORTED;
                    return Some(out);
                }
            } else if !accepting_user_client(&cls) {
                out.ret = K_IO_RETURN_UNSUPPORTED;
                return Some(out);
            }

            if let Some(var_bytes) = var_ool_reply {
                let var_len = var_bytes.len() as u32;
                out.set_ool(var_bytes);
                out.push_inband(&[]);
                out.push_u32(var_len); // var_outputCnt
                out.push_u32(oscal.len() as u32);
                for &s in &oscal {
                    out.push_u64(s);
                }
            } else {
                obytes.truncate(inband_out);
                out.push_inband(&obytes);
                if is_var_output {
                    out.set_ool(Vec::new());
                    out.push_u32(0); // var_outputCnt
                }
                out.push_u32(oscal.len() as u32);
                for &s in &oscal {
                    out.push_u64(s);
                }
                if !is_var_output {
                    out.push_u64(ool_written);
                }
            }
            Some(out)
        }
        2836..=2842
        | 2815
        | 2819
        | 2822..=2825
        | 2845..=2848
        | 2852
        | 2853
        | 2875
        | 2876
        | 2891 => {
            out.ret = IOReturn::Unsupported.code() as i32;
            Some(out)
        }
        _ => None,
    }
}

/// Synchronous `mach_msg2` entry point for Simulator Mode IOKit RPCs (`2800..2895`).
pub(super) fn message2(process: &Process, frame: &TrapFrame) -> Option<u32> {
    if !super::vpm_proc::is_simulator_mode() {
        return None;
    }
    let a = frame.arguments;
    let options = a[1];
    // Require SEND+RCV synchronous RPC.
    if (options & 0x3) != 0x3 {
        return None;
    }
    let id = (a[4] >> 32) as u32;
    let remote = a[3] as u32;
    if !(2800..=2899).contains(&id) && IOKitRoutine::from_raw(id).is_none() {
        return None;
    }
    let handle = lookup_handle(process, remote)?;
    let (read_cb, write_cb) = (process.copy_in?, process.copy_out?);

    let (send_addr, rcv_addr, send_size, rcv_cap) = if (options & 0x1_0000_0000) != 0 {
        // MACH64_MSG_VECTOR
        let mut v0 = [0u8; 24];
        if unsafe { read_cb(process.host_context, a[0], v0.as_mut_ptr(), 24) } != 0 {
            return Some(MachMsgReturn::SendInvalidData.code());
        }
        let data = read_u64(&v0, 0)?;
        let rcv_override = read_u64(&v0, 8)?;
        let s_sz = read_u32(&v0, 16)? as usize;
        let r_sz = read_u32(&v0, 20)? as usize;
        (
            data,
            if rcv_override != 0 { rcv_override } else { data },
            s_sz,
            r_sz,
        )
    } else {
        let hi = (a[2] >> 32) as usize;
        let lo = (a[2] & 0xffff_ffff) as usize;
        let s_sz = if (24..=16384).contains(&hi) { hi } else { lo };
        (a[0], a[0], s_sz, (a[6] as u32) as usize)
    };

    if !(24..=16384).contains(&send_size) {
        return Some(MachMsgReturn::SendInvalidData.code());
    }
    if !process.ports.has_send(remote) && !process.ports.acquire_send(remote) {
        return Some(MachMsgReturn::SendInvalidDest.code());
    }
    let local = (a[3] >> 32) as u32;
    let rcv_name = (a[5] >> 32) as u32;
    if local == 0 || (rcv_name != 0 && local != rcv_name) || !process.ports.is_reply(local) {
        return Some(MachMsgReturn::RcvInvalidName.code());
    }

    let mut req_buf = vec![0u8; send_size];
    if unsafe { read_cb(process.host_context, send_addr, req_buf.as_mut_ptr(), send_size) } != 0 {
        return Some(MachMsgReturn::SendInvalidData.code());
    }
    req_buf[4..8].copy_from_slice(&(send_size as u32).to_le_bytes());
    let Some(parsed) = ParsedMigRequest::parse(&req_buf) else {
        return Some(MachMsgReturn::SendInvalidData.code());
    };
    if parsed.id != id || parsed.remote != remote || parsed.local != local {
        return Some(MachMsgReturn::SendInvalidData.code());
    }

    let spec = serve_iokit_request(process, handle, &parsed)?;
    let trailer_len = requested_trailer_len(options);
    let reply_bytes = match spec.encode(process, id, local, trailer_len) {
        Ok(b) => b,
        Err(code) => return Some(code),
    };
    if reply_bytes.len() > rcv_cap {
        return Some(MachMsgReturn::RcvTooLarge.code());
    }
    if unsafe {
        write_cb(
            process.host_context,
            rcv_addr,
            reply_bytes.as_ptr(),
            reply_bytes.len(),
        )
    } != 0
    {
        return Some(MachMsgReturn::RcvInvalidData.code());
    }
    Some(MachMsgReturn::Success.code())
}

// ---- C-ABI Exports for Native VPM Simulator & ArkTS XComponent Bridge ----

#[no_mangle]
pub unsafe extern "C" fn hm_iokit_set_root_and_panel(
    root_ptr: *const c_char,
    root_len: usize,
    width: u32,
    height: u32,
    ppi: u32,
    refresh_hz: u32,
) {
    let root_opt = if !root_ptr.is_null() && root_len > 0 {
        let bytes = std::slice::from_raw_parts(root_ptr.cast::<u8>(), root_len);
        std::str::from_utf8(bytes).ok().map(PathBuf::from)
    } else {
        None
    };
    configure_root_and_panel(root_opt.as_deref(), width, height, ppi, refresh_hz);
}

#[no_mangle]
pub extern "C" fn hm_iokit_set_present_callback(cb: Option<PresentSurfaceCallback>) {
    set_present_callback(cb);
}

#[no_mangle]
pub extern "C" fn hm_iokit_front_surface_id() -> u32 {
    front_surface_id()
}

#[no_mangle]
pub extern "C" fn hm_iokit_hid_touch(finger: u32, phase: u32, x: f32, y: f32, time_ns: u64) {
    inject_hid_touch(finger, phase, x, y, time_ns);
}

#[no_mangle]
pub extern "C" fn hm_iokit_hid_button(usage_page: u32, usage: u32, down: bool, time_ns: u64) {
    inject_hid_button(usage_page, usage, down, time_ns);
}

#[no_mangle]
pub extern "C" fn hm_iokit_set_battery(percent: u32, charging: bool, external: bool) {
    BATTERY_ENV_LOADED.store(true, Ordering::Release);
    BATTERY_PERCENT.store(percent.clamp(1, 100), Ordering::Release);
    BATTERY_CHARGING.store(charging, Ordering::Release);
    BATTERY_EXTERNAL.store(external, Ordering::Release);
}

#[no_mangle]
pub unsafe extern "C" fn hm_iokit_resolve_disk_node(
    dev_name_ptr: *const c_char,
    out_raw: *mut bool,
    out_rdev: *mut u32,
    out_image_buf: *mut u8,
    image_buf_cap: usize,
) -> bool {
    if dev_name_ptr.is_null() {
        return false;
    }
    let Ok(name) = std::ffi::CStr::from_ptr(dev_name_ptr).to_str() else {
        return false;
    };
    let Some((raw, rdev, img_opt)) = resolve_disk_node(name) else {
        return false;
    };
    if !out_raw.is_null() {
        *out_raw = raw;
    }
    if !out_rdev.is_null() {
        *out_rdev = rdev;
    }
    if !out_image_buf.is_null() && image_buf_cap > 0 {
        *out_image_buf = 0;
        if let Some(img) = img_opt {
            let s = img.to_string_lossy();
            let b = s.as_bytes();
            if b.len() + 1 <= image_buf_cap {
                std::ptr::copy_nonoverlapping(b.as_ptr(), out_image_buf, b.len());
                *out_image_buf.add(b.len()) = 0;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_registry_publishes_core_simulator_services_and_keys() {
        let mut reg = SimRegistry::default();
        build_fallback_minimal_registry(&mut reg);
        post_process_registry(&mut reg);

        assert!(!match_all(
            &reg,
            &OsValue::dict(vec![("IOProviderClass", OsValue::str("IOMobileFramebuffer"))])
        )
        .is_empty());
        assert!(!match_all(
            &reg,
            &OsValue::dict(vec![("IOProviderClass", OsValue::str("IOCoreSurfaceRoot"))])
        )
        .is_empty());
        assert!(!match_all(
            &reg,
            &OsValue::dict(vec![("IOProviderClass", OsValue::str("AppleKeyStore"))])
        )
        .is_empty());
        assert!(!match_all(
            &reg,
            &OsValue::dict(vec![("IOProviderClass", OsValue::str("AppleSMC"))])
        )
        .is_empty());
        assert!(!match_all(
            &reg,
            &OsValue::dict(vec![("BSD Name", OsValue::str("en0"))])
        )
        .is_empty());
        assert!(entry_from_path(&reg, "IODeviceTree:/chosen").is_some());
    }
}
