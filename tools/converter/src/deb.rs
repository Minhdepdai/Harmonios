use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const AR_MAGIC: &[u8; 8] = b"!<arch>\n";
const AR_HEADER_LEN: usize = 60;
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Returns `true` when `path` is a regular file with a `.deb` extension.
pub fn is_deb_path(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("deb"))
}

/// RAII handle for an extracted `.deb` package's `.app` bundle.
/// The temporary extraction directory is cleaned up on drop.
pub struct ExtractedDeb {
    temp_root: PathBuf,
    pub app_dir: PathBuf,
    pub app_dir_name: String,
}

impl Drop for ExtractedDeb {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.temp_root);
    }
}

struct ArMember {
    name: String,
    data_offset: u64,
    data_size: u64,
}

fn parse_ar_members(file: &mut File) -> Result<Vec<ArMember>, String> {
    let file_len = file
        .metadata()
        .map_err(|e| format!("failed to stat .deb: {e}"))?
        .len();
    file.seek(SeekFrom::Start(0))
        .map_err(|e| format!("failed to seek .deb: {e}"))?;

    let mut magic = [0u8; 8];
    file.read_exact(&mut magic)
        .map_err(|e| format!("failed to read .deb ar magic: {e}"))?;
    if &magic != AR_MAGIC {
        return Err("invalid .deb archive: missing Unix ar header '!<arch>\\n'".into());
    }

    let mut members = Vec::new();
    let mut gnu_long_names: Option<Vec<u8>> = None;
    let mut pos: u64 = 8;

    while pos + AR_HEADER_LEN as u64 <= file_len {
        file.seek(SeekFrom::Start(pos))
            .map_err(|e| format!("failed to seek ar header at {pos}: {e}"))?;
        let mut hdr = [0u8; AR_HEADER_LEN];
        file.read_exact(&mut hdr)
            .map_err(|e| format!("failed to read ar header at {pos}: {e}"))?;

        if &hdr[58..60] != b"`\n" {
            return Err(format!("corrupt .deb ar header magic at offset {pos}"));
        }

        let raw_name = std::str::from_utf8(&hdr[0..16])
            .map_err(|_| format!("non-UTF8 ar member name at offset {pos}"))?
            .trim_end();
        let size_str = std::str::from_utf8(&hdr[48..58])
            .map_err(|_| format!("non-UTF8 ar member size at offset {pos}"))?
            .trim();
        let raw_size: u64 = size_str
            .parse()
            .map_err(|_| format!("invalid ar member size '{size_str}' at offset {pos}"))?;

        let payload_start = pos + AR_HEADER_LEN as u64;
        let payload_end = payload_start
            .checked_add(raw_size)
            .ok_or("ar member size overflow")?;
        if payload_end > file_len {
            return Err(format!(
                "truncated .deb ar member '{raw_name}' (end {payload_end} > file size {file_len})"
            ));
        }

        // Advance to next even-aligned header
        let next_pos = payload_end + (raw_size & 1);

        if raw_name == "//" {
            let mut table = vec![0u8; raw_size as usize];
            file.read_exact(&mut table)
                .map_err(|e| format!("failed to read GNU ar long name table: {e}"))?;
            gnu_long_names = Some(table);
            pos = next_pos;
            continue;
        }

        let (name, data_offset, data_size) = if let Some(len_str) = raw_name.strip_prefix("#1/") {
            let ext_len: u64 = len_str
                .parse()
                .map_err(|_| format!("invalid BSD ar extended name length '{len_str}'"))?;
            if ext_len > raw_size {
                return Err("BSD ar extended name exceeds member size".into());
            }
            let mut name_buf = vec![0u8; ext_len as usize];
            file.read_exact(&mut name_buf)
                .map_err(|e| format!("failed to read BSD ar extended name: {e}"))?;
            let clean = String::from_utf8_lossy(&name_buf)
                .trim_end_matches('\0')
                .to_string();
            (clean, payload_start + ext_len, raw_size - ext_len)
        } else if let Some(off_str) = raw_name.strip_prefix('/') {
            if off_str.is_empty() {
                // Symbol table ("/"), skip
                pos = next_pos;
                continue;
            }
            let off: usize = off_str
                .parse()
                .map_err(|_| format!("invalid GNU ar long name offset '{off_str}'"))?;
            let table = gnu_long_names
                .as_deref()
                .ok_or("GNU ar long name reference without '//' table")?;
            let slice = table
                .get(off..)
                .ok_or("GNU ar long name offset out of range")?;
            let end = slice
                .iter()
                .position(|&b| b == b'/' || b == b'\n')
                .unwrap_or(slice.len());
            let clean = String::from_utf8_lossy(&slice[..end]).to_string();
            (clean, payload_start, raw_size)
        } else {
            let clean = raw_name.trim_end_matches('/').to_string();
            (clean, payload_start, raw_size)
        };

        members.push(ArMember {
            name,
            data_offset,
            data_size,
        });
        pos = next_pos;
    }

    Ok(members)
}

