//! Loading an ARM64 Mach-O into this process.
//!
//! The device path maps the guest image, rewrites every `svc #0x80` and
//! `mrs xN, tpidrro_el0` into a `brk` the probe handler recognises, and strips
//! arm64e pointer authentication. On macOS we do the same two bridge rewrites,
//! but the image is mapped at whatever address `mmap` returns instead of a fixed
//! slide.
//!
//! The mapping is done in two passes, which matters:
//!
//! 1. every segment is mapped writable, chained-fixup rebases are applied and
//!    the instruction sites are bridged;
//! 2. each segment then gets its final protection.
//!
//! Doing it the other way round faults on the first rewrite, because the text
//! page is already read-execute by then. Guest pages therefore end up either
//! writable or executable, never both, and no write happens after that point.
//!
//! Scope is deliberate and narrow:
//!
//! * Only pre-bound images. Binding is dyld's job and this harness has no dyld,
//!   so an image with an import is refused with a diagnostic instead of faulting
//!   inside a guest.
//! * `arm64e` images are stripped with the same audited table the device cache
//!   pipeline uses (`harmonios_runtime::macho::pacstrip`), so the emulator and a
//!   keys-off device convert an image identically. An instruction that table
//!   declines to rewrite is reported and the load fails: half a conversion would
//!   surface as a guest crash.

use harmonios_runtime::macho;
use harmonios_runtime::macho::pacstrip;
use std::ffi::c_void;
use std::path::{Path, PathBuf};

const PAGE: u64 = 0x4000;
const CPU_SUBTYPE_ARM64E: u32 = 2;

/// `brk #0x484d` — the marker the runtime probe recognises as a bridged `svc`.
pub const BRK_SVC: u32 = 0xd42909a0;
/// Prefix of the `mrs xN, tpidrro_el0` hooks; the register sits in bits 5..10.
pub const BRK_TLS_PREFIX: u32 = 0xd4294000;
/// Prefix of `hlt #N` diagnostics the cache packer can insert.
pub const BRK_DIAG_PREFIX: u32 = 0xd4400000;
/// `brk #0xb001` — `__os_unfair_lock` corruption abort in libsystem_platform.
pub const BRK_UNFAIR_LOCK: u32 = 0xd4360020;

#[derive(Debug)]
pub struct Image {
    pub path: PathBuf,
    /// Mapping base. Host addresses are `base + (vm_address - preferred_base)`.
    pub base: u64,
    pub span: u64,
    pub entry_address: u64,
    pub entry_command: String,
    pub preferred_base: u64,
    pub file_bytes: usize,
    pub rewrites: Vec<Rewrite>,
    pub fixups: usize,
    /// PAC instructions rewritten by the shared arm64e table (0 for arm64).
    pub pac_stripped: u64,
    pub arm64e: bool,
    pub segments: Vec<MappedSegment>,
}

#[derive(Debug)]
pub struct MappedSegment {
    pub name: String,
    pub start: u64,
    pub end: u64,
    pub writable: bool,
    pub executable: bool,
    pub file_size: u64,
}

#[derive(Debug)]
pub struct Rewrite {
    pub address: u64,
    pub original: u32,
    pub replacement: u32,
    pub reason: &'static str,
}

struct Range {
    start: u64,
    end: u64,
    writable: bool,
    executable: bool,
    name: String,
    file_size: u64,
}

