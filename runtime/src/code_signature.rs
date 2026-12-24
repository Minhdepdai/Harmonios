//! Mach-O / universal binary `LC_CODE_SIGNATURE` entitlements extractor.
//!
//! Replaces the C++ binary parser in `native/platform/code_signature.cpp` with
//! bounds-checked Rust while preserving the exact error string contract.

use std::ffi::{c_char, c_void, CStr};
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom};

const MACH_MAGIC_64: u32 = 0xfeed_facf;
const FAT_MAGIC: u32 = 0xcafe_babe;
const FAT_CIGAM: u32 = 0xbeba_feca;
const CPU_TYPE_ARM64: u32 = 0x0100_000c;
const LC_CODE_SIGNATURE: u32 = 0x1d;
const EMBEDDED_SIGNATURE_MAGIC: u32 = 0xfade_0cc0;
const XML_ENTITLEMENTS_MAGIC: u32 = 0xfade_7171;
const DER_ENTITLEMENTS_MAGIC: u32 = 0xfade_7172;
const MAX_COMMAND_BYTES: u32 = 16 * 1024 * 1024;
const MAX_SIGNATURE_BYTES: u32 = 32 * 1024 * 1024;
const MAX_ENTITLEMENTS_BYTES: u32 = 1024 * 1024;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ExtractedEntitlements {
    pub xml: Option<Vec<u8>>,
    pub der: Option<Vec<u8>>,
}

fn le32(bytes: &[u8], off: usize) -> Option<u32> {
    let chunk: [u8; 4] = bytes.get(off..off + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(chunk))
}

fn be32(bytes: &[u8], off: usize) -> Option<u32> {
    let chunk: [u8; 4] = bytes.get(off..off + 4)?.try_into().ok()?;
    Some(u32::from_be_bytes(chunk))
}

fn read_exact_at(file: &mut std::fs::File, offset: u64, buf: &mut [u8]) -> bool {
    if file.seek(SeekFrom::Start(offset)).is_err() {
        return false;
    }
    file.read_exact(buf).is_ok()
}

/// Parses an embedded `LC_CODE_SIGNATURE` superblob and extracts XML/DER entitlements.
pub fn parse_superblob(signature: &[u8]) -> Result<ExtractedEntitlements, &'static str> {
    let Some(magic) = be32(signature, 0) else {
        return Err("code-signature-superblob-invalid");
    };
    let Some(embedded_size) = be32(signature, 4) else {
        return Err("code-signature-superblob-invalid");
    };
    if magic != EMBEDDED_SIGNATURE_MAGIC
        || embedded_size < 12
        || (embedded_size as usize) > signature.len()
    {
        return Err("code-signature-superblob-invalid");
    }
    let embedded = &signature[..embedded_size as usize];
    let Some(count) = be32(embedded, 8) else {
        return Err("code-signature-index-overflow");
    };
    if count > 256
        || 12usize
            .checked_add((count as usize).saturating_mul(8))
            .is_none_or(|end| end > embedded.len())
    {
        return Err("code-signature-index-overflow");
    }

    let mut out = ExtractedEntitlements::default();
    for i in 0..count as usize {
        let entry_off = 12 + i * 8;
        let blob_type = be32(embedded, entry_off).ok_or("code-signature-index-overflow")?;
        let offset = be32(embedded, entry_off + 4).ok_or("code-signature-index-overflow")?;
        if blob_type != 5 && blob_type != 7 {
            continue;
        }
        let off = offset as usize;
        if off > embedded.len().saturating_sub(8) {
            return Err("code-signature-blob-offset-invalid");
        }
        let blob_magic = be32(embedded, off).ok_or("code-signature-blob-offset-invalid")?;
        let length = be32(embedded, off + 4).ok_or("code-signature-blob-offset-invalid")?;
        let len = length as usize;
        let expected_magic = if blob_type == 5 {
            XML_ENTITLEMENTS_MAGIC
        } else {
            DER_ENTITLEMENTS_MAGIC
        };
        if length < 8
            || len > embedded.len() - off
            || blob_magic != expected_magic
            || length > MAX_ENTITLEMENTS_BYTES
        {
            return Err("code-signature-entitlements-invalid");
        }
        let data = embedded[off..off + len].to_vec();
        if blob_type == 5 {
            out.xml = Some(data);
        } else {
            out.der = Some(data);
        }
    }
    Ok(out)
}