fn find_app_bundles_in_dir(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    paths.sort();
    for p in paths {
        if p.is_dir()
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("app"))
            && p.join("Info.plist").is_file()
        {
            out.push(p);
        }
    }
}

fn find_app_bundles_recursive(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 6 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    paths.sort();
    for p in paths {
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        if ext.as_deref() == Some("app") && p.join("Info.plist").is_file() {
            out.push(p);
            continue;
        }
        if matches!(
            ext.as_deref(),
            Some("framework" | "bundle" | "storyboardc" | "lproj" | "xcassets")
        ) {
            continue;
        }
        find_app_bundles_recursive(&p, depth + 1, out);
    }
}

fn copy_dir_deref(src: &Path, dst: &Path, root_guard: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| format!("create dir {}: {e}", dst.display()))?;
    for entry in fs::read_dir(src).map_err(|e| format!("read dir {}: {e}", src.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        let meta = fs::symlink_metadata(&src_path).map_err(|e| e.to_string())?;
        if meta.file_type().is_symlink() {
            let resolved = fs::canonicalize(&src_path).map_err(|e| {
                format!(
                    "broken symlink {} in .deb: {e}",
                    src_path.display()
                )
            })?;
            if !resolved.starts_with(root_guard) {
                return Err(format!(
                    "unsafe symlink {} escaping .deb root",
                    src_path.display()
                ));
            }
            if resolved.is_dir() {
                copy_dir_deref(&resolved, &dst_path, root_guard)?;
            } else {
                fs::copy(&resolved, &dst_path).map_err(|e| {
                    format!("copy symlink target {}: {e}", resolved.display())
                })?;
            }
        } else if meta.is_dir() {
            copy_dir_deref(&src_path, &dst_path, root_guard)?;
        } else if meta.is_file() {
            fs::copy(&src_path, &dst_path).map_err(|e| {
                format!("copy {}: {e}", src_path.display())
            })?;
        }
    }
    Ok(())
}

/// Materialize internal symlinks inside `app_dir` in-place so downstream bundlers
/// (which reject raw symlinks for safety) can package the `.app` cleanly.
fn materialize_internal_symlinks(app_dir: &Path, data_root: &Path) -> Result<(), String> {
    let root_guard = fs::canonicalize(data_root).unwrap_or_else(|_| data_root.to_path_buf());
    fn walk(dir: &Path, root_guard: &Path) -> Result<(), String> {
        for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
            if meta.file_type().is_symlink() {
                let resolved = fs::canonicalize(&path).map_err(|e| {
                    format!("broken symlink {} inside .deb app bundle: {e}", path.display())
                })?;
                if !resolved.starts_with(root_guard) {
                    return Err(format!(
                        "unsafe symlink {} escaping .deb root",
                        path.display()
                    ));
                }
                fs::remove_file(&path).map_err(|e| e.to_string())?;
                if resolved.is_dir() {
                    copy_dir_deref(&resolved, &path, root_guard)?;
                } else {
                    fs::copy(&resolved, &path).map_err(|e| e.to_string())?;
                }
            } else if meta.is_dir() {
                walk(&path, root_guard)?;
            }
        }
        Ok(())
    }
    walk(app_dir, &root_guard)
}

/// If the `.deb` also ships frameworks under `Library/Frameworks/` or
/// `var/jb/Library/Frameworks/`, copy any missing ones into `<App>.app/Frameworks/`
/// so the app can resolve them without a global jailbreak filesystem.
fn merge_bundled_deb_frameworks(data_dir: &Path, app_dir: &Path) -> Result<(), String> {
    let root_guard = fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    for rel in [
        "Library/Frameworks",
        "var/jb/Library/Frameworks",
        "private/var/jb/Library/Frameworks",
    ] {
        let fw_root = data_dir.join(rel);
        if !fw_root.is_dir() {
            continue;
        }
        let app_fws = app_dir.join("Frameworks");
        for entry in fs::read_dir(&fw_root).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let src = entry.path();
            if src.is_dir()
                && src
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("framework"))
            {
                let dst = app_fws.join(entry.file_name());
                if !dst.exists() {
                    copy_dir_deref(&src, &dst, &root_guard)?;
                }
            }
        }
    }
    Ok(())
}