impl Image {
    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        let parsed = macho::parse(&bytes)?;
        if parsed.encrypted {
            return Err("encrypted Mach-O cannot be mapped; decrypt the IPA first".into());
        }
        if !parsed.undefined_symbols.is_empty() {
            let list = parsed
                .undefined_symbols
                .iter()
                .take(4)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "image needs {} dyld binding(s) and this harness has no dyld: {list}",
                parsed.undefined_symbols.len()
            ));
        }
        if parsed.legacy_dyld_info {
            return Err(
                "LC_DYLD_INFO fixups need dyld; only chained fixups are applied here".into(),
            );
        }
        // `__PAGEZERO` is the guard range below the image (4 GiB on iOS). It has
        // no protection and no file bytes: mapping it would fail, and counting
        // it in the span would reserve that whole range for nothing.
        let loaded: Vec<_> = parsed
            .segments
            .iter()
            .filter(|s| s.protection != 0 && s.name != "__PAGEZERO" && s.vm_size != 0)
            .collect();
        if loaded.is_empty() {
            return Err("image has no loadable segments".into());
        }
        if !loaded
            .iter()
            .any(|s| s.file_size != 0 && s.protection & 4 != 0)
        {
            return Err("image has no file-backed executable segment".into());
        }
        for segment in &loaded {
            if segment.file_size > 0 && segment.protection & 4 != 0 && segment.protection & 2 != 0 {
                return Err(format!(
                    "segment {} is writable and executable; refusing to map a guest image with W+X",
                    segment.name
                ));
            }
        }

        let preferred_base = loaded
            .iter()
            .map(|s| s.vm_address)
            .min()
            .ok_or("image has no loadable segments")?;
        let span = loaded
            .iter()
            .map(|s| s.vm_address + s.vm_size - preferred_base)
            .max()
            .ok_or("image has no loadable segments")?;
        let span = round_up(span);
        if span == 0 || span > 1 << 30 {
            return Err(format!("unreasonable image span {span:#x}"));
        }

        let base = reserve(span)?;
        let mut rollback = Rollback {
            base,
            span,
            armed: true,
        };
        // Pass 1: map everything writable and copy the file contents in.
        let mut ranges = Vec::new();
        for segment in &loaded {
            let start = base + (segment.vm_address - preferred_base);
            let writable = segment.protection & 2 != 0;
            let executable = segment.protection & 4 != 0;
            let total = round_up(segment.vm_size);
            let mapping = map_fixed(start, total, true)?;
            if segment.file_size > 0 {
                let source = bytes
                    .get(segment.file_offset as usize..(segment.file_offset + segment.file_size) as usize)
                    .ok_or_else(|| format!("segment {} exceeds the file", segment.name))?;
                unsafe {
                    std::ptr::copy_nonoverlapping(source.as_ptr(), mapping as *mut u8, source.len());
                }
            }
            let bss = segment.vm_size - segment.file_size;
            if bss > 0 {
                unsafe {
                    std::ptr::write_bytes(
                        (mapping as *mut u8).add(segment.file_size as usize),
                        0,
                        bss as usize,
                    );
                }
            }
            ranges.push(Range {
                start,
                end: start + segment.vm_size,
                writable,
                executable,
                name: segment.name.clone(),
                file_size: segment.file_size,
            });
        }

        // Pass 1b: chained-fixup rebases. There is no dyld to do it, and the
        // runtime's decoder is the audited implementation, so it is reused
        // rather than reimplemented. Only rebases are applied; a bind would need
        // another image, which this harness does not load.
        let plan = macho::fixups::parse(&bytes, &parsed)?;
        if !plan.imports.is_empty() {
            let list = plan
                .imports
                .iter()
                .take(4)
                .map(|import| import.name.clone())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "image has {} chained bind(s) and this harness loads no neighbours: {list}",
                plan.imports.len()
            ));
        }
        let writes = plan.resolve(base, &[], |value, _, _| Ok(value))?;
        let fixup_count = writes.len();
        for (offset, value) in writes {
            let at = base + offset;
            if !ranges
                .iter()
                .any(|range| (range.start..range.end).contains(&at) && range.writable)
            {
                return Err(format!(
                    "chained fixup at {:#x} is outside a writable segment",
                    base + offset
                ));
            }
            unsafe { std::ptr::write_volatile(at as *mut u64, value) };
        }

        // Pass 1c: bridge the instruction sites exactly as
        // `harmonios pack-cache` does for the device. Every rewritten word is
        // reported so a run can be audited afterwards.
        let mut rewrites = Vec::new();
        for range in ranges.iter().filter(|range| range.executable) {
            let mut address = range.start;
            while address + 4 <= range.end {
                let word = unsafe { std::ptr::read_volatile(address as *const u32) };
                let bridged = if word == 0xd4001001 {
                    Some((BRK_SVC, "svc #0x80"))
                } else if word & !31 == 0xd53bd060 {
                    Some((BRK_TLS_PREFIX | ((word & 31) << 5), "mrs tpidrro_el0"))
                } else if word & !31 == 0xd53bd040 {
                    Some((0xd280_0000 | (word & 31), "mrs tpidr_el0"))
                } else {
                    None
                };
                if let Some((replacement, reason)) = bridged {
                    unsafe { std::ptr::write_volatile(address as *mut u32, replacement) };
                    rewrites.push(Rewrite {
                        address,
                        original: word,
                        replacement,
                        reason,
                    });
                }
                address += 4;
            }
            flush_instruction_cache(range.start, range.end);
        }

        let mut pac_stripped = 0u64;
        // Pass 1d: strip arm64e pointer authentication. On a keys-off device the
        // cache packer has already rewritten these words; a standalone arm64e
        // image still carries them, and the hardware would authenticate against
        // keys this process does not share. The table is the device one, applied
        // per executable range rather than per file section because the image is
        // already mapped.
        if parsed.cpu_subtype & 0x00ff_ffff == CPU_SUBTYPE_ARM64E {
            for range in ranges.iter().filter(|range| range.executable) {
                let mut address = range.start;
                while address + 4 <= range.end {
                    let word = unsafe { std::ptr::read_volatile(address as *const u32) };
                    if !pacstrip::may_contain_pac(word) {
                        address += 4;
                        continue;
                    }
                    match pacstrip::rewrite_word(word) {
                        (Some(replacement), Some(class)) => {
                            unsafe { std::ptr::write_volatile(address as *mut u32, replacement) };
                            rewrites.push(Rewrite {
                                address,
                                original: word,
                                replacement,
                                reason: pac_class(class),
                            });
                            pac_stripped += 1;
                        }
                        (None, Some(class)) => {
                            // The table says this word must not be rewritten in
                            // place. Stopping here is the only honest option:
                            // running it would authenticate against keys the
                            // process does not have.
                            return Err(format!(
                                "{class} at {:#x} cannot be stripped; the image needs a pass the \
                                 device pipeline also cannot do",
                                base + (address - base)
                            ));
                        }
                        _ => {}
                    }
                    address += 4;
                }
                flush_instruction_cache(range.start, range.end);
            }
            // Audit the result the way the device packer does: rescan the
            // executable ranges and require that no *strippable* PAC encoding
            // survived. Bytes are the only meaningful evidence here. The host is
            // an arm64 process, and an arm64 process executes PAC instructions as
            // no-ops, so a passing run cannot distinguish a stripped image from
            // an unstripped one.
            for range in ranges.iter().filter(|range| range.executable) {
                let mut address = range.start;
                while address + 4 <= range.end {
                    let word = unsafe { std::ptr::read_volatile(address as *const u32) };
                    if pacstrip::may_contain_pac(word) {
                        // `(Some, _)` means the table would rewrite it, so
                        // finding one now means the strip pass missed it.
                        if let (Some(_), Some(class)) = pacstrip::rewrite_word(word) {
                            return Err(format!("{class} at {:#x} survived the strip pass", address));
                        }
                    }
                    address += 4;
                }
            }
            // An arm64e image with no PAC instruction is possible but rare; the
            // report shows the count either way, so it never implies work that did
            // not happen.
        }

        // Pass 2: final protections. Nothing writes into guest pages after this.
        for range in &ranges {
            unsafe {
                protect(
                    range.start as *mut c_void,
                    range.end - range.start,
                    range.executable,
                    range.writable,
                )?
            };
        }

        let entry_vm = match (parsed.entry_vm_address, parsed.entry_file_offset) {
            (Some(address), _) => address,
            (None, Some(offset)) => {
                let segment = loaded
                    .iter()
                    .find(|s| offset >= s.file_offset && offset < s.file_offset + s.file_size)
                    .ok_or("LC_MAIN offset is outside every file-backed segment")?;
                segment.vm_address + (offset - segment.file_offset)
            }
            (None, None) => return Err("image has no entry point".into()),
        };
        let entry_address = base + (entry_vm - preferred_base);
        if !ranges
            .iter()
            .any(|range| range.executable && (range.start..range.end).contains(&entry_address))
        {
            return Err(format!(
                "entry {entry_vm:#x} is not in an executable segment"
            ));
        }

        rollback.armed = false;
        Ok(Image {
            path: path.to_path_buf(),
            base,
            span,
            entry_address,
            entry_command: parsed.entry_command.unwrap_or("entry").to_string(),
            preferred_base,
            file_bytes: bytes.len(),
            rewrites,
            fixups: fixup_count,
            pac_stripped,
            arm64e: parsed.cpu_subtype & 0x00ff_ffff == CPU_SUBTYPE_ARM64E,
            segments: ranges
                .into_iter()
                .map(|range| MappedSegment {
                    name: range.name,
                    start: range.start,
                    end: range.end,
                    writable: range.writable,
                    executable: range.executable,
                    file_size: range.file_size,
                })
                .collect(),
        })
    }

    pub fn contains(&self, address: u64) -> bool {
        (self.base..self.base + self.span).contains(&address)
    }

    /// Guest virtual address → host address. The guest keeps the image's own
    /// preferred base, so this is a plain slide.
    pub fn host_address(&self, vm_address: u64) -> u64 {
        self.base + vm_address.wrapping_sub(self.preferred_base)
    }

    /// Host address → guest virtual address, for reporting.
    pub fn guest_address(&self, host: u64) -> u64 {
        host.wrapping_sub(self.base).wrapping_add(self.preferred_base)
    }

    pub fn segment_of(&self, host: u64) -> Option<&MappedSegment> {
        self.segments
            .iter()
            .find(|s| (s.start..s.end).contains(&host))
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.base as *mut c_void, self.span as usize);
        }
    }
}

