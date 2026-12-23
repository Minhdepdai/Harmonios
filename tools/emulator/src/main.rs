//! `hm-emulator` — run an ARM64 / ARM64E iOS 27.3 Mach-O image on the macOS host.
//!
//! Uses the shared `harmonios_runtime::host` kernel layer and the exact same
//! `harmonios_runtime::darwin` syscall / Mach trap dispatcher as the device.

use harmonios_emulator::backend::{self, Backend};
use harmonios_emulator::guest::{self, Outcome, Status};
use harmonios_emulator::image::Image;
use harmonios_runtime::host::{CacheInfo, LoadedSharedCache};
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
hm-emulator — run an ARM64 / ARM64E iOS 27.3 Mach-O image on the macOS host

USAGE:
    hm-emulator <image> [options]

OPTIONS:
    --cache <path>        Primary dyld_shared_cache_arm64e path (enables dyld boot).
    --cache-info <path>   cache-info.json matching --cache.
    --exe-path <path>     Guest virtual executable path (default: /sbin/launchd).
    --log <path>          Write the run report and console output here.
    --max-traps <n>       Stop after n Darwin traps (default: 2000000).
    --exit-code <n>       Expect this guest return value; non-zero fails the run.
    --json                Print the run report as JSON on stdout.
    --quiet               Do not echo guest console output to stderr.
";

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut options = Options::default();
    let mut path = None;
    while let Some(arg) = args.next() {
        let mut value = |name: &str| -> Result<String, String> {
            args.next().ok_or_else(|| format!("{name} needs a value"))
        };
        let result = match arg.as_str() {
            "-h" | "--help" => {
                print!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "--json" => {
                options.json = true;
                Ok(())
            }
            "--quiet" => {
                options.quiet = true;
                Ok(())
            }
            "--cache" => value("--cache").map(|v| options.cache = Some(PathBuf::from(v))),
            "--cache-info" => {
                value("--cache-info").map(|v| options.cache_info = Some(PathBuf::from(v)))
            }
            "--exe-path" => value("--exe-path").map(|v| options.exe_path = v),
            "--log" => value("--log").map(|v| options.log = Some(PathBuf::from(v))),
            "--max-traps" => value("--max-traps").and_then(|v| {
                v.parse()
                    .map(|n| options.max_traps = n)
                    .map_err(|e| format!("--max-traps: {e}"))
            }),
            "--exit-code" => value("--exit-code").and_then(|v| {
                v.parse()
                    .map(|n| options.expect_exit = Some(n))
                    .map_err(|e| format!("--exit-code: {e}"))
            }),
            other if other.starts_with('-') => Err(format!("unknown option {other}")),
            other if path.is_none() => {
                path = Some(PathBuf::from(other));
                Ok(())
            }
            other => Err(format!("unexpected argument {other}")),
        };
        if let Err(error) = result {
            eprintln!("error: {error}\n");
            print!("{USAGE}");
            return ExitCode::FAILURE;
        }
    }
    let Some(path) = path else {
        eprintln!("error: an image path is required\n");
        print!("{USAGE}");
        return ExitCode::FAILURE;
    };
    let res = if let Some(cache_path) = &options.cache {
        run_with_cache(&path, cache_path, &options)
    } else {
        run(&path, &options)
    };
    match res {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

struct Options {
    cache: Option<PathBuf>,
    cache_info: Option<PathBuf>,
    exe_path: String,
    log: Option<PathBuf>,
    max_traps: u64,
    expect_exit: Option<i32>,
    json: bool,
    quiet: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            cache: None,
            cache_info: None,
            exe_path: "/sbin/launchd".into(),
            log: None,
            max_traps: 2_000_000,
            expect_exit: None,
            json: false,
            quiet: false,
        }
    }
}