/// Extract an iOS jailbreak `.deb` package (`ar` archive containing `data.tar.*`)
/// into a temporary directory and locate its `.app` bundle (supporting both
/// rootful `Applications/*.app` and rootless `var/jb/Applications/*.app` layouts).
pub fn extract_deb_app(deb_path: &Path) -> Result<ExtractedDeb, String> {
    let mut file = File::open(deb_path)
        .map_err(|e| format!("failed to open .deb {}: {e}", deb_path.display()))?;
    let members = parse_ar_members(&mut file)?;

    let data_member = members
        .iter()
        .find(|m| m.name == "data.tar" || m.name.starts_with("data.tar."))
        .ok_or_else(|| {
            let names: Vec<&str> = members.iter().map(|m| m.name.as_str()).collect();
            format!(
                "invalid .deb archive {}: missing data.tar.* member (found: {})",
                deb_path.display(),
                names.join(", ")
            )
        })?;

    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp_root = std::env::temp_dir().join(format!(
        "harmonios-deb-{}-{}",
        std::process::id(),
        seq
    ));
    let _ = fs::remove_dir_all(&temp_root);
    let data_dir = temp_root.join("data");
    fs::create_dir_all(&data_dir)
        .map_err(|e| format!("failed to create .deb temp dir: {e}"))?;

    // Guard cleanup on early error
    struct CleanupOnErr(Option<PathBuf>);
    impl Drop for CleanupOnErr {
        fn drop(&mut self) {
            if let Some(p) = &self.0 {
                let _ = fs::remove_dir_all(p);
            }
        }
    }
    let mut guard = CleanupOnErr(Some(temp_root.clone()));

    let data_tar_name = Path::new(&data_member.name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("data.tar");
    let data_tar_path = temp_root.join(data_tar_name);
    {
        file.seek(SeekFrom::Start(data_member.data_offset))
            .map_err(|e| format!("failed to seek to {}: {e}", data_member.name))?;
        let mut out = File::create(&data_tar_path)
            .map_err(|e| format!("failed to write temp {}: {e}", data_tar_name))?;
        let mut limited = file.take(data_member.data_size);
        std::io::copy(&mut limited, &mut out)
            .map_err(|e| format!("failed to extract {} from .deb: {e}", data_member.name))?;
        out.flush().map_err(|e| e.to_string())?;
    }

    let tar_output = Command::new("tar")
        .arg("-xf")
        .arg(&data_tar_path)
        .arg("-C")
        .arg(&data_dir)
        .output()
        .map_err(|e| format!("failed to run `tar` to extract {data_tar_name}: {e}"))?;
    let _ = fs::remove_file(&data_tar_path);
    if !tar_output.status.success() {
        let stderr = String::from_utf8_lossy(&tar_output.stderr).trim().to_string();
        return Err(format!(
            "failed to extract {} from {}: {}",
            data_member.name,
            deb_path.display(),
            stderr
        ));
    }

    // Search standard jailbreak app locations first (rootful + rootless)
    let mut candidates = Vec::new();
    for rel in [
        "Applications",
        "var/jb/Applications",
        "private/var/jb/Applications",
        "var/containers/Bundle/Application",
    ] {
        let dir = data_dir.join(rel);
        if dir.is_dir() {
            find_app_bundles_in_dir(&dir, &mut candidates);
        }
    }
    if candidates.is_empty() {
        find_app_bundles_recursive(&data_dir, 0, &mut candidates);
    }

    if candidates.is_empty() {
        return Err(format!(
            "no iOS .app bundle found inside {} (this .deb may be a tweak/library rather than an app)",
            deb_path.display()
        ));
    }
    if candidates.len() > 1 {
        let listed: Vec<String> = candidates
            .iter()
            .filter_map(|p| p.strip_prefix(&data_dir).ok())
            .map(|p| p.display().to_string())
            .collect();
        return Err(format!(
            "multiple .app bundles found inside {}: {}",
            deb_path.display(),
            listed.join(", ")
        ));
    }

    let app_dir = candidates.remove(0);
    let app_dir_name = app_dir
        .file_name()
        .ok_or("invalid .app bundle directory name in .deb")?
        .to_string_lossy()
        .into_owned();

    materialize_internal_symlinks(&app_dir, &data_dir)?;
    merge_bundled_deb_frameworks(&data_dir, &app_dir)?;

    guard.0 = None;
    Ok(ExtractedDeb {
        temp_root,
        app_dir,
        app_dir_name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{write::GzEncoder, Compression};

    fn tar_entry(path: &str, data: &[u8]) -> Vec<u8> {
        let mut hdr = [0u8; 512];
        let name_bytes = path.as_bytes();
        hdr[..name_bytes.len()].copy_from_slice(name_bytes);
        hdr[100..108].copy_from_slice(b"0000755\0");
        hdr[108..116].copy_from_slice(b"0000000\0");
        hdr[116..124].copy_from_slice(b"0000000\0");
        let size_oct = format!("{:011o}\0", data.len());
        hdr[124..136].copy_from_slice(size_oct.as_bytes());
        hdr[136..148].copy_from_slice(b"00000000000\0");
        hdr[148..156].copy_from_slice(b"        ");
        hdr[156] = b'0';
        hdr[257..263].copy_from_slice(b"ustar\0");
        hdr[263..265].copy_from_slice(b"00");
        let cksum: u32 = hdr.iter().map(|&b| b as u32).sum();
        let cksum_str = format!("{:06o}\0 ", cksum);
        hdr[148..156].copy_from_slice(cksum_str.as_bytes());

        let mut out = hdr.to_vec();
        out.extend_from_slice(data);
        let pad = (512 - (data.len() % 512)) % 512;
        out.resize(out.len() + pad, 0);
        out
    }

    fn build_ar(members: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = AR_MAGIC.to_vec();
        for (name, data) in members {
            let hdr = format!(
                "{:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n",
                name,
                0,
                0,
                0,
                100644,
                data.len()
            );
            assert_eq!(hdr.len(), 60);
            out.extend_from_slice(hdr.as_bytes());
            out.extend_from_slice(data);
            if data.len() % 2 == 1 {
                out.push(b'\n');
            }
        }
        out
    }

    fn build_deb(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut tar_bytes = Vec::new();
        for (path, data) in entries {
            tar_bytes.extend_from_slice(&tar_entry(path, data));
        }
        tar_bytes.resize(tar_bytes.len() + 1024, 0);

        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&tar_bytes).unwrap();
        let data_gz = gz.finish().unwrap();

        build_ar(&[
            ("debian-binary", b"2.0\n"),
            ("data.tar.gz", &data_gz),
        ])
    }

    const TEST_PLIST: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key>
    <string>Demo</string>
    <key>CFBundleIdentifier</key>
    <string>com.example.demo</string>
    <key>CFBundleName</key>
    <string>Demo</string>
</dict>
</plist>
"#;

    #[test]
    fn extracts_rootful_deb_app() {
        let dir = std::env::temp_dir().join(format!("hm-deb-test-rootful-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let deb_path = dir.join("demo_rootful.deb");
        let bytes = build_deb(&[
            ("Applications/Demo.app/Info.plist", TEST_PLIST),
            ("Applications/Demo.app/Demo", b"\xcf\xfa\xed\xfe"),
        ]);
        fs::write(&deb_path, bytes).unwrap();

        let extracted = extract_deb_app(&deb_path).unwrap();
        assert_eq!(extracted.app_dir_name, "Demo.app");
        assert!(extracted.app_dir.join("Info.plist").is_file());
        assert_eq!(fs::read(extracted.app_dir.join("Demo")).unwrap(), b"\xcf\xfa\xed\xfe");
        let temp_root = extracted.temp_root.clone();
        drop(extracted);
        assert!(!temp_root.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn extracts_rootless_deb_app() {
        let dir = std::env::temp_dir().join(format!("hm-deb-test-rootless-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let deb_path = dir.join("demo_rootless.deb");
        let bytes = build_deb(&[
            ("var/jb/Applications/Demo.app/Info.plist", TEST_PLIST),
            ("var/jb/Applications/Demo.app/Demo", b"\xcf\xfa\xed\xfe"),
        ]);
        fs::write(&deb_path, bytes).unwrap();

        let extracted = extract_deb_app(&deb_path).unwrap();
        assert_eq!(extracted.app_dir_name, "Demo.app");
        assert!(extracted.app_dir.join("Info.plist").is_file());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_tweak_only_deb_without_app() {
        let dir = std::env::temp_dir().join(format!("hm-deb-test-tweak-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let deb_path = dir.join("tweak.deb");
        let bytes = build_deb(&[(
            "Library/MobileSubstrate/DynamicLibraries/Tweak.dylib",
            b"\xcf\xfa\xed\xfe",
        )]);
        fs::write(&deb_path, bytes).unwrap();

        let err = extract_deb_app(&deb_path).err().unwrap();
        assert!(err.contains("no iOS .app bundle found"), "unexpected err: {err}");
        let _ = fs::remove_dir_all(&dir);
    }
}