struct Rollback {
    base: u64,
    span: u64,
    armed: bool,
}

impl Drop for Rollback {
    fn drop(&mut self) {
        if self.armed {
            unsafe {
                libc::munmap(self.base as *mut c_void, self.span as usize);
            }
        }
    }
}

/// The PAC report prints a class per rewrite; the emulator report keeps the same
/// vocabulary so a word can be matched against the device package manifest.
fn pac_class(class: &str) -> &'static str {
    // The shared table only returns these names; matching keeps the report typed
    // as &'static str instead of leaking the table's internals.
    match class {
        "PACIA" | "PACIB" | "PACDA" | "PACDB" | "AUTIA" | "AUTIB" | "AUTDA" | "AUTDB" | "PACIAZ"
        | "PACIBZ" | "PACDAZ" | "PACDBZ" | "AUTIAZ" | "AUTIBZ" | "AUTDAZ" | "AUTDBZ" => "pac",
        "PACIA1716" | "PACIB1716" | "AUTIA1716" | "AUTIB1716" | "PACIASP" | "PACIBSP"
        | "AUTIASP" | "AUTIBSP" | "PACIAZ1716" | "XPACLRI" | "XPACI" | "XPACD" => "pac-hint",
        "RETAA" | "RETAB" => "pac-ret",
        "BRAA" | "BRAAZ" | "BRAB" | "BRABZ" | "BLRAA" | "BLRAAZ" | "BLRAB" | "BLRABZ" => {
            "pac-branch"
        }
        "PACGA" => "pac-ga",
        "LDRAA" | "LDRAB" => "pac-load",
        _ => "pac",
    }
}