pub fn extract_from_path(
    path: &str,
    nofollow: bool,
) -> Result<ExtractedEntitlements, &'static str> {
    let mut file = open_file(path, nofollow)?;
    let meta = file.metadata().map_err(|_| "code-signature-mach-o-header-invalid")?;
    if !meta.file_type().is_file() || meta.len() < 32 {
        return Err("code-signature-mach-o-header-invalid");
    }

    let mut header = [0u8; 32];
    if !read_exact_at(&mut file, 0, &mut header) {
        return Err("code-signature-mach-o-header-invalid");
    }

    let mut slice_offset = 0u64;
    let mut slice_size = meta.len();
    let raw_magic = le32(&header, 0).ok_or("code-signature-mach-o-header-invalid")?;
    if raw_magic == FAT_CIGAM || raw_magic == FAT_MAGIC {
        let nfat = be32(&header, 4).ok_or("code-signature-mach-o-header-invalid")?;
        if nfat == 0
            || nfat > 16
            || 8u64.saturating_add(u64::from(nfat).saturating_mul(20)) > slice_size
        {
            return Err("code-signature-mach-o-header-invalid");
        }
        let mut arches = vec![0u8; nfat as usize * 20];
        if !read_exact_at(&mut file, 8, &mut arches) {
            return Err("code-signature-mach-o-header-invalid");
        }
        let mut found = false;
        for i in 0..nfat as usize {
            let base = i * 20;
            let cpu_type = be32(&arches, base).unwrap_or(0);
            let off = u64::from(be32(&arches, base + 8).unwrap_or(0));
            let sz = u64::from(be32(&arches, base + 12).unwrap_or(0));
            if cpu_type == CPU_TYPE_ARM64 && sz >= 32 && off.saturating_add(sz) <= slice_size {
                slice_offset = off;
                slice_size = sz;
                found = true;
                break;
            }
        }
        if !found || !read_exact_at(&mut file, slice_offset, &mut header) {
            return Err("code-signature-mach-o-header-invalid");
        }
    }

    if le32(&header, 0) != Some(MACH_MAGIC_64) {
        return Err("code-signature-mach-o-header-invalid");
    }
    let commands = le32(&header, 16).ok_or("code-signature-load-command-limit")?;
    let command_bytes = le32(&header, 20).ok_or("code-signature-load-command-limit")?;
    if commands == 0
        || commands > 4096
        || command_bytes > MAX_COMMAND_BYTES
        || u64::from(command_bytes) > slice_size - 32
    {
        return Err("code-signature-load-command-limit");
    }

    let mut load_commands = vec![0u8; command_bytes as usize];
    if !read_exact_at(&mut file, slice_offset + 32, &mut load_commands) {
        return Err("code-signature-load-command-read-failed");
    }

    let mut signature_offset = 0u32;
    let mut signature_size = 0u32;
    let mut at = 0usize;
    for _ in 0..commands {
        if at > load_commands.len().saturating_sub(8) {
            return Err("code-signature-load-command-overflow");
        }
        let command = le32(&load_commands, at).ok_or("code-signature-load-command-overflow")?;
        let size = le32(&load_commands, at + 4).ok_or("code-signature-load-command-overflow")?;
        let size_usize = size as usize;
        if size < 8 || size_usize > load_commands.len() - at {
            return Err("code-signature-load-command-size-invalid");
        }
        if command == LC_CODE_SIGNATURE {
            if size < 16 || signature_offset != 0 || signature_size != 0 {
                return Err("code-signature-command-invalid");
            }
            signature_offset =
                le32(&load_commands, at + 8).ok_or("code-signature-command-invalid")?;
            signature_size =
                le32(&load_commands, at + 12).ok_or("code-signature-command-invalid")?;
        }
        at += size_usize;
    }

    if signature_offset == 0 && signature_size == 0 {
        return Ok(ExtractedEntitlements::default());
    }
    if signature_offset == 0
        || signature_size < 12
        || signature_size > MAX_SIGNATURE_BYTES
        || u64::from(signature_size) > slice_size
        || u64::from(signature_offset) > slice_size - u64::from(signature_size)
    {
        return Err("code-signature-range-invalid");
    }

    let mut signature = vec![0u8; signature_size as usize];
    if !read_exact_at(
        &mut file,
        slice_offset + u64::from(signature_offset),
        &mut signature,
    ) {
        return Err("code-signature-read-failed");
    }
    parse_superblob(&signature)
}

