//! Standalone per-app HarmoniosLite runtime and C-ABI FFI surface.
//!
//! Each standalone iOS app process initializes a single global [`LiteSession`]
//! via [`hm_lite_init_session`], wiring up an in-process Mach/XPC
//! [`BootstrapNamespace`] backed by pure-Rust [`lite_services`] daemons
//! (`cfprefsd`, `securityd`, `containermanagerd`, `lsd`, and system stubs)
//! alongside Maleoon Vulkan 1.2 [`GpuCapabilities`].

pub mod dispatch_rt;
pub mod objc_rt;
pub mod symbols;
pub mod touch_queue;

use std::ffi::{c_char, c_void, CStr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub use lite_darwin::hm_lite_dispatch_syscall;
use lite_darwin::{DarwinSyscallRouter, UlockTable, ULF_WAKE_ALL, UL_UNFAIR_LOCK};
use lite_gpu::{FrameSchedule, GpuCapabilities, MaleoonCaps, SwapchainConfig};
use symbols::{hm_lite_undefined_symbol_trap, SymbolResolver};
use touch_queue::{TouchEvent, TouchQueue};
use lite_ipc::BootstrapNamespace;
use lite_kits::{FoundationBridge, SecurityBridge};
use lite_pager::{
    dyld_cache, macho, BackgroundReclaimer, CacheIndex, HotClusterEntry, LiteDataPager,
    ReclaimConfig, SegmentMapping, SliceBackingStore, UnixMadviseAdvisor, PAGE_SIZE,
};
use lite_services::{
    BackBoardHidService, CARenderServerService, CfprefsdService, ContainerManagerService,
    KeepAliveStub, KeychainError, KeychainItem, LaunchServicesService, LogdService,
    MobileGestaltService, NotificationCenterService, PrefValue, RunningBoardService, SandboxPaths,
    SecuritydService, TimedService, SERVICES_READY_MARKER,
};

pub const HM_LITE_OK: i32 = 0;
pub const HM_LITE_ERR_INVALID_ARG: i32 = -1;
pub const HM_LITE_ERR_NOT_INIT: i32 = -2;
pub const HM_LITE_ERR_IO: i32 = -3;
pub const HM_LITE_ERR_NOT_FOUND: i32 = -4;
pub const HM_LITE_ERR_BUF_TOO_SMALL: i32 = -5;

static GLOBAL_SESSION: OnceLock<Arc<LiteSession>> = OnceLock::new();
static FALLBACK_ULOCKS: OnceLock<UlockTable> = OnceLock::new();

fn active_ulock_table() -> &'static UlockTable {
    if let Some(session) = GLOBAL_SESSION.get() {
        session.darwin.ulocks().as_ref()
    } else {
        FALLBACK_ULOCKS.get_or_init(UlockTable::new)
    }
}

/// C-ABI session configuration matching `native-shim/include/lite_runtime_shim.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HmLiteSessionConfig {
    pub bundle_id: *const c_char,
    pub app_root: *const c_char,
    pub shared_cache_path: *const c_char,
    pub ios_root_path: *const c_char,
    pub render_scale: f32,
    pub width: u32,
    pub height: u32,
    pub dpr: f32,
    pub ppi: f32,
}

/// C-ABI segment descriptor returned by [`hm_lite_prepare_macho_image`] for C++ fixed-VA `mmap`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HmLiteMachoSegment {
    pub vm_address: u64,
    pub vm_size: u64,
    pub file_offset: u64,
    pub file_size: u64,
    pub protection: u32,
    pub _pad: u32,
}

/// Prepared Mach-O image buffer (PAC-stripped, `svc #0x80` patched to `brk #0x80`, and
/// chained/legacy fixups resolved against the target slide).
pub struct HmLitePreparedMacho {
    pub bytes: Vec<u8>,
    pub segments: Vec<HmLiteMachoSegment>,
    pub entry_vm: u64,
    pub header_vm: u64,
    pub mapped_span: u64,
    pub pac_rewrites: u64,
    pub svc_patches: usize,
    pub fixup_writes: usize,
}
/// C-ABI live HUD telemetry matching `native-shim/include/lite_runtime_shim.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HmLiteHudStats {
    pub fps: f32,
    pub rss_mb: u32,
    pub mem_avail_mb: u32,
    pub swap_used_mb: u32,
    pub procs: u32,
}

/// Global standalone session state initialized once per iOS app process.
pub struct LiteSession {
    bundle_id: String,
    sandbox: SandboxPaths,
    bootstrap: BootstrapNamespace,
    cfprefsd: Arc<CfprefsdService>,
    securityd: Arc<SecuritydService>,
    darwin: DarwinSyscallRouter,
    foundation: FoundationBridge,
    security: SecurityBridge,
    pager: Mutex<LiteDataPager>,
    reclaimer: Mutex<BackgroundReclaimer>,
    hot_clusters: Mutex<Vec<HotClusterEntry>>,
    pager_backing: Mutex<Vec<u8>>,
    gpu_caps: MaleoonCaps,
    swapchain_cfg: SwapchainConfig,
    frame_schedule: FrameSchedule,
    surface_dims: Mutex<(u32, u32, f32, f32)>,
    touch_queue: TouchQueue,
    symbols: SymbolResolver,
    shared_cache: Mutex<Option<dyld_cache::CacheSet>>,
    shared_cache_base: Mutex<u64>,
}

impl LiteSession {
    /// Creates a new standalone session rooted at `data_root` for `bundle_id`,
    /// initializing the sandbox layout and registering all pure-Rust services.
    pub fn new(bundle_id: impl Into<String>, data_root: impl AsRef<Path>) -> std::io::Result<Self> {
        let bundle_id = bundle_id.into();
        let sandbox = SandboxPaths::new(data_root, &bundle_id);
        sandbox.ensure_dirs()?;

        let cfprefsd = Arc::new(CfprefsdService::new(sandbox.clone()));
        let securityd = Arc::new(SecuritydService::new(sandbox.clone()));
        let containermanager = Arc::new(ContainerManagerService::new(sandbox.clone()));
        let lsd = Arc::new(LaunchServicesService::new(sandbox.clone()));

        let bootstrap = BootstrapNamespace::new();
        bootstrap.register_service(Arc::clone(&cfprefsd) as _);
        bootstrap.register_service(Arc::clone(&securityd) as _);
        bootstrap.register_service(containermanager);
        bootstrap.register_service(lsd);

        bootstrap.register_service(Arc::new(RunningBoardService::new()));
        bootstrap.register_service(Arc::new(BackBoardHidService::new()));
        bootstrap.register_service(Arc::new(CARenderServerService::new()));
        bootstrap.register_service(Arc::new(MobileGestaltService::new()));
        bootstrap.register_service(Arc::new(NotificationCenterService::new()));
        bootstrap.register_service(Arc::new(LogdService::new()));
        bootstrap.register_service(Arc::new(TimedService::new()));

        bootstrap.register_service(Arc::new(KeepAliveStub::for_frontboard()));
        bootstrap.register_service(Arc::new(KeepAliveStub::for_uikit()));
        bootstrap.register_service(Arc::new(KeepAliveStub::for_coreservices()));

        eprintln!("{SERVICES_READY_MARKER}");

        let darwin = DarwinSyscallRouter::new(sandbox.clone());
        let foundation = FoundationBridge::with_shared_prefs(sandbox.clone(), Arc::clone(&cfprefsd));
        let security = SecurityBridge::with_shared_service(Arc::clone(&securityd));
        let pager = Mutex::new(LiteDataPager::with_default_config(CacheIndex::new()));

        Ok(Self {
            bundle_id,
            sandbox,
            bootstrap,
            cfprefsd,
            securityd,
            darwin,
            foundation,
            security,
            pager,
            reclaimer: Mutex::new(BackgroundReclaimer::new(ReclaimConfig::default())),
            hot_clusters: Mutex::new(Vec::new()),
            pager_backing: Mutex::new(Vec::new()),
            gpu_caps: GpuCapabilities::maleoon_default(),
            swapchain_cfg: SwapchainConfig::maleoon_default(),
            frame_schedule: FrameSchedule::default(),
            surface_dims: Mutex::new((1260, 2720, 3.0, 460.0)),
            touch_queue: TouchQueue::default(),
            symbols: SymbolResolver::new(),
            shared_cache: Mutex::new(None),
            shared_cache_base: Mutex::new(0),
        })
    }

