//! Thin macOS backend wiring `harmonios_runtime::host::posix` plus console
//! capture and log output.

use crate::signals;
use harmonios_runtime::darwin::{
    hm_process_create, hm_process_destroy, hm_process_set_console, hm_process_set_display,
    hm_process_set_getentropy, hm_process_set_memory, hm_process_set_vm_protect, Process,
};
use harmonios_runtime::host::posix;
use std::ffi::c_void;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

/// Guest display geometry. iOS points, taken from the tested device session so
/// `UIScreen`/safe-area arithmetic has the same inputs as on the phone.
const DISPLAY_WIDTH: u32 = 1272;
const DISPLAY_HEIGHT: u32 = 2860;
const DISPLAY_SCALE: f32 = 3.5;

pub struct Config {
    pub log: Option<PathBuf>,
    pub max_traps: u64,
    pub echo_console: bool,
}

struct Globals {
    console: Mutex<Vec<u8>>,
    log: Mutex<Option<File>>,
    echo_console: bool,
    console_bytes: AtomicU64,
}

static GLOBALS: OnceLock<Globals> = OnceLock::new();

pub struct Backend {
    process: *mut Process,
    trap_count: AtomicU64,
}

impl Backend {
    pub fn new(config: Config) -> Result<Self, String> {
        let log = match &config.log {
            Some(path) => {
                if let Some(parent) = path.parent() {
                    if !parent.as_os_str().is_empty() {
                        std::fs::create_dir_all(parent)
                            .map_err(|e| format!("create log dir: {e}"))?;
                    }
                }
                Some(
                    File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?,
                )
            }
            None => None,
        };
        GLOBALS.get_or_init(|| Globals {
            console: Mutex::new(Vec::new()),
            log: Mutex::new(None),
            echo_console: config.echo_console,
            console_bytes: AtomicU64::new(0),
        });
        {
            let globals = GLOBALS.get().expect("globals initialised");
            if let Ok(mut slot) = globals.log.lock() {
                if slot.is_some() {
                    return Err("only one emulator run per process".into());
                }
                *slot = log;
            }
            if let Ok(mut console) = globals.console.lock() {
                console.clear();
            }
            globals.console_bytes.store(0, Ordering::Relaxed);
        }

        let process = hm_process_create(std::process::id(), 1, 1);
        if process.is_null() {
            return Err("hm_process_create returned null".into());
        }
        unsafe {
            hm_process_set_memory(process, Some(copy_in), Some(copy_out), 0);
            hm_process_set_vm_protect(process, None, std::ptr::null());
            hm_process_set_console(process, Some(console));
            hm_process_set_getentropy(process, Some(entropy));
            hm_process_set_display(
                process,
                DISPLAY_WIDTH,
                DISPLAY_HEIGHT,
                DISPLAY_SCALE,
                DISPLAY_SCALE,
            );
            posix::install_posix_callbacks(process);
        }
        Ok(Self {
            process,
            trap_count: AtomicU64::new(0),
        })
    }

    pub fn process(&self) -> *mut Process {
        self.process
    }

    pub fn trap_count(&self) -> u64 {
        self.trap_count.load(Ordering::Relaxed)
    }

    pub fn note_traps(&self, count: u64) {
        self.trap_count.store(count, Ordering::Relaxed);
    }

    pub fn write_log(&self, line: &str) {
        let Some(globals) = GLOBALS.get() else { return };
        let Ok(mut slot) = globals.log.lock() else { return };
        if let Some(file) = slot.as_mut() {
            let _ = writeln!(file, "{line}");
        }
    }

    pub fn console_text(&self) -> String {
        let Some(globals) = GLOBALS.get() else {
            return String::new();
        };
        let bytes = globals
            .console
            .lock()
            .map(|console| console.clone())
            .unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    pub fn console_bytes(&self) -> u64 {
        GLOBALS
            .get()
            .map_or(0, |globals| globals.console_bytes.load(Ordering::Relaxed))
    }

    pub fn flush_report(&self, report: &serde_json::Value) {
        self.write_log(&report.to_string());
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        unsafe { hm_process_destroy(self.process) };
        if let Some(globals) = GLOBALS.get() {
            if let Ok(mut slot) = globals.log.lock() {
                *slot = None;
            }
        }
    }
}

pub unsafe extern "C" fn copy_in(
    _context: *const c_void,
    address: u64,
    output: *mut u8,
    size: usize,
) -> u32 {
    match unsafe { signals::check(address, size as u64, false) } {
        Ok(source) => {
            unsafe { std::ptr::copy_nonoverlapping(source, output, size) };
            0
        }
        Err(error) => error,
    }
}

pub unsafe extern "C" fn copy_out(
    _context: *const c_void,
    address: u64,
    input: *const u8,
    size: usize,
) -> u32 {
    match unsafe { signals::check(address, size as u64, true) } {
        Ok(target) => {
            unsafe { std::ptr::copy_nonoverlapping(input, target, size) };
            0
        }
        Err(error) => error,
    }
}

unsafe extern "C" fn console(
    _context: *const c_void,
    _descriptor: u32,
    bytes: *const u8,
    size: usize,
) {
    if bytes.is_null() || size == 0 {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(bytes, size) };
    let Some(globals) = GLOBALS.get() else { return };
    if let Ok(mut buffer) = globals.console.lock() {
        if buffer.len() < 8 * 1024 * 1024 {
            buffer.extend_from_slice(slice);
        }
    }
    globals
        .console_bytes
        .fetch_add(size as u64, Ordering::Relaxed);
    if globals.echo_console {
        let _ = std::io::stderr().write_all(slice);
    }
}

unsafe extern "C" fn entropy(_context: *const c_void, address: u64, size: u64) -> u32 {
    if size == 0 {
        return 0;
    }
    let Ok(target) = (unsafe { signals::check(address, size, true) }) else {
        return 14;
    };
    unsafe { posix::fill_entropy(target, size as usize) }
}