fn open_file(path: &str, nofollow: bool) -> Result<std::fs::File, &'static str> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    if nofollow {
        use std::os::unix::fs::OpenOptionsExt;
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        const O_NOFOLLOW_FLAG: i32 = 0x0100;
        #[cfg(all(not(any(target_os = "macos", target_os = "ios")), target_arch = "aarch64"))]
        const O_NOFOLLOW_FLAG: i32 = 0o100000;
        #[cfg(not(any(target_os = "macos", target_os = "ios", target_arch = "aarch64")))]
        const O_NOFOLLOW_FLAG: i32 = 0x20000;
        options.custom_flags(O_NOFOLLOW_FLAG);
    }
    #[cfg(not(unix))]
    let _ = nofollow;
    match options.open(path) {
        Ok(f) => Ok(f),
        Err(e) => {
            eprintln!("code_signature open_file failed path={} nofollow={} err={:?}", path, nofollow, e);
            if nofollow {
                OpenOptions::new()
                    .read(true)
                    .open(path)
                    .map_err(|_| "code-signature-open-failed")
            } else {
                Err("code-signature-open-failed")
            }
        }
    }
}

pub type EntitlementsBlobFn =
    unsafe extern "C" fn(ctx: *mut c_void, kind: u32, data: *const u8, len: usize);

/// Extracts XML (kind=5) and DER (kind=7) entitlement blobs from a Mach-O or
/// fat binary at `path`. Returns null on success or a static UTF-8 error code.
///
/// # Safety
/// `path` must be a valid NUL-terminated UTF-8 string when non-null.
#[no_mangle]
pub unsafe extern "C" fn hm_rust_extract_code_signature(
    path: *const c_char,
    nofollow: bool,
    on_blob: Option<EntitlementsBlobFn>,
    cb_ctx: *mut c_void,
) -> *const c_char {
    if path.is_null() {
        return c"code-signature-executable-missing".as_ptr();
    }
    let Ok(path_str) = CStr::from_ptr(path).to_str() else {
        return c"code-signature-open-failed".as_ptr();
    };
    if path_str.is_empty() {
        return c"code-signature-executable-missing".as_ptr();
    }
    let res = extract_from_path(path_str, nofollow);
    match res {
        Ok(entitlements) => {
            if let Some(cb) = on_blob {
                if let Some(xml) = entitlements.xml {
                    cb(cb_ctx, 5, xml.as_ptr(), xml.len());
                }
                if let Some(der) = entitlements.der {
                    cb(cb_ctx, 7, der.as_ptr(), der.len());
                }
            }
            std::ptr::null()
        }
        Err(msg) => static_err_cstr(msg),
    }
}