    pub fn bundle_id(&self) -> &str {
        &self.bundle_id
    }

    pub fn sandbox(&self) -> &SandboxPaths {
        &self.sandbox
    }

    pub fn bootstrap(&self) -> &BootstrapNamespace {
        &self.bootstrap
    }

    pub fn gpu_caps(&self) -> &MaleoonCaps {
        &self.gpu_caps
    }

    pub fn swapchain_config(&self) -> &SwapchainConfig {
        &self.swapchain_cfg
    }

    pub fn darwin(&self) -> &DarwinSyscallRouter {
        &self.darwin
    }

    pub fn foundation(&self) -> &FoundationBridge {
        &self.foundation
    }

    pub fn security(&self) -> &SecurityBridge {
        &self.security
    }

    pub fn pager(&self) -> &Mutex<LiteDataPager> {
        &self.pager
    }

    /// Configures the hot cluster descriptors and optional backing bytes used by
    /// [`hm_lite_prefault_hot_clusters`].
    pub fn configure_hot_clusters(&self, clusters: Vec<HotClusterEntry>, backing: Vec<u8>) {
        *self.hot_clusters.lock().unwrap() = clusters;
        *self.pager_backing.lock().unwrap() = backing;
    }

    /// Pre-faults up to `count` configured hot clusters in a single batched pass.
    pub fn prefault_hot_clusters(&self, count: usize) -> usize {
        if count == 0 {
            return 0;
        }
        let clusters = self.hot_clusters.lock().unwrap();
        if clusters.is_empty() {
            return 0;
        }
        let limit = count.min(clusters.len());
        let backing = self.pager_backing.lock().unwrap();
        let store = SliceBackingStore::new(&backing);
        let mut pager = self.pager.lock().unwrap();
        pager.prefault_hot_clusters(&clusters[..limit], &store)
    }

