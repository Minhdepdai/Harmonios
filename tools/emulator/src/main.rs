//! `hm-emulator` — run an ARM64 iOS Mach-O image on the macOS host.
//!
//! This is the macOS side of the Harmonios host-backend split described in
//! `docs/architecture-review-2026-10-30.md`. It does not reimplement the Darwin
//! kernel: every syscall and Mach trap goes through `harmonios_runtime`, the
//! same Rust crate the device runtime uses. The emulator supplies only the
//! pieces that are genuinely host specific:
//!
//! * mapping and entering an ARM64 Mach-O in this process,
//! * rewriting the instructions that cannot run natively here,
//! * catching the resulting traps and feeding them to the Rust dispatcher,
//! * the host callbacks (memory, clock, console, files) and the frame pipe.
//!
//! A run is headless: guest output goes to a log and the report.

use harmonios_emulator::backend::{self, Backend};
use harmonios_emulator::guest::{self, Outcome, Status};
use harmonios_emulator::image::Image;
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
hm-emulator — run an ARM64 iOS Mach-O image on the macOS host

USAGE:
    hm-emulator <image> [options]

OPTIONS:
    --log <path>          Write the run report and console output here.
    --max-traps <n>       Stop after n Darwin traps (default: 2000000).
    --exit-code <n>       Expect this guest return value; non-zero fails the run.
    --json                Print the run report as JSON on stdout.
    --quiet               Do not echo guest console output to stderr.

The image must be a little-endian ARM64 Mach-O executable with no required
dyld binding; `svc #0x80` and `mrs xN, tpidrro_el0` sites are bridged to traps
the way `harmonios pack-cache` bridges them on the device path.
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
            "--log" => value("--log").map(|v| options.log = Some(PathBuf::from(v))),
            "--max-traps" => value("--max-traps").and_then(|v| {
                v.parse().map(|n| options.max_traps = n).map_err(|e| format!("--max-traps: {e}"))
            }),
            "--exit-code" => value("--exit-code").and_then(|v| {
                v.parse().map(|n| options.expect_exit = Some(n)).map_err(|e| format!("--exit-code: {e}"))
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
    match run(&path, &options) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

struct Options {
    log: Option<PathBuf>,
    max_traps: u64,
    expect_exit: Option<i32>,
    json: bool,
    quiet: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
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
        println!("pac        {} instructions stripped (arm64e)", image.pac_stripped);
    }
    println!("traps      {}", backend.trap_count());
    if !outcome.detail.is_empty() {
        println!("detail     {}", outcome.detail);
    }
}