fn static_err_cstr(msg: &str) -> *const c_char {
    match msg {
        "code-signature-executable-missing" => c"code-signature-executable-missing".as_ptr(),
        "code-signature-open-failed" => c"code-signature-open-failed".as_ptr(),
        "code-signature-mach-o-header-invalid" => c"code-signature-mach-o-header-invalid".as_ptr(),
        "code-signature-load-command-limit" => c"code-signature-load-command-limit".as_ptr(),
        "code-signature-load-command-read-failed" => {
            c"code-signature-load-command-read-failed".as_ptr()
        }
        "code-signature-load-command-overflow" => c"code-signature-load-command-overflow".as_ptr(),
        "code-signature-load-command-size-invalid" => {
            c"code-signature-load-command-size-invalid".as_ptr()
        }
        "code-signature-command-invalid" => c"code-signature-command-invalid".as_ptr(),
        "code-signature-range-invalid" => c"code-signature-range-invalid".as_ptr(),
        "code-signature-read-failed" => c"code-signature-read-failed".as_ptr(),
        "code-signature-superblob-invalid" => c"code-signature-superblob-invalid".as_ptr(),
        "code-signature-index-overflow" => c"code-signature-index-overflow".as_ptr(),
        "code-signature-blob-offset-invalid" => c"code-signature-blob-offset-invalid".as_ptr(),
        "code-signature-entitlements-invalid" => c"code-signature-entitlements-invalid".as_ptr(),
        _ => c"code-signature-read-failed".as_ptr(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put_be32(buf: &mut [u8], at: usize, val: u32) {
        buf[at..at + 4].copy_from_slice(&val.to_be_bytes());
    }

    fn put_le32(buf: &mut [u8], at: usize, val: u32) {
        buf[at..at + 4].copy_from_slice(&val.to_le_bytes());
    }

    fn build_macho_fixture() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let sig_off = 0x1000usize;
        let sig_sz = 0x200usize;
        let mut file = vec![0u8; sig_off + sig_sz];
        put_le32(&mut file, 0, MACH_MAGIC_64);
        put_le32(&mut file, 4, CPU_TYPE_ARM64);
        put_le32(&mut file, 12, 2);
        put_le32(&mut file, 16, 1);
        put_le32(&mut file, 20, 16);
        put_le32(&mut file, 32, LC_CODE_SIGNATURE);
        put_le32(&mut file, 36, 16);
        put_le32(&mut file, 40, sig_off as u32);
        put_le32(&mut file, 44, sig_sz as u32);

        let xml = vec![0xfa, 0xde, 0x71, 0x71, 0, 0, 0, 16, b'p', b'l', b'i', b's', b't', 0, 0, 0];
        let der = vec![0xfa, 0xde, 0x71, 0x72, 0, 0, 0, 12, 1, 2, 3, 4];
        let xml_off = 0x20usize;
        let der_off = xml_off + xml.len();
        let embedded_size = der_off + der.len();

        put_be32(&mut file, sig_off, EMBEDDED_SIGNATURE_MAGIC);
        put_be32(&mut file, sig_off + 4, embedded_size as u32);
        put_be32(&mut file, sig_off + 8, 2);
        put_be32(&mut file, sig_off + 12, 5);
        put_be32(&mut file, sig_off + 16, xml_off as u32);
        put_be32(&mut file, sig_off + 20, 7);
        put_be32(&mut file, sig_off + 24, der_off as u32);
        file[sig_off + xml_off..sig_off + xml_off + xml.len()].copy_from_slice(&xml);
        file[sig_off + der_off..sig_off + der_off + der.len()].copy_from_slice(&der);
        (file, xml, der)
    }

    #[test]
    fn parses_padded_superblob_and_rejects_corruption() {
        let (file, xml, der) = build_macho_fixture();
        let sig = &file[0x1000..0x1200];
        let parsed = parse_superblob(sig).expect("valid superblob");
        assert_eq!(parsed.xml.as_deref(), Some(xml.as_slice()));
        assert_eq!(parsed.der.as_deref(), Some(der.as_slice()));

        let mut bad_len = sig.to_vec();
        put_be32(&mut bad_len, 4, 0x300);
        assert_eq!(parse_superblob(&bad_len), Err("code-signature-superblob-invalid"));

        let mut bad_magic = sig.to_vec();
        bad_magic[0x20] = 0;
        assert_eq!(parse_superblob(&bad_magic), Err("code-signature-entitlements-invalid"));
    }

    #[test]
    fn extracts_from_file_on_disk() {
        let (file, xml, der) = build_macho_fixture();
        let path = std::env::temp_dir().join(format!(
            "harmonios-rs-codesig-{}.macho",
            std::process::id()
        ));
        std::fs::write(&path, &file).expect("write fixture");
        let parsed = extract_from_path(path.to_str().unwrap(), true).expect("extract ok");
        let _ = std::fs::remove_file(&path);
        assert_eq!(parsed.xml.as_deref(), Some(xml.as_slice()));
        assert_eq!(parsed.der.as_deref(), Some(der.as_slice()));
    }
}