    /// Loads and validates `hot_clusters_<bundleId>.bin` (`HMLHC001`) if present.
    pub fn try_load_hot_clusters_file(&self, path: &Path) -> Result<usize, String> {
        let bytes = std::fs::read(path)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        if bytes.len() < 24 || &bytes[0..8] != b"HMLHC001" {
            return Err("invalid HMLHC001 header".to_string());
        }
        let version = u16::from_le_bytes([bytes[8], bytes[9]]);
        if version != 1 {
            return Err(format!("unsupported HMLHC001 version {version}"));
        }
        let record_count = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
        let expected_checksum = u64::from_le_bytes([
            bytes[16], bytes[17], bytes[18], bytes[19], bytes[20], bytes[21], bytes[22], bytes[23],
        ]);
        let payload = &bytes[24..];
        let expected_len = record_count
            .checked_mul(10)
            .ok_or_else(|| "HMLHC001 record_count overflow".to_string())?;
        if payload.len() != expected_len {
            return Err("HMLHC001 payload length mismatch".to_string());
        }
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for &b in payload {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        if hash != expected_checksum {
            return Err("HMLHC001 checksum mismatch".to_string());
        }
        let mut entries = Vec::with_capacity(record_count);
        for chunk in payload.chunks_exact(10) {
            entries.push(HotClusterEntry {
                mapping_idx: u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]),
                start_page: u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]),
                page_count: u16::from_le_bytes([chunk[8], chunk[9]]),
            });
        }
        let count = entries.len();
        *self.hot_clusters.lock().unwrap() = entries;
        Ok(count)
    }

    /// Runs adaptive clean-page reclaim (`MADV_DONTNEED`) when entering background.
    pub fn on_background(&self) -> usize {
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut pager = self.pager.lock().unwrap();
        let mut reclaimer = self.reclaimer.lock().unwrap();
        let mut advisor = UnixMadviseAdvisor;
        reclaimer
            .sweep(&mut pager, now_secs, &mut advisor)
            .map(|r| r.pages_reclaimed)
            .unwrap_or(0)
    }

    /// Parses an ARM64 Mach-O guest binary, applies PAC stripping (`pacstrip`), rewrites
    /// `svc #0x80` → `brk #0x80` for userspace syscall routing, resolves rebase/bind fixups,
    /// registers segments in [`LiteDataPager`], and returns a [`HmLitePreparedMacho`] ready
    /// for fixed-VA `mmap` in C++.
    pub fn prepare_guest_macho(&self, path: &Path, slide: i64) -> Result<HmLitePreparedMacho, String> {
        let mut bytes = std::fs::read(path)
            .map_err(|e| format!("failed to read Mach-O {}: {e}", path.display()))?;
        let image = macho::parse(&bytes)?;
        if image.architecture != "arm64" {
            return Err(format!("unsupported Mach-O arch: {}", image.architecture));
        }

        let pac_report = macho::pacstrip::strip_macho_code(&mut bytes)?;
        let svc_patches = macho::pacstrip::patch_svc_0x80_to_brk(&mut bytes)?;

        let mut fixup_writes = 0usize;
        if let Ok(plan) = macho::fixups::parse(&bytes, &image) {
            let text_base = image
                .segments
                .iter()
                .find(|s| s.name == "__TEXT")
                .map(|s| s.vm_address)
                .unwrap_or(0);
            let target_base = (text_base as i64).saturating_add(slide) as u64;
            let trap_addr = hm_lite_undefined_symbol_trap as *const () as usize as u64;
            let bindings = self.symbols.resolve_imports(&plan.imports, trap_addr);
            if let Ok(writes) = plan.resolve(target_base, &bindings, |target, _storage, _auth| Ok(target)) {
                let slice_off = image.slice_offset;
                for (offset, val) in writes {
                    let pos = slice_off.saturating_add(offset as usize);
                    if pos + 8 <= bytes.len() {
                        bytes[pos..pos + 8].copy_from_slice(&val.to_le_bytes());
                        fixup_writes += 1;
                    }
                }
            }
        }

        let mut pager = self.pager.lock().unwrap();
        let mut segments = Vec::new();
        let mut header_vm = 0u64;
        for seg in &image.segments {
            if seg.vm_size == 0 || seg.name == "__PAGEZERO" {
                continue;
            }
            if seg.name == "__TEXT" {
                header_vm = (seg.vm_address as i64).saturating_add(slide) as u64;
            }
            let vm_addr = (seg.vm_address as i64).saturating_add(slide) as u64;
            let file_off = image.slice_offset as u64 + seg.file_offset;
            let is_rebased = (seg.protection & 2) != 0;
            let mapping = SegmentMapping::new(
                vm_addr,
                seg.vm_size,
                file_off,
                seg.protection,
                is_rebased,
                seg.name.clone(),
            );
            let _ = pager.insert_mapping(mapping);
            segments.push(HmLiteMachoSegment {
                vm_address: vm_addr,
                vm_size: seg.vm_size,
                file_offset: file_off,
                file_size: seg.file_size,
                protection: seg.protection,
                _pad: 0,
            });
        }
        let entry_vm = image
            .entry_vm_address
            .map(|e| (e as i64).saturating_add(slide) as u64)
            .unwrap_or(0);

        Ok(HmLitePreparedMacho {
            bytes,
            segments,
            entry_vm,
            header_vm,
            mapped_span: image.mapped_vm_span,
            pac_rewrites: pac_report.total_rewritten(),
            svc_patches,
            fixup_writes,
        })
    }

    /// Parses an ARM64 Mach-O guest binary, registers its non-zero segments in [`LiteDataPager`],
    /// and returns `(entry_vm_address, mapped_vm_span, segment_count)`.
    pub fn load_guest_macho(&self, path: &Path) -> Result<(u64, u64, usize), String> {
        let prepared = self.prepare_guest_macho(path, 0)?;
        Ok((prepared.entry_vm, prepared.mapped_span, prepared.segments.len()))
    }

    /// Ensures all `CacheFile` mappings of `cache` are mapped read-only via `MAP_PRIVATE`
    /// (on Unix/OHOS targets) with fallback slide offsets if `preferred_base` is occupied.
    pub fn ensure_shared_cache_mapped(&self, cache: &dyld_cache::CacheSet) -> Result<u64, String> {
        if self.shared_cache.lock().unwrap().is_some() {
            return Ok(*self.shared_cache_base.lock().unwrap());
        }

        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            const SLIDES: [u64; 4] = [0, 0x1000_0000, 0x2000_0000, 0x4000_0000];
            let mut last_err = String::from("shared cache has no mappings");
            for slide in SLIDES {
                let candidate_base = cache.preferred_base.wrapping_add(slide);
                let mut mapped_ranges: Vec<(*mut c_void, usize)> = Vec::new();
                let mut failed = false;

                'files: for cf in &cache.files {
                    let file = match std::fs::File::open(&cf.path) {
                        Ok(f) => f,
                        Err(e) => {
                            last_err = format!("open {}: {e}", cf.path.display());
                            failed = true;
                            break 'files;
                        }
                    };
                    let fd = file.as_raw_fd();
                    for m in &cf.mappings {
                        if m.size == 0 {
                            continue;
                        }
                        let target_va = m.address.wrapping_add(slide) as *mut c_void;
                        match unsafe {
                            lite_pager::unix_mm::mmap_file_private(
                                target_va,
                                m.size as usize,
                                1, // PROT_READ
                                fd,
                                m.file_offset as i64,
                                true,
                            )
                        } {
                            Ok(ptr) => mapped_ranges.push((ptr, m.size as usize)),
                            Err(errno) => {
                                last_err = format!("mmap failed at {:#x} errno={errno}", m.address.wrapping_add(slide));
                                failed = true;
                                break 'files;
                            }
                        }
                    }
                }

                if !failed {
                    let total_bytes: u64 = mapped_ranges.iter().map(|&(_, sz)| sz as u64).sum();
                    eprintln!(
                        "[HarmoniosLite] mapped dyld_shared_cache base={:#x} slide={:#x} regions={} bytes={}",
                        candidate_base,
                        slide,
                        mapped_ranges.len(),
                        total_bytes
                    );
                    return Ok(candidate_base);
                }

                for (ptr, len) in mapped_ranges {
                    unsafe {
                        let _ = lite_pager::unix_mm::munmap_range(ptr, len);
                    }
                }
            }
            Err(last_err)
        }

        #[cfg(not(unix))]
        {
            Ok(cache.preferred_base)
        }
    }

    /// Opens a split `dyld_shared_cache` set, maps it into memory (on Unix/OHOS), registers
    /// its mappings in [`LiteDataPager`], indexes export-trie symbols into [`SymbolResolver`],
    /// and returns `(dyld_entry_address, mapped_base, mapping_count)`.
    pub fn load_shared_cache(&self, path: &Path) -> Result<(u64, u64, usize), String> {
        let cache = dyld_cache::read(path)?;
        let mapped_base = self.ensure_shared_cache_mapped(&cache)?;
        let slide = mapped_base.wrapping_sub(cache.preferred_base);

        let mut registered = 0usize;
        {
            let mut pager = self.pager.lock().unwrap();
            for file in &cache.files {
                for (idx, m) in file.mappings.iter().enumerate() {
                    if m.size == 0 {
                        continue;
                    }
                    let is_rebased = (m.protection & 2) != 0;
                    let mapping = SegmentMapping::new(
                        m.address.wrapping_add(slide),
                        m.size,
                        m.file_offset,
                        m.protection,
                        is_rebased,
                        format!("dyld_cache_{idx}"),
                    );
                    if pager.insert_mapping(mapping).is_ok() {
                        registered += 1;
                    }
                }
            }
        }

        *self.shared_cache.lock().unwrap() = Some(cache.clone());
        *self.shared_cache_base.lock().unwrap() = mapped_base;

        let indexed = self.symbols.index_shared_cache(&cache, mapped_base).unwrap_or(0);
        eprintln!(
            "[HarmoniosLite] shared cache ready: mapped_base={:#x} mappings={} indexed_symbols={}",
            mapped_base, registered, indexed
        );

        Ok((
            cache.dyld_entry_address.wrapping_add(slide),
            mapped_base,
            registered,
        ))
    }

    pub fn symbols(&self) -> &SymbolResolver {
        &self.symbols
    }

    /// Handles a guest `SIGSEGV`/`SIGBUS` page fault at `fault_addr` using [`LiteDataPager`].
    ///
    /// Returns the number of 16 KiB pages faulted on success, or an error if `fault_addr`
    /// does not belong to any registered guest/shared-cache mapping.
    pub fn handle_page_fault(&self, fault_addr: u64) -> Result<usize, String> {
        let mut pager = self.pager.lock().unwrap();
        let outcome = pager
            .fault_range(fault_addr)
            .map_err(|e| format!("{e:?}"))?;
        Ok(outcome.pages_faulted)
    }

    /// Returns live HUD stats computed from the active pager and session state.
    pub fn hud_stats(&self) -> HmLiteHudStats {
        let stats = self.pager.lock().unwrap().stats();
        let resident_pages = (stats.clean_pages_faulted + stats.rebased_pages_faulted) as usize;
        let rss_mb = ((resident_pages * PAGE_SIZE) / (1024 * 1024)) as u32;
        HmLiteHudStats {
            fps: 0.0,
            rss_mb,
            mem_avail_mb: 0,
            swap_used_mb: 0,
            procs: 1,
        }
    }

    pub fn prefs_set(&self, domain: &str, key: &str, value: &str) -> std::io::Result<()> {
        self.cfprefsd.set(domain, key, PrefValue::from(value))
    }

    pub fn prefs_get(&self, domain: &str, key: &str) -> Option<String> {
        match self.cfprefsd.get(domain, key)? {
            PrefValue::String(s) => Some(s),
            PrefValue::Bool(b) => Some(b.to_string()),
            PrefValue::Int(i) => Some(i.to_string()),
            PrefValue::Float(f) => Some(f.to_string()),
            PrefValue::Null => None,
            other => Some(format!("{other:?}")),
        }
    }

    pub fn keychain_set(&self, account: &str, service: &str, secret: &str) -> Result<(), KeychainError> {
        let item = KeychainItem::generic_password(service, account, secret.as_bytes().to_vec());
        match self.securityd.add(item) {
            Ok(()) => Ok(()),
            Err(KeychainError::DuplicateItem) => {
                self.securityd
                    .update("genp", service, account, secret.as_bytes().to_vec(), None)
            }
            Err(err) => Err(err),
        }
    }

    pub fn keychain_get(&self, account: &str, service: &str) -> Option<String> {
        let item = self.securityd.get("genp", service, account)?;
        String::from_utf8(item.data).ok()
    }
}