fn run(path: &PathBuf, options: &Options) -> Result<bool, String> {
    let image = Image::load(path)?;
    let backend = Backend::new(backend::Config {
        log: options.log.clone(),
        max_traps: options.max_traps,
        echo_console: !options.quiet,
    })?;
    let outcome = guest::run(&image, &backend, options.max_traps)?;

    let report = outcome.report(&image, &backend);
    backend.flush_report(&report);
    if options.json {
        println!("{report}");
    } else {
        print_human(&outcome, &image, &backend);
    }
    Ok(match options.expect_exit {
        Some(expected) => outcome.returned == Some(expected as i64),
        None => outcome.status == Status::Returned,
    })
}

fn run_with_cache(
    image_path: &PathBuf,
    cache_path: &PathBuf,
    options: &Options,
) -> Result<bool, String> {
    let info_path = options
        .cache_info
        .as_ref()
        .ok_or("--cache-info is required with --cache")?;
    let info = CacheInfo::load(info_path)?;
    eprintln!(
        "loading iOS {} dyld_shared_cache from {}...",
        info.os_version_string(),
        cache_path.display()
    );
    let cache = LoadedSharedCache::load(cache_path, &info)?;
    eprintln!(
        "cache mapped base={:#x} size={:#x} subcaches={} maps={} bridged={} pac={} rebased={}",
        cache.base,
        cache.region_size,
        cache.subcache_count,
        cache.mapping_count,
        cache.bridged_instructions,
        cache.pac_stripped,
        cache.rebased_pointers
    );
    let backend = Backend::new(backend::Config {
        log: options.log.clone(),
        max_traps: options.max_traps,
        echo_console: !options.quiet,
    })?;
    let outcome = guest::run_dyld(
        image_path,
        &options.exe_path,
        &cache,
        &backend,
        options.max_traps,
    )?;
    let report = serde_json::json!({
        "schemaVersion": 1,
        "mode": "dyld",
        "osVersion": info.os_version_string(),
        "status": outcome.status_label(),
        "stop": harmonios_emulator::signals::stop_label(),
        "stopSignal": harmonios_emulator::signals::stop_signal(),
        "stopDetail": format!("{:#x}", harmonios_emulator::signals::stop_detail()),
        "returned": outcome.returned,
        "detail": outcome.detail,
        "elapsedMs": outcome.elapsed.as_millis() as u64,
        "traps": backend.trap_count(),
        "tlsTraps": harmonios_emulator::signals::tls_trap_count(),
        "cacheBase": format!("{:#x}", cache.base),
        "dyldEntry": format!("{:#x}", cache.dyld_entry),
        "bridged": cache.bridged_instructions,
        "pacStripped": cache.pac_stripped,
        "rebased": cache.rebased_pointers,
        "trapSites": harmonios_emulator::signals::sites().into_iter().map(|s| serde_json::json!({
            "offset": format!("{:#x}", s.guest_pc),
            "insn": format!("{:#010x}", s.instruction),
            "class": s.class,
            "count": s.count,
        })).collect::<Vec<_>>(),
        "console": backend.console_text(),
    });
    backend.flush_report(&report);
    if options.json {
        println!("{report}");
    } else {
        println!("mode       dyld (iOS {})", info.os_version_string());
        println!("status     {}", outcome.status_label());
        println!("traps      {}", backend.trap_count());
        println!("detail     {}", outcome.detail);
    }
    Ok(outcome.status == Status::Returned)
}

fn print_human(outcome: &Outcome, image: &Image, backend: &Backend) {
    println!("image      {}", image.path.display());
    println!("entry      {:#x} ({})", image.entry_address, image.entry_command);
    println!("status     {}", outcome.status_label());
    if let Some(value) = outcome.returned {
        println!("returned   {value}");
    }
    println!("fixups     {}", image.fixups);
    println!("rewrites   {}", image.rewrites.len());
    if image.arm64e {
        println!(
            "pac        {} instructions stripped (arm64e)",
            image.pac_stripped
        );
    }
    println!("traps      {}", backend.trap_count());
    if !outcome.detail.is_empty() {
        println!("detail     {}", outcome.detail);
    }
}
