//! Loading an ARM64 / ARM64E Mach-O into the current POSIX host process.
//!
//! Two-pass mapping:
//! 1. Every loadable segment is mapped writable, chained-fixup rebases are
//!    applied, `svc #0x80` / `mrs tpidrro_el0` / `mrs tpidr_el0` sites are
//!    bridged, and `arm64e` PAC instructions are stripped using the shared
//!    `harmonios_format::macho::pacstrip` table.
//! 2. Each segment receives its final protection so no guest page remains W+X.

use crate::host::memory::{flush_instruction_cache, map_fixed, protect, reserve, round_up_page};
use crate::host::{bridge_instruction, pac_class};
use crate::macho;
use crate::macho::pacstrip;
use std::ffi::c_void;
use std::path::{Path, PathBuf};

const CPU_SUBTYPE_ARM64E: u32 = 2;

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
        let span = round_up_page(span);
        if span == 0 || span > 1 << 30 {
            return Err(format!("unreasonable image span {span:#x}"));
        }

        let base = reserve(span)?;
        let mut rollback = Rollback {
            base,
            span,
            armed: true,
        };
        let mut ranges = Vec::new();
        for segment in &loaded {
            let start = base + (segment.vm_address - preferred_base);
            let writable = segment.protection & 2 != 0;
            let executable = segment.protection & 4 != 0;
            let total = round_up_page(segment.vm_size);
            let mapping = map_fixed(start, total, true)?;
            if segment.file_size > 0 {
                let source = bytes
                    .get(
                        segment.file_offset as usize
                            ..(segment.file_offset + segment.file_size) as usize,
                    )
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

        let mut rewrites = Vec::new();
        for range in ranges.iter().filter(|range| range.executable) {
            let mut address = range.start;
            while address + 4 <= range.end {
                let word = unsafe { std::ptr::read_volatile(address as *const u32) };
                if let Some((replacement, reason)) = bridge_instruction(word) {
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
        let is_arm64e = parsed.cpu_subtype & 0x00ff_ffff == CPU_SUBTYPE_ARM64E;
        if is_arm64e {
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
                            return Err(format!(
                                "{class} at {address:#x} cannot be stripped; the image needs a pass \
                                 the device pipeline also cannot do"
                            ));
                        }
                        _ => {}
                    }
                    address += 4;
                }
                flush_instruction_cache(range.start, range.end);
            }
            for range in ranges.iter().filter(|range| range.executable) {
                let mut address = range.start;
                while address + 4 <= range.end {
                    let word = unsafe { std::ptr::read_volatile(address as *const u32) };
                    if pacstrip::may_contain_pac(word) {
                        if let (Some(_), Some(class)) = pacstrip::rewrite_word(word) {
                            return Err(format!(
                                "{class} at {address:#x} survived the strip pass"
                            ));
                        }
                    }
                    address += 4;
                }
            }
        }

        for range in &ranges {
            unsafe {
                protect(
                    range.start as *mut c_void,
                    range.end - range.start,
                    range.executable,
                    range.writable,
                )?;
            }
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
            arm64e: is_arm64e,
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

    /// Guest virtual address -> host address.
    pub fn host_address(&self, vm_address: u64) -> u64 {
        self.base + vm_address.wrapping_sub(self.preferred_base)
    }

    /// Host address -> guest virtual address.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{BRK_SVC, BRK_TLS_PREFIX};

    fn probe_with(code: &[u32]) -> Vec<u8> {
        let text_vm: u64 = 0x1_0000_0000;
        let text_size = 0x4000u64;
        let code_offset = 0x1000usize;
        let linkedit_offset = code_offset + code.len() * 4;
        let mut commands = Vec::new();
        let segment = |name: &str,
                       vm: u64,
                       vm_size: u64,
                       file_offset: u64,
                       file_size: u64,
                       prot: u32| {
            let mut command = Vec::new();
            command.extend(0x19u32.to_le_bytes());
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
        entry.extend(0x8000_0028u32.to_le_bytes());
        entry.extend(24u32.to_le_bytes());
        entry.extend((code_offset as u64).to_le_bytes());
        entry.extend(0u64.to_le_bytes());
        commands.extend(entry);

        let mut bytes = vec![0u8; code_offset];
        bytes[0..4].copy_from_slice(&0xfeed_facfu32.to_le_bytes());
        bytes[4..8].copy_from_slice(&0x0100_000cu32.to_le_bytes());
        bytes[8..12].copy_from_slice(&0u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&2u32.to_le_bytes());
        bytes[16..20].copy_from_slice(&4u32.to_le_bytes());
        bytes[20..24].copy_from_slice(&(commands.len() as u32).to_le_bytes());
        bytes[32..32 + commands.len()].copy_from_slice(&commands);
        for word in code {
            bytes.extend(word.to_le_bytes());
        }
        bytes.resize(linkedit_offset + 0x10, 0);
        bytes
    }

    fn write_temporary(name: &str, bytes: &[u8]) -> PathBuf {
        let path = std::env::temp_dir().join(format!("hm-host-{name}-{}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn rejects_universal_without_arm64() {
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
        let mut words = [0xd65f_03c0u32; 2];
        words[0] = 0xd400_1001;
        let mut bytes = probe_with(&words);
        let text_command = 32 + 72;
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
        let words = [0xd400_1001u32, 0xd53b_d060, 0xd53b_d048, 0xd65f_03c0];
        let bytes = probe_with(&words);
        let path = write_temporary("bridge", &bytes);
        let image = Image::load(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(image.rewrites.len(), 3);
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
        assert!(image.segments.iter().all(|s| s.name != "__PAGEZERO"));
        assert_eq!(image.entry_address, image.host_address(0x1_0000_1000));
        let segment = image.segment_of(image.entry_address).unwrap();
        assert!(segment.executable);
        assert!(!segment.writable);
    }

    #[test]
    fn entry_must_be_executable() {
        let mut bytes = probe_with(&[0xd65f_03c0, 0xd65f_03c0]);
        let entry_offset = 32 + 72 * 3 + 8;
        bytes[entry_offset..entry_offset + 8].copy_from_slice(&0x2010u64.to_le_bytes());
        let path = write_temporary("entry", &bytes);
        let error = Image::load(&path).unwrap_err();
        let _ = std::fs::remove_file(&path);
        assert!(error.contains("entry"), "unexpected error: {error}");
    }

    #[test]
    fn strips_arm64e_pac_instructions() {
        // pacibsp, autibsp, retab
        let words = [0xd503_237fu32, 0xd503_23ff, 0xd65f_0fff];
        let mut bytes = probe_with(&words);
        bytes[8..12].copy_from_slice(&2u32.to_le_bytes()); // CPU_SUBTYPE_ARM64E
        let path = write_temporary("arm64e", &bytes);
        let image = Image::load(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(image.arm64e);
        assert_eq!(image.pac_stripped, 3);
        assert!(image.rewrites.iter().any(|r| r.reason == "pac-ret"));
        assert!(image.rewrites.iter().any(|r| r.reason == "pac-hint"));
    }
}