/// Returns a reference to the initialized global session, if any.
pub fn global_session() -> Option<&'static Arc<LiteSession>> {
    GLOBAL_SESSION.get()
}

unsafe fn cstr_to_str<'a>(ptr: *const c_char) -> Option<&'a str> {
    if ptr.is_null() {
        return None;
    }
    CStr::from_ptr(ptr).to_str().ok()
}

unsafe fn write_c_string(val: &str, out_buf: *mut c_char, out_buf_len: usize) -> i32 {
    if out_buf.is_null() || out_buf_len == 0 {
        return HM_LITE_ERR_INVALID_ARG;
    }
    let bytes = val.as_bytes();
    if bytes.len() + 1 > out_buf_len {
        return HM_LITE_ERR_BUF_TOO_SMALL;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_buf as *mut u8, bytes.len());
    *out_buf.add(bytes.len()) = 0;
    bytes.len() as i32
}

/// Initializes the global standalone HarmoniosLite session once per process
/// using the full `HmLiteSessionConfig` contract shared with `native-shim`.
#[no_mangle]
pub extern "C" fn hm_lite_init_session(
    config: *const HmLiteSessionConfig,
    out_handle: *mut u64,
) -> i32 {
    if config.is_null() || out_handle.is_null() {
        return HM_LITE_ERR_INVALID_ARG;
    }
    let cfg = unsafe { &*config };
    let (bundle_id, app_root) = unsafe {
        match (cstr_to_str(cfg.bundle_id), cstr_to_str(cfg.app_root)) {
            (Some(b), Some(r)) if !b.is_empty() && !r.is_empty() => (b, r),
            _ => return HM_LITE_ERR_INVALID_ARG,
        }
    };

    if GLOBAL_SESSION.get().is_some() {
        unsafe { *out_handle = 1 };
        return HM_LITE_OK;
    }

    let app_root_path = PathBuf::from(app_root);
    let data_root = app_root_path.join("guest-data");
    match LiteSession::new(bundle_id, &data_root) {
        Ok(session) => {
            if cfg.width > 0 && cfg.height > 0 {
                *session.surface_dims.lock().unwrap() =
                    (cfg.width, cfg.height, cfg.dpr.max(1.0), cfg.ppi.max(1.0));
            }
            let hot_path = app_root_path.join(format!("hot_clusters_{bundle_id}.bin"));
            if hot_path.is_file() {
                let _ = session.try_load_hot_clusters_file(&hot_path);
            }
            if let Some(cache_str) = unsafe { cstr_to_str(cfg.shared_cache_path) } {
                if !cache_str.is_empty() {
                    let cache_path = Path::new(cache_str);
                    if cache_path.is_file() {
                        let _ = session.load_shared_cache(cache_path);
                    }
                }
            }
            let _ = GLOBAL_SESSION.set(Arc::new(session));
            unsafe { *out_handle = 1 };
            HM_LITE_OK
        }
        Err(_) => HM_LITE_ERR_IO,
    }
}

/// Simplified two-argument session initializer for standalone tests/tools.
#[no_mangle]
pub extern "C" fn hm_lite_init_session_simple(
    bundle_id: *const c_char,
    data_root: *const c_char,
) -> i32 {
    let (bundle_id, data_root) = unsafe {
        match (cstr_to_str(bundle_id), cstr_to_str(data_root)) {
            (Some(b), Some(d)) if !b.is_empty() && !d.is_empty() => (b, d),
            _ => return HM_LITE_ERR_INVALID_ARG,
        }
    };

    if GLOBAL_SESSION.get().is_some() {
        return HM_LITE_OK;
    }

    match LiteSession::new(bundle_id, PathBuf::from(data_root)) {
        Ok(session) => {
            let _ = GLOBAL_SESSION.set(Arc::new(session));
            HM_LITE_OK
        }
        Err(_) => HM_LITE_ERR_IO,
    }
}

/// Attaches an OHNativeWindow (from XComponent surfaceId) to an active session.
#[no_mangle]
pub extern "C" fn hm_lite_attach_surface(
    handle: u64,
    _native_window: *mut c_void,
    _surface_id: *const c_char,
    width: u32,
    height: u32,
    dpr: f32,
    ppi: f32,
) -> i32 {
    if handle == 0 {
        return HM_LITE_ERR_INVALID_ARG;
    }
    let Some(session) = GLOBAL_SESSION.get() else {
        return HM_LITE_ERR_NOT_INIT;
    };
    if width > 0 && height > 0 {
        *session.surface_dims.lock().unwrap() = (width, height, dpr.max(1.0), ppi.max(1.0));
    }
    HM_LITE_OK
}

/// Forwards a touch event to the active standalone session's coalescing [`TouchQueue`]
/// and arms [`FrameSchedule`] for responsive touch repaints.
#[no_mangle]
pub extern "C" fn hm_lite_send_touch(
    handle: u64,
    action: i32,
    pointer_id: i32,
    x: f32,
    y: f32,
    timestamp_ns: i64,
) -> i32 {
    if handle == 0 {
        return HM_LITE_ERR_INVALID_ARG;
    }
    let Some(session) = GLOBAL_SESSION.get() else {
        return HM_LITE_ERR_NOT_INIT;
    };
    session.touch_queue.push(TouchEvent {
        kind: action,
        pointer_id,
        x: f64::from(x),
        y: f64::from(y),
        timestamp_ns: timestamp_ns.max(0) as u64,
    });
    session.frame_schedule.arm_touch();
    HM_LITE_OK
}