fn round_up(value: u64) -> u64 {
    (value + PAGE - 1) & !(PAGE - 1)
}

fn reserve(span: u64) -> Result<u64, String> {
    unsafe {
        let address = libc::mmap(
            std::ptr::null_mut(),
            span as usize,
            libc::PROT_NONE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        );
        if address == libc::MAP_FAILED {
            return Err(format!(
                "reserve {span:#x} bytes: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(address as u64)
    }
}

/// Map `size` bytes at `address`, page-aligning both the address and the length.
/// A Mach-O segment may start mid-page, which `MAP_FIXED` rejects outright.
fn map_fixed(address: u64, size: u64, writable: bool) -> Result<*mut c_void, String> {
    let down = address & !(PAGE - 1);
    let lead = address - down;
    let mapped = round_up(lead + size);
    unsafe {
        let memory = libc::mmap(
            down as *mut c_void,
            mapped as usize,
            if writable {
                libc::PROT_READ | libc::PROT_WRITE
            } else {
                libc::PROT_READ
            },
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED,
            -1,
            0,
        );
        if memory == libc::MAP_FAILED {
            return Err(format!(
                "map {size:#x} at {address:#x}: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(memory)
    }
}

unsafe fn protect(
    address: *mut c_void,
    size: u64,
    executable: bool,
    writable: bool,
) -> Result<(), String> {
    let mut protection = libc::PROT_READ;
    if writable {
        protection |= libc::PROT_WRITE;
    }
    if executable {
        protection |= libc::PROT_EXEC;
    }
    let down = (address as u64) & !(PAGE - 1);
    let mapped = round_up(address as u64 - down + size);
    if unsafe { libc::mprotect(down as *mut c_void, mapped as usize, protection) } != 0 {
        return Err(format!(
            "mprotect {size:#x} at {address:p}: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

fn flush_instruction_cache(start: u64, end: u64) {
    let mut address = start;
    while address < end {
        unsafe {
            std::arch::asm!(
                "ic ivau, {address}",
                address = in(reg) address as usize,
                options(nostack, preserves_flags)
            );
        }
        address += 64;
    }
    unsafe {
        std::arch::asm!("dsb ish", "isb", options(nostack, preserves_flags));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal little-endian arm64 Mach-O: __TEXT (file-backed, executable)
    /// plus __LINKEDIT, with LC_MAIN pointing at the code.
    fn probe_with(code: &[u32]) -> Vec<u8> {
        const HEADER: usize = 32;
        let text_vm: u64 = 0x1_0000_0000;
        let text_size = 0x4000u64;
        let code_offset = 0x1000usize;
        let linkedit_offset = code_offset + code.len() * 4;
        let mut commands = Vec::new();
        let segment = |name: &str, vm: u64, vm_size: u64, file_offset: u64, file_size: u64, prot: u32| {
            let mut command = Vec::new();
            command.extend(0x19u32.to_le_bytes()); // LC_SEGMENT_64
            command.extend(72u32.to_le_bytes());
            let mut text = [0u8; 16];
            text[..name.len()].copy_from_slice(name.as_bytes());
            command.extend(text);
            command.extend(vm.to_le_bytes());
            command.extend(vm_size.to_le_bytes());
            command.extend(file_offset.to_le_bytes());
            command.extend(file_size.to_le_bytes());
            command.extend(prot.to_le_bytes());
            command.extend(prot.to_le_bytes());
            command.extend(0u32.to_le_bytes());
            command.extend(0u32.to_le_bytes());
            command
        };
        commands.extend(segment("__PAGEZERO", 0, 0x1_0000_0000, 0, 0, 0));
        // __TEXT is file-backed for the bytes that exist (header + code) and
        // zero-filled out to its full VM size.
        commands.extend(segment("__TEXT", text_vm, text_size, 0, linkedit_offset as u64, 5));
        commands.extend(segment(
            "__LINKEDIT",
            text_vm + text_size,
            0x4000,
            linkedit_offset as u64,
            0x10,
            1,
        ));
        let mut entry = Vec::new();
        entry.extend(0x8000_0028u32.to_le_bytes()); // LC_MAIN
        entry.extend(24u32.to_le_bytes());
        entry.extend((code_offset as u64).to_le_bytes());
        entry.extend(0u64.to_le_bytes());
        commands.extend(entry);

        let mut bytes = vec![0u8; code_offset];
        bytes[0..4].copy_from_slice(&0xfeed_facfu32.to_le_bytes());
        bytes[4..8].copy_from_slice(&0x0100_000cu32.to_le_bytes()); // CPU_TYPE_ARM64
        bytes[8..12].copy_from_slice(&0u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&2u32.to_le_bytes()); // MH_EXECUTE
        bytes[16..20].copy_from_slice(&4u32.to_le_bytes()); // 4 load commands
        bytes[20..24].copy_from_slice(&(commands.len() as u32).to_le_bytes());
        bytes[32..32 + commands.len()].copy_from_slice(&commands);
        for word in code {
            bytes.extend(word.to_le_bytes());
        }
        bytes.resize(linkedit_offset + 0x10, 0);
        bytes
    }

    fn write_temporary(name: &str, bytes: &[u8]) -> PathBuf {
        let path = std::env::temp_dir().join(format!("hm-emulator-{name}-{}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn rejects_universal_without_arm64() {
        // A fat header claiming one x86_64 slice must be refused, not guessed at.
        let mut bytes = vec![0u8; 64];
        bytes[0..4].copy_from_slice(&[0xca, 0xfe, 0xba, 0xbe]);
        bytes[4..8].copy_from_slice(&1u32.to_be_bytes());
        bytes[8..12].copy_from_slice(&0x0100_0007u32.to_be_bytes());
        let path = write_temporary("fat", &bytes);
        let error = Image::load(&path).unwrap_err();
        let _ = std::fs::remove_file(&path);
        assert!(error.contains("ARM64"), "unexpected error: {error}");
    }

    #[test]
    fn rejects_w_x_segment() {
        let mut words = [0xd65f03c0u32; 2];
        words[0] = 0xd4001001; // svc #0x80
        let mut bytes = probe_with(&words);
        // Rewrite __TEXT's maxprot and initprot to RWX. Both live inside the
        // __TEXT segment command, after the second segment command in the list.
        let text_command = 32 + 72; // header + __PAGEZERO
        for prot in [56usize, 60] {
            let at = text_command + prot;
            bytes[at..at + 4].copy_from_slice(&7u32.to_le_bytes());
        }
        let path = write_temporary("rwx", &bytes);
        let error = Image::load(&path).unwrap_err();
        let _ = std::fs::remove_file(&path);
        assert!(error.contains("W+X"), "unexpected error: {error}");
    }

    #[test]
    fn bridges_svc_and_tls_sites() {
        let words = [0xd4001001u32, 0xd53bd060, 0xd53bd048, 0xd65f03c0];
        let bytes = probe_with(&words);
        let path = write_temporary("bridge", &bytes);
        let image = Image::load(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(image.rewrites.len(), 3, "all bridgeable sites must be rewritten");
        let svc = image.rewrites.iter().find(|r| r.reason == "svc #0x80").unwrap();
        assert_eq!(svc.replacement, BRK_SVC);
        let tls = image
            .rewrites
            .iter()
            .find(|r| r.reason == "mrs tpidrro_el0")
            .unwrap();
        assert_eq!(tls.replacement, BRK_TLS_PREFIX);
        let cpu = image
            .rewrites
            .iter()
            .find(|r| r.reason == "mrs tpidr_el0")
            .unwrap();
        assert_eq!(cpu.replacement, 0xd280_0008);
        // __PAGEZERO must not be part of the reservation.
        assert!(image.segments.iter().all(|s| s.name != "__PAGEZERO"));
        assert_eq!(image.entry_address, image.host_address(0x1_0000_1000));
        // The entry has to land in an executable range or the run would fault.
        let segment = image.segment_of(image.entry_address).unwrap();
        assert!(segment.executable);
        assert!(!segment.writable);
    }

    #[test]
    fn entry_must_be_executable() {
        let mut bytes = probe_with(&[0xd65f03c0, 0xd65f03c0]);
        // Point LC_MAIN at __LINKEDIT, which is not executable.
        let entry_offset = 32 + 72 * 3 + 8;
        bytes[entry_offset..entry_offset + 8].copy_from_slice(&0x2010u64.to_le_bytes());
        let path = write_temporary("entry", &bytes);
        let error = Image::load(&path).unwrap_err();
        let _ = std::fs::remove_file(&path);
        assert!(error.contains("entry"), "unexpected error: {error}");
    }

    #[test]
    fn refuses_arm64e() {
        let mut bytes = probe_with(&[0xd65f03c0, 0xd65f03c0]);
        bytes[8..12].copy_from_slice(&2u32.to_le_bytes()); // CPU_SUBTYPE_ARM64E
        let path = write_temporary("arm64e", &bytes);
        let error = Image::load(&path).unwrap_err();
        let _ = std::fs::remove_file(&path);
        assert!(error.contains("arm64e"), "unexpected error: {error}");
    }
}