/// Pops the next coalesced [`TouchEvent`] from the active session's [`TouchQueue`].
/// Returns `1` if an event was popped, `0` if empty, or negative `HM_LITE_ERR_*`.
#[no_mangle]
pub extern "C" fn hm_lite_pop_touch(handle: u64, out_event: *mut TouchEvent) -> i32 {
    if handle == 0 || out_event.is_null() {
        return HM_LITE_ERR_INVALID_ARG;
    }
    let Some(session) = GLOBAL_SESSION.get() else {
        return HM_LITE_ERR_NOT_INIT;
    };
    match session.touch_queue.pop() {
        Some(ev) => {
            unsafe { *out_event = ev };
            1
        }
        None => 0,
    }
}

/// Populates live HUD metrics from the active Rust runtime.
#[no_mangle]
pub extern "C" fn hm_lite_get_hud_stats(out_stats: *mut HmLiteHudStats) -> i32 {
    if out_stats.is_null() {
        return HM_LITE_ERR_INVALID_ARG;
    }
    let Some(session) = GLOBAL_SESSION.get() else {
        return HM_LITE_ERR_NOT_INIT;
    };
    unsafe { *out_stats = session.hud_stats() };
    HM_LITE_OK
}

/// Triggers safe clean-page reclaim (`MADV_DONTNEED`) when the host Ability enters background.
#[no_mangle]
pub extern "C" fn hm_lite_on_background(handle: u64) -> i32 {
    if handle == 0 {
        return HM_LITE_ERR_INVALID_ARG;
    }
    let Some(session) = GLOBAL_SESSION.get() else {
        return HM_LITE_ERR_NOT_INIT;
    };
    session.on_background() as i32
}

/// Routes a Darwin BSD/Mach syscall trapped via `brk #0x80` through the active session's
/// [`DarwinSyscallRouter`] (sandbox-confined file I/O, ulock, kqueue, identity, time).
#[no_mangle]
pub extern "C" fn hm_lite_dispatch_session_syscall(
    sysno: u32,
    args: *const u64,
    argc: usize,
) -> i64 {
    let Some(session) = GLOBAL_SESSION.get() else {
        return -78; // -ENOSYS
    };
    unsafe {
        hm_lite_dispatch_syscall(
            session.darwin() as *const DarwinSyscallRouter as *mut DarwinSyscallRouter,
            sysno,
            args,
            argc,
        )
    }
}

/// Prepares an ARM64 Mach-O image (PAC strip, `svc #0x80` -> `brk #0x80`, fixups) and returns
/// an opaque handle (`HmLitePreparedMacho*`) for C++ fixed-VA `mmap`.
#[no_mangle]
pub extern "C" fn hm_lite_prepare_macho_image(
    handle: u64,
    binary_path: *const c_char,
    slide: i64,
    out_prepared: *mut *mut HmLitePreparedMacho,
    out_entry_vm: *mut u64,
    out_header_vm: *mut u64,
    out_seg_count: *mut usize,
) -> i32 {
    if handle == 0 || out_prepared.is_null() {
        return HM_LITE_ERR_INVALID_ARG;
    }
    let Some(session) = GLOBAL_SESSION.get() else {
        return HM_LITE_ERR_NOT_INIT;
    };
    let Some(path_str) = (unsafe { cstr_to_str(binary_path) }) else {
        return HM_LITE_ERR_INVALID_ARG;
    };
    match session.prepare_guest_macho(Path::new(path_str), slide) {
        Ok(prepared) => {
            if !out_entry_vm.is_null() {
                unsafe { *out_entry_vm = prepared.entry_vm };
            }
            if !out_header_vm.is_null() {
                unsafe { *out_header_vm = prepared.header_vm };
            }
            if !out_seg_count.is_null() {
                unsafe { *out_seg_count = prepared.segments.len() };
            }
            unsafe { *out_prepared = Box::into_raw(Box::new(prepared)) };
            HM_LITE_OK
        }
        Err(_) => HM_LITE_ERR_IO,
    }
}

/// Reads segment descriptor `index` and returns a pointer + length to the prepared Mach-O bytes.
#[no_mangle]
pub unsafe extern "C" fn hm_lite_prepared_macho_segment(
    prepared: *const HmLitePreparedMacho,
    index: usize,
    out_seg: *mut HmLiteMachoSegment,
    out_bytes_ptr: *mut *const u8,
    out_bytes_len: *mut usize,
) -> i32 {
    let Some(prep) = prepared.as_ref() else {
        return HM_LITE_ERR_INVALID_ARG;
    };
    let Some(seg) = prep.segments.get(index) else {
        return HM_LITE_ERR_NOT_FOUND;
    };
    if !out_seg.is_null() {
        *out_seg = *seg;
    }
    if !out_bytes_ptr.is_null() {
        *out_bytes_ptr = prep.bytes.as_ptr();
    }
    if !out_bytes_len.is_null() {
        *out_bytes_len = prep.bytes.len();
    }
    HM_LITE_OK
}

/// Frees a [`HmLitePreparedMacho`] allocated by [`hm_lite_prepare_macho_image`].
#[no_mangle]
pub unsafe extern "C" fn hm_lite_free_prepared_macho(prepared: *mut HmLitePreparedMacho) {
    if !prepared.is_null() {
        drop(Box::from_raw(prepared));
    }
}

/// Registers live ARM64 `objc_msgSend*` assembly thunks from `native-shim`.
#[no_mangle]
pub extern "C" fn hm_lite_register_objc_thunks(
    msg_send: u64,
    msg_send_super: u64,
    msg_send_super2: u64,
    msg_send_stret: u64,
) {
    if let Some(session) = GLOBAL_SESSION.get() {
        session
            .symbols
            .register_objc_thunks(msg_send, msg_send_super, msg_send_super2, msg_send_stret);
    }
}

/// Handles a guest `SIGSEGV`/`SIGBUS` page fault at `fault_addr` via `LiteDataPager`.
/// Returns `HM_LITE_OK (0)` if the fault address was mapped and handled, or `HM_LITE_ERR_NOT_FOUND`.
#[no_mangle]
pub extern "C" fn hm_lite_handle_page_fault(fault_addr: u64) -> i32 {
    let Some(session) = GLOBAL_SESSION.get() else {
        return HM_LITE_ERR_NOT_INIT;
    };
    match session.handle_page_fault(fault_addr) {
        Ok(_) => HM_LITE_OK,
        Err(_) => HM_LITE_ERR_NOT_FOUND,
    }
}

/// Parses and maps an ARM64 Mach-O guest executable into the session's `LiteDataPager`.
#[no_mangle]
pub extern "C" fn hm_lite_load_guest_image(
    handle: u64,
    binary_path: *const c_char,
    out_entry_vm: *mut u64,
    out_mapped_span: *mut u64,
) -> i32 {
    if handle == 0 {
        return HM_LITE_ERR_INVALID_ARG;
    }
    let Some(session) = GLOBAL_SESSION.get() else {
        return HM_LITE_ERR_NOT_INIT;
    };
    let Some(path_str) = (unsafe { cstr_to_str(binary_path) }) else {
        return HM_LITE_ERR_INVALID_ARG;
    };
    match session.load_guest_macho(Path::new(path_str)) {
        Ok((entry, span, _count)) => {
            if !out_entry_vm.is_null() {
                unsafe { *out_entry_vm = entry };
            }
            if !out_mapped_span.is_null() {
                unsafe { *out_mapped_span = span };
            }
            HM_LITE_OK
        }
        Err(_) => HM_LITE_ERR_IO,
    }
}

/// Opens a split `dyld_shared_cache` and registers its mappings in `LiteDataPager`.
#[no_mangle]
pub extern "C" fn hm_lite_load_shared_cache(
    handle: u64,
    cache_path: *const c_char,
    out_dyld_entry: *mut u64,
) -> i32 {
    if handle == 0 {
        return HM_LITE_ERR_INVALID_ARG;
    }
    let Some(session) = GLOBAL_SESSION.get() else {
        return HM_LITE_ERR_NOT_INIT;
    };
    let Some(path_str) = (unsafe { cstr_to_str(cache_path) }) else {
        return HM_LITE_ERR_INVALID_ARG;
    };
    match session.load_shared_cache(Path::new(path_str)) {
        Ok((dyld_entry, _base, _count)) => {
            if !out_dyld_entry.is_null() {
                unsafe { *out_dyld_entry = dyld_entry };
            }
            HM_LITE_OK
        }
        Err(_) => HM_LITE_ERR_IO,
    }
}

/// Looks up an in-process Mach/bootstrap service port by name.
/// Returns `0` (`MACH_PORT_NULL`) if not initialized, invalid, or unknown.
#[no_mangle]
pub extern "C" fn hm_lite_bootstrap_lookup(service_name: *const c_char) -> u32 {
    let Some(session) = GLOBAL_SESSION.get() else {
        return 0;
    };
    let Some(name) = (unsafe { cstr_to_str(service_name) }) else {
        return 0;
    };
    if name.is_empty() {
        return 0;
    }
    session.bootstrap.lookup_or_create_port(name).unwrap_or(0)
}

/// Sets a string preference value under `(domain, key)`.
#[no_mangle]
pub extern "C" fn hm_lite_prefs_set(
    domain: *const c_char,
    key: *const c_char,
    value: *const c_char,
) -> i32 {
    let Some(session) = GLOBAL_SESSION.get() else {
        return HM_LITE_ERR_NOT_INIT;
    };
    let (domain, key, value) = unsafe {
        match (cstr_to_str(domain), cstr_to_str(key), cstr_to_str(value)) {
            (Some(d), Some(k), Some(v)) if !d.is_empty() && !k.is_empty() => (d, k, v),
            _ => return HM_LITE_ERR_INVALID_ARG,
        }
    };
    match session.prefs_set(domain, key, value) {
        Ok(()) => HM_LITE_OK,
        Err(_) => HM_LITE_ERR_IO,
    }
}

/// Reads a string preference value for `(domain, key)` into `out_buf`.
/// Returns the byte length written (excluding NUL) on success, or a negative error code.
#[no_mangle]
pub extern "C" fn hm_lite_prefs_get(
    domain: *const c_char,
    key: *const c_char,
    out_buf: *mut c_char,
    out_buf_len: usize,
) -> i32 {
    let Some(session) = GLOBAL_SESSION.get() else {
        return HM_LITE_ERR_NOT_INIT;
    };
    let (domain, key) = unsafe {
        match (cstr_to_str(domain), cstr_to_str(key)) {
            (Some(d), Some(k)) if !d.is_empty() && !k.is_empty() => (d, k),
            _ => return HM_LITE_ERR_INVALID_ARG,
        }
    };
    match session.prefs_get(domain, key) {
        Some(val) => unsafe { write_c_string(&val, out_buf, out_buf_len) },
        None => HM_LITE_ERR_NOT_FOUND,
    }
}

/// Stores or updates a keychain secret under `(account, service)`.
#[no_mangle]
pub extern "C" fn hm_lite_keychain_set(
    account: *const c_char,
    service: *const c_char,
    secret: *const c_char,
) -> i32 {
    let Some(session) = GLOBAL_SESSION.get() else {
        return HM_LITE_ERR_NOT_INIT;
    };
    let (account, service, secret) = unsafe {
        match (
            cstr_to_str(account),
            cstr_to_str(service),
            cstr_to_str(secret),
        ) {
            (Some(a), Some(s), Some(sec)) if !a.is_empty() && !s.is_empty() => (a, s, sec),
            _ => return HM_LITE_ERR_INVALID_ARG,
        }
    };
    match session.keychain_set(account, service, secret) {
        Ok(()) => HM_LITE_OK,
        Err(_) => HM_LITE_ERR_IO,
    }
}

/// Retrieves a keychain secret for `(account, service)` into `out_buf`.
/// Returns the byte length written (excluding NUL) on success, or a negative error code.
#[no_mangle]
pub extern "C" fn hm_lite_keychain_get(
    account: *const c_char,
    service: *const c_char,
    out_buf: *mut c_char,
    out_buf_len: usize,
) -> i32 {
    let Some(session) = GLOBAL_SESSION.get() else {
        return HM_LITE_ERR_NOT_INIT;
    };
    let (account, service) = unsafe {
        match (cstr_to_str(account), cstr_to_str(service)) {
            (Some(a), Some(s)) if !a.is_empty() && !s.is_empty() => (a, s),
            _ => return HM_LITE_ERR_INVALID_ARG,
        }
    };
    match session.keychain_get(account, service) {
        Some(sec) => unsafe { write_c_string(&sec, out_buf, out_buf_len) },
        None => HM_LITE_ERR_NOT_FOUND,
    }
}

/// Clamps a requested compute workgroup `(tx, ty, tz)` to the active GPU's
/// hardware limits and writes the result to `out_x`, `out_y`, `out_z`.
#[no_mangle]
pub extern "C" fn hm_lite_gpu_clamp_workgroup(
    tx: u32,
    ty: u32,
    tz: u32,
    out_x: *mut u32,
    out_y: *mut u32,
    out_z: *mut u32,
) {
    let caps = GLOBAL_SESSION
        .get()
        .map(|s| s.gpu_caps)
        .unwrap_or_else(GpuCapabilities::maleoon_default);
    let (cx, cy, cz) = caps.clamp_compute_workgroup(tx, ty, tz);
    unsafe {
        if !out_x.is_null() {
            *out_x = cx;
        }
        if !out_y.is_null() {
            *out_y = cy;
        }
        if !out_z.is_null() {
            *out_z = cz;
        }
    }
}

/// Returns `true` if the active GPU supports lazily allocated (memoryless) render targets.
#[no_mangle]
pub extern "C" fn hm_lite_gpu_supports_memoryless() -> bool {
    GLOBAL_SESSION
        .get()
        .map(|s| s.gpu_caps.supports_memoryless())
        .unwrap_or_else(|| GpuCapabilities::maleoon_default().supports_memoryless())
}

/// Direct C-ABI `os_unfair_lock` wait target for static GOT/stub patching.
///
/// Waits on the 32-bit lock word at `addr` while its value equals `expected`
/// (or until `timeout_us` microseconds elapse; `0` = wait indefinitely).
/// Returns `>= 0` (remaining waiters) on success or `-errno` on failure.
#[no_mangle]
pub extern "C" fn hm_lite_unfair_lock_wait(
    addr: *const u32,
    expected: u32,
    timeout_us: u32,
) -> i32 {
    let table = active_ulock_table();
    match unsafe { table.ulock_wait(UL_UNFAIR_LOCK, addr as usize, u64::from(expected), timeout_us) }
    {
        Ok(remaining) => remaining as i32,
        Err(errno) => -errno,
    }
}

/// Direct C-ABI `os_unfair_lock` wake target for static GOT/stub patching.
///
/// Wakes one waiter (or all waiters when `wake_all` is `true`) blocked on `addr`.
/// Returns `>= 0` (number of woken threads) on success or `-errno` on failure.
#[no_mangle]
pub extern "C" fn hm_lite_unfair_lock_wake(addr: *const u32, wake_all: bool) -> i32 {
    let table = active_ulock_table();
    let op = if wake_all {
        UL_UNFAIR_LOCK | ULF_WAKE_ALL
    } else {
        UL_UNFAIR_LOCK
    };
    match table.ulock_wake(op, addr as usize, 0) {
        Ok(woken) => woken as i32,
        Err(errno) => -errno,
    }
}

/// Pre-faults up to `count` configured `dyld_shared_cache` hot clusters for the
/// active session in a single batched pass. Returns the number of pages loaded.
#[no_mangle]
pub extern "C" fn hm_lite_prefault_hot_clusters(count: usize) -> usize {
    let Some(session) = GLOBAL_SESSION.get() else {
        return 0;
    };
    session.prefault_hot_clusters(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("lite_runtime_{label}_{nanos}"))
    }

    #[test]
    fn ffi_session_init_bootstrap_prefs_keychain_and_gpu_roundtrip() {
        let data_root = unique_temp_dir("ffi_roundtrip");
        let bundle = CString::new("com.example.standalone").unwrap();
        let root_c = CString::new(data_root.to_str().unwrap()).unwrap();
        let cfg = HmLiteSessionConfig {
            bundle_id: bundle.as_ptr(),
            app_root: root_c.as_ptr(),
            shared_cache_path: std::ptr::null(),
            ios_root_path: std::ptr::null(),
            render_scale: 0.62,
            width: 1260,
            height: 2720,
            dpr: 3.0,
            ppi: 460.0,
        };
        let mut handle: u64 = 0;
        assert_eq!(hm_lite_init_session(&cfg, &mut handle), HM_LITE_OK);
        assert_ne!(handle, 0);
        assert_eq!(
            hm_lite_attach_surface(handle, std::ptr::null_mut(), std::ptr::null(), 780, 1686, 3.0, 460.0),
            HM_LITE_OK
        );
        assert_eq!(hm_lite_send_touch(handle, 0, 0, 100.0, 200.0, 12345), HM_LITE_OK);
        let mut hud = HmLiteHudStats::default();
        assert_eq!(hm_lite_get_hud_stats(&mut hud), HM_LITE_OK);
        assert_eq!(hud.procs, 1);
        assert!(hm_lite_on_background(handle) >= 0);

        // Bootstrap lookup for registered lite-services daemons and wildcard prefixes.
        let cfprefsd = CString::new("com.apple.cfprefsd.daemon").unwrap();
        let securityd = CString::new("com.apple.securityd").unwrap();
        let lsd_wild = CString::new("com.apple.lsd.custom").unwrap();
        let unknown = CString::new("com.apple.nonexistent.service").unwrap();
        assert_ne!(hm_lite_bootstrap_lookup(cfprefsd.as_ptr()), 0);
        assert_ne!(hm_lite_bootstrap_lookup(securityd.as_ptr()), 0);
        assert_ne!(hm_lite_bootstrap_lookup(lsd_wild.as_ptr()), 0);
        assert_eq!(hm_lite_bootstrap_lookup(unknown.as_ptr()), 0);

        // Preferences set/get roundtrip backed by lite-services CfprefsdService.
        let domain = CString::new("com.example.standalone").unwrap();
        let key = CString::new("theme").unwrap();
        let val = CString::new("dark-mode").unwrap();
        assert_eq!(
            hm_lite_prefs_set(domain.as_ptr(), key.as_ptr(), val.as_ptr()),
            HM_LITE_OK
        );

        let mut buf = vec![0 as c_char; 64];
        let written = hm_lite_prefs_get(domain.as_ptr(), key.as_ptr(), buf.as_mut_ptr(), buf.len());
        assert_eq!(written, "dark-mode".len() as i32);
        let read_back = unsafe { CStr::from_ptr(buf.as_ptr()) }.to_str().unwrap();
        assert_eq!(read_back, "dark-mode");

        // Buffer too small check.
        let mut tiny = vec![0 as c_char; 4];
        assert_eq!(
            hm_lite_prefs_get(domain.as_ptr(), key.as_ptr(), tiny.as_mut_ptr(), tiny.len()),
            HM_LITE_ERR_BUF_TOO_SMALL
        );

        // Keychain set/get + update roundtrip backed by lite-services SecuritydService.
        let account = CString::new("alice").unwrap();
        let service = CString::new("com.example.auth").unwrap();
        let secret = CString::new("s3cr3t-token").unwrap();
        assert_eq!(
            hm_lite_keychain_set(account.as_ptr(), service.as_ptr(), secret.as_ptr()),
            HM_LITE_OK
        );

        let mut sec_buf = vec![0 as c_char; 64];
        let sec_written = hm_lite_keychain_get(
            account.as_ptr(),
            service.as_ptr(),
            sec_buf.as_mut_ptr(),
            sec_buf.len(),
        );
        assert_eq!(sec_written, "s3cr3t-token".len() as i32);
        let sec_read = unsafe { CStr::from_ptr(sec_buf.as_ptr()) }.to_str().unwrap();
        assert_eq!(sec_read, "s3cr3t-token");

        // Update existing keychain item.
        let updated = CString::new("rotated-token").unwrap();
        assert_eq!(
            hm_lite_keychain_set(account.as_ptr(), service.as_ptr(), updated.as_ptr()),
            HM_LITE_OK
        );
        let upd_written = hm_lite_keychain_get(
            account.as_ptr(),
            service.as_ptr(),
            sec_buf.as_mut_ptr(),
            sec_buf.len(),
        );
        assert_eq!(upd_written, "rotated-token".len() as i32);
        let upd_read = unsafe { CStr::from_ptr(sec_buf.as_ptr()) }.to_str().unwrap();
        assert_eq!(upd_read, "rotated-token");

        // GPU FFI exports.
        let (mut ox, mut oy, mut oz) = (0u32, 0u32, 0u32);
        hm_lite_gpu_clamp_workgroup(32, 32, 4, &mut ox, &mut oy, &mut oz);
        assert_eq!((ox, oy, oz), (32, 16, 1));
        assert!(ox * oy * oz <= 512);
        assert!(hm_lite_gpu_supports_memoryless());

        // Direct C-ABI syscall dispatch, unfair_lock wait/wake, and pager prefault.
        let session = global_session().unwrap();
        let pid = unsafe {
            hm_lite_dispatch_syscall(
                session.darwin() as *const DarwinSyscallRouter as *mut DarwinSyscallRouter,
                lite_darwin::SYS_GETPID,
                std::ptr::null(),
                0,
            )
        };
        assert_eq!(pid, i64::from(std::process::id()));

        // Kits bridges wired to the same underlying services.
        assert_eq!(session.foundation().standard_domain(), "com.example.standalone");
        assert!(session
            .security()
            .sec_item_copy_matching("genp", "com.example.auth", "alice")
            .is_ok());

        // Unfair lock wait/wake fast-path: mismatch returns immediately (0), null returns -EFAULT.
        let lock_word: u32 = 1;
        assert_eq!(hm_lite_unfair_lock_wait(&lock_word as *const u32, 0, 100), 0);
        assert_eq!(
            hm_lite_unfair_lock_wait(std::ptr::null(), 0, 100),
            -lite_darwin::EFAULT
        );
        assert_eq!(
            hm_lite_unfair_lock_wake(&lock_word as *const u32, false),
            -lite_darwin::ENOENT
        );

        // Hot cluster prefaulting via global session.
        {
            let mut pager = session.pager().lock().unwrap();
            pager
                .insert_mapping(lite_pager::SegmentMapping::new(
                    0x5000_0000,
                    4 * lite_pager::PAGE_SIZE as u64,
                    0,
                    0x5,
                    false,
                    "__TEXT",
                ))
                .unwrap();
        }
        session.configure_hot_clusters(
            vec![
                HotClusterEntry {
                    mapping_idx: 0,
                    start_page: 0,
                    page_count: 2,
                },
                HotClusterEntry {
                    mapping_idx: 0,
                    start_page: 2,
                    page_count: 2,
                },
            ],
            vec![0x77u8; 4 * lite_pager::PAGE_SIZE],
        );
        assert_eq!(hm_lite_prefault_hot_clusters(1), 2);
        assert_eq!(hm_lite_prefault_hot_clusters(2), 2);
        assert_eq!(hm_lite_prefault_hot_clusters(2), 0);

        let _ = fs::remove_dir_all(&data_root);
    }

    #[test]
    fn shared_cache_load_indexes_symbols_and_registers_objc_thunks() {
        let data_root = unique_temp_dir("shared_cache_p1_p3");
        let session = LiteSession::new("com.example.cachetest", &data_root).unwrap();

        // Override ObjC thunks and confirm lookup updates.
        session.symbols().register_objc_thunks(0x7000_1000, 0x7000_2000, 0, 0);
        assert_eq!(session.symbols().resolve("_objc_msgSend"), Some(0x7000_1000));
        assert_eq!(
            session.symbols().resolve("_objc_msgSendSuper"),
            Some(0x7000_2000)
        );

        // Build a minimal valid dyld_shared_cache file on disk containing a tiny Mach-O header
        // with LC_DYLD_EXPORTS_TRIE exporting `_DemoExport`.
        let cache_path = data_root.join("dyld_shared_cache_arm64");
        let base_va = 0x2_0000_0000u64;
        let map_size = PAGE_SIZE as u64; // 16 KiB

        let mut trie = Vec::new();
        trie.push(0); // root terminal = 0
        trie.push(1); // 1 child
        trie.extend_from_slice(b"_DemoExport\0");
        trie.push(15); // child offset right after root
        // child @ 15:
        trie.push(3); // terminal size = 3 (flags=0, off=0x1234 -> 2-byte uleb128 0xb4, 0x24)
        trie.push(0);
        trie.push(0xb4);
        trie.push(0x24);
        trie.push(0); // 0 children

        let mut buf = vec![0u8; map_size as usize];
        // dyld header (0..460)
        buf[0..16].copy_from_slice(b"dyld_v1   arm64\0");
        buf[16..20].copy_from_slice(&460u32.to_le_bytes()); // mappingOffset
        buf[20..24].copy_from_slice(&1u32.to_le_bytes()); // mappingCount
        buf[216..220].copy_from_slice(&2u32.to_le_bytes()); // platform
        buf[224..232].copy_from_slice(&base_va.to_le_bytes()); // preferred_base
        buf[232..240].copy_from_slice(&map_size.to_le_bytes()); // region_size
        buf[448..452].copy_from_slice(&492u32.to_le_bytes()); // imagesOffset = 460 + 32
        buf[452..456].copy_from_slice(&1u32.to_le_bytes()); // imagesCount = 1

        // mapping[0] @ 460 (32 bytes): maps [0..16KiB) at base_va
        buf[460..468].copy_from_slice(&base_va.to_le_bytes());
        buf[468..476].copy_from_slice(&map_size.to_le_bytes());
        buf[476..484].copy_from_slice(&0u64.to_le_bytes());
        buf[484..488].copy_from_slice(&5u32.to_le_bytes()); // max_prot
        buf[488..492].copy_from_slice(&5u32.to_le_bytes()); // init_prot

        // image[0] @ 492 (32 bytes): address = base_va + 0x1000, pathOffset = 524
        let img_off = 0x1000usize;
        let img_va = base_va + img_off as u64;
        buf[492..500].copy_from_slice(&img_va.to_le_bytes());
        buf[516..520].copy_from_slice(&524u32.to_le_bytes());
        let img_path = b"/System/Library/Frameworks/Demo.framework/Demo\0";
        buf[524..524 + img_path.len()].copy_from_slice(img_path);

        // Minimal ARM64 Mach-O @ img_off (0x1000), trie @ img_off + 0x100
        let trie_rel = 0x100u32;
        buf[img_off..img_off + 4].copy_from_slice(&0xfeed_facfu32.to_le_bytes());
        buf[img_off + 4..img_off + 8].copy_from_slice(&0x0100_000cu32.to_le_bytes());
        buf[img_off + 12..img_off + 16].copy_from_slice(&6u32.to_le_bytes());
        buf[img_off + 16..img_off + 20].copy_from_slice(&1u32.to_le_bytes());
        buf[img_off + 20..img_off + 24].copy_from_slice(&16u32.to_le_bytes());
        buf[img_off + 32..img_off + 36].copy_from_slice(&0x8000_0033u32.to_le_bytes());
        buf[img_off + 36..img_off + 40].copy_from_slice(&16u32.to_le_bytes());
        buf[img_off + 40..img_off + 44].copy_from_slice(&trie_rel.to_le_bytes());
        buf[img_off + 44..img_off + 48].copy_from_slice(&(trie.len() as u32).to_le_bytes());
        buf[img_off + trie_rel as usize..img_off + trie_rel as usize + trie.len()]
            .copy_from_slice(&trie);

        fs::write(&cache_path, &buf).unwrap();

        let (_dyld_entry, mapped_base, mappings) = session.load_shared_cache(&cache_path).unwrap();
        assert_eq!(mappings, 1);
        assert!(session.symbols().has_indexed_cache());
        let slide = mapped_base.wrapping_sub(base_va);
        assert_eq!(
            session.symbols().resolve("_DemoExport"),
            Some(img_va.wrapping_add(slide) + 0x1234)
        );
        // Builtin objc_msgSend precedence survives cache indexing
        assert_eq!(session.symbols().resolve("_objc_msgSend"), Some(0x7000_1000));

        #[cfg(unix)]
        {
            let ptr = (mapped_base + img_off as u64) as *const u32;
            assert_eq!(unsafe { std::ptr::read(ptr) }, 0xfeed_facf);
        }

        let _ = fs::remove_dir_all(&data_root);
    }
}
