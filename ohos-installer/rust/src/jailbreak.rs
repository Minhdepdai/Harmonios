//! Opt-in Procursus rootless bootstrap, Sileo, and tweak-injection management
//! for Harmonios, mirroring iDroid's rootless jailbreak architecture
//! (`SileoDownload.java`, `SileoBootstrap.java`, `tools/fwprep/sileo.go`,
//! `tools/fwprep/pkgjobs.go`).
//!
//! Neither the Procursus bootstrap nor Sileo is bundled with Harmonios or
//! `ohos-installer`: when the user opts in, they are downloaded from their
//! upstream projects, verified by exact byte size and SHA-256, assembled into
//! a `/private/var/jb` archive, and deployed into the Harmonios `ios-root`.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const SILEO_BUNDLE_ID: &str = "org.coolstar.SileoStore";
pub const CUSTOM_SILEO_DEB_NAME: &str = "sileo-local.deb";
pub const PACKAGE_JOB_KEY_PREFIX: &str = "/System/Library/LaunchDaemons/fun.oboard.harmonios.package.";
pub const JAILBREAK_CONFIG_REL: &str = "System/Library/Caches/harmonios/jailbreak.json";
pub const TWEAK_DAEMONS_REL: &str = "System/Library/Caches/harmonios/tweak-daemons";
pub const LAUNCHD_PLIST_REL: &str = "System/Library/xpc/launchd.plist";

const PACKAGE_JOB_MAX_SIZE: usize = 1 << 20;
const TWEAK_DAEMONS_MAX: usize = 64;
const TWEAK_DAEMON_NAME_MAX: usize = 48;
/// HarmonyOS HMFS / app sandbox forbids POSIX `symlink()` and `link()` (`EPERM`).
/// Harmonios interprets regular files prefixed with this magic as guest symlinks
/// (matching `tools/converter/src/toolkit/ipsw_fs.rs::HM_VIRTUAL_SYMLINK_MAGIC`).
const HM_VIRTUAL_SYMLINK_MAGIC: &[u8; 12] = b"\x7fHMSYMLINK1\n";

#[derive(Clone, Copy, Debug)]
pub struct SileoInput {
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
    pub url: &'static str,
}

/// Pinned upstream rootless Procursus bootstrap and Sileo release artifacts
/// (identical to iDroid's `tools/fwprep/sileo.go`).
pub const SILEO_INPUTS: [SileoInput; 2] = [
    SileoInput {
        name: "bootstrap-iphoneos-arm64.tar.zst",
        size: 20_772_810,
        sha256: "8354c3aa1ecdad8ebc47d9a76dfca6f830a2b757278068bd33b98bf1d638a9cb",
        url: "https://apt.procurs.us/bootstraps/1900/bootstrap-iphoneos-arm64.tar.zst",
    },
    SileoInput {
        name: "org.coolstar.sileo_2.5.1_iphoneos-arm64.deb",
        size: 2_909_972,
        sha256: "8e3c90e5a7d32f4ca207a0ac30d3cfa8a13dca86a2b4e11cb3f9e5c68d7bc97a",
        url: "https://github.com/Sileo/Sileo/releases/download/2.5.1/org.coolstar.sileo_2.5.1_iphoneos-arm64.deb",
    },
];

/// Snapshot status exposed to the ArkTS UI.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JailbreakStatus {
    pub sileo_enabled: bool,
    pub tweaks_enabled: bool,
    pub bootstrap_installed: bool,
    pub downloads_ready: bool,
    pub sileo_app_installed: bool,
    pub local_sileo_deb_ready: bool,
}

/// Boot config written to `ios-root/System/Library/Caches/harmonios/jailbreak.json`
/// so the Harmonios simulator runtime honors the opt-in flags on next boot.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct JailbreakBootConfig {
    pub sileo_enabled: bool,
    pub tweaks_enabled: bool,
}

#[derive(Clone, Debug, Default)]
pub struct BuildTarSummary {
    pub bootstrap_entries: usize,
    pub sileo_entries: usize,
}

pub fn downloads_dir(files_dir: &Path) -> PathBuf {
    files_dir.join("sileo-download")
}

pub fn local_sileo_deb_path(dir: &Path) -> Option<PathBuf> {
    let custom = dir.join(CUSTOM_SILEO_DEB_NAME);
    if custom.is_file() {
        return Some(custom);
    }
    let pinned = dir.join(SILEO_INPUTS[1].name);
    if fs::metadata(&pinned)
        .map(|m| m.is_file() && m.len() == SILEO_INPUTS[1].size)
        .unwrap_or(false)
    {
        return Some(pinned);
    }
    None
}

/// Validate and stage a user-selected local `Sileo.deb` into `dir` so users
/// without GitHub access never need to download Sileo from GitHub.
pub fn stage_local_sileo_deb(src_path: &Path, dir: &Path) -> Result<PathBuf, String> {
    let (control, _data) = parse_deb_members(src_path)?;
    let stanza = extract_deb_control_stanza(control)?;
    if !stanza.contains("Package:") {
        return Err("所选 .deb 缺少有效的 control 元数据".into());
    }
    fs::create_dir_all(dir)
        .map_err(|e| format!("创建目录 {} 失败: {e}", dir.display()))?;
    let dst = dir.join(CUSTOM_SILEO_DEB_NAME);
    fs::copy(src_path, &dst)
        .map_err(|e| format!("复制本地 Sileo.deb 失败: {e}"))?;
    Ok(dst)
}

pub fn downloads_ready(dir: &Path) -> bool {
    let boot_ok = fs::metadata(dir.join(SILEO_INPUTS[0].name))
        .map(|m| m.is_file() && m.len() == SILEO_INPUTS[0].size)
        .unwrap_or(false);
    dir.join("ready").is_file() && boot_ok
}

pub fn reject_downloads(dir: &Path) {
    let _ = fs::remove_file(dir.join("ready"));
}

pub fn clear_downloads(dir: &Path) {
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let _ = fs::remove_file(e.path());
        }
    }
    let _ = fs::remove_dir(dir);
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub fn verify_file_sha256(path: &Path, expected_size: u64, expected_sha256: &str) -> Result<(), String> {
    let mut f = File::open(path)
        .map_err(|e| format!("无法打开 {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    let mut total: u64 = 0;
    loop {
        let n = f
            .read(&mut buf)
            .map_err(|e| format!("读取 {} 失败: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > expected_size {
            return Err(format!(
                "{} 大小超出预期 ({total} > {expected_size})",
                path.display()
            ));
        }
        hasher.update(&buf[..n]);
    }
    let got_hash = hex_lower(&hasher.finalize());
    if total != expected_size || got_hash != expected_sha256 {
        return Err(format!(
            "{} 校验失败 (size={total}/{expected_size}, sha256={got_hash})",
            path.file_name().and_then(|s| s.to_str()).unwrap_or("file")
        ));
    }
    Ok(())
}

/// Download and SHA-256-verify a single pinned artifact (e.g. Sileo `.deb`),
/// or return the user-imported local `Sileo.deb` immediately without hitting GitHub.
pub fn download_sileo_deb_only(dir: &Path, cancel: &AtomicBool) -> Result<PathBuf, String> {
    if let Some(local) = local_sileo_deb_path(dir) {
        return Ok(local);
    }
    fs::create_dir_all(dir)
        .map_err(|e| format!("无法创建下载目录 {}: {e}", dir.display()))?;
    let item = &SILEO_INPUTS[1];
    let dst = dir.join(item.name);
    let agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_body(Some(Duration::from_secs(60)))
        .user_agent("Harmonios-Installer/1.0")
        .build()
        .new_agent();
    let part = dir.join(format!("{}.part", item.name));
    let _ = fs::remove_file(&part);
    let resp = agent
        .get(item.url)
        .call()
        .map_err(|e| format!("无法访问 GitHub 下载 {} ({e})，请点击「选择本地 Sileo.deb」手动导入", item.name))?;
    let mut reader = resp.into_body().into_reader();
    let mut out = File::create(&part)
        .map_err(|e| format!("创建临时文件 {} 失败: {e}", part.display()))?;
    let mut buf = vec![0u8; 65536];
    let mut hasher = Sha256::new();
    let mut got: u64 = 0;
    let copy_res: Result<(), String> = (|| {
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err("已取消下载".into());
            }
            let n = reader
                .read(&mut buf)
                .map_err(|e| format!("读取 {} 数据流失败: {e}", item.name))?;
            if n == 0 {
                break;
            }
            got += n as u64;
            if got > item.size {
                return Err(format!("{} 响应体超出预期大小", item.name));
            }
            hasher.update(&buf[..n]);
            out.write_all(&buf[..n])
                .map_err(|e| format!("写入 {} 失败: {e}", part.display()))?;
        }
        out.flush()
            .map_err(|e| format!("刷盘 {} 失败: {e}", part.display()))?;
        if got != item.size {
            return Err(format!("{} 下载不完整 ({got} / {} 字节)", item.name, item.size));
        }
        let got_hash = hex_lower(&hasher.finalize());
        if got_hash != item.sha256 {
            return Err(format!("{} SHA-256 校验不匹配 ({got_hash})", item.name));
        }
        Ok(())
    })();
    drop(out);
    if let Err(err) = copy_res {
        let _ = fs::remove_file(&part);
        return Err(err);
    }
    fs::rename(&part, &dst)
        .map_err(|e| format!("提交 {} 失败: {e}", dst.display()))?;
    Ok(dst)
}

/// Download both pinned Sileo/Procursus inputs into `dir`, verifying exact
/// byte size and SHA-256 before committing each file and writing `ready`.
pub fn download_sileo_inputs<F>(
    dir: &Path,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<(), String>
where
    F: FnMut(u64, u64, &str),
{
    fs::create_dir_all(dir)
        .map_err(|e| format!("无法创建下载目录 {}: {e}", dir.display()))?;
    let ready_path = dir.join("ready");
    let _ = fs::remove_file(&ready_path);

    let total_bytes: u64 = SILEO_INPUTS.iter().map(|i| i.size).sum();
    let mut done_bytes: u64 = 0;

    let agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_body(Some(Duration::from_secs(60)))
        .user_agent("Harmonios-Installer/1.0")
        .build()
        .new_agent();

    let mut buf = vec![0u8; 65536];
    let has_custom_sileo = dir.join(CUSTOM_SILEO_DEB_NAME).is_file();
    for (idx, item) in SILEO_INPUTS.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消下载".into());
        }
        // Skip downloading Sileo from GitHub when user already imported a local Sileo.deb.
        if idx == 1 && has_custom_sileo {
            done_bytes += item.size;
            on_progress(done_bytes, total_bytes, CUSTOM_SILEO_DEB_NAME);
            continue;
        }
        let dst = dir.join(item.name);
        if fs::metadata(&dst)
            .map(|m| m.is_file() && m.len() == item.size)
            .unwrap_or(false)
            && verify_file_sha256(&dst, item.size, item.sha256).is_ok()
        {
            done_bytes += item.size;
            on_progress(done_bytes, total_bytes, item.name);
            continue;
        }

        if !item.url.starts_with("https://") {
            return Err(format!("拒绝非 HTTPS 下载地址: {}", item.url));
        }

        let part = dir.join(format!("{}.part", item.name));
        let _ = fs::remove_file(&part);

        let resp = match agent.get(item.url).call() {
            Ok(r) => r,
            Err(e) => {
                if idx == 1 {
                    // GitHub may be unreachable for many users; skip Sileo.deb gracefully
                    // so the Procursus rootless bootstrap still installs and users can
                    // manually install Sileo.deb later.
                    done_bytes += item.size;
                    on_progress(done_bytes, total_bytes, "已跳过 Sileo.deb（可稍后手动安装）");
                    continue;
                }
                return Err(format!("下载 {} 失败: {e}", item.name));
            }
        };
        let mut reader = resp.into_body().into_reader();
        let mut out = File::create(&part)
            .map_err(|e| format!("创建临时文件 {} 失败: {e}", part.display()))?;

        let mut hasher = Sha256::new();
        let mut got: u64 = 0;
        let copy_res: Result<(), String> = (|| {
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err("已取消下载".into());
                }
                let n = reader
                    .read(&mut buf)
                    .map_err(|e| format!("读取 {} 数据流失败: {e}", item.name))?;
                if n == 0 {
                    break;
                }
                got += n as u64;
                if got > item.size {
                    return Err(format!("{} 响应体超出预期大小", item.name));
                }
                hasher.update(&buf[..n]);
                out.write_all(&buf[..n])
                    .map_err(|e| format!("写入 {} 失败: {e}", part.display()))?;
                on_progress(done_bytes + got, total_bytes, item.name);
            }
            out.flush()
                .map_err(|e| format!("刷盘 {} 失败: {e}", part.display()))?;
            if got != item.size {
                return Err(format!(
                    "{} 下载不完整 ({got} / {} 字节)",
                    item.name, item.size
                ));
            }
            let got_hash = hex_lower(&hasher.finalize());
            if got_hash != item.sha256 {
                return Err(format!("{} SHA-256 校验不匹配 ({got_hash})", item.name));
            }
            Ok(())
        })();

        drop(out);
        if let Err(err) = copy_res {
            let _ = fs::remove_file(&part);
            if idx == 1 && !cancel.load(Ordering::Relaxed) {
                done_bytes += item.size;
                on_progress(done_bytes, total_bytes, "已跳过 Sileo.deb（可稍后手动安装）");
                continue;
            }
            return Err(err);
        }
        fs::rename(&part, &dst)
            .map_err(|e| format!("提交 {} 失败: {e}", dst.display()))?;
        done_bytes += item.size;
        on_progress(done_bytes, total_bytes, item.name);
    }

    fs::write(&ready_path, b"ok\n")
        .map_err(|e| format!("写入 ready 标记失败: {e}"))?;
    Ok(())
}

/// Normalize a tar member path to its relative path under `var/jb/`, or `None`
/// if it is outside `/var/jb` or contains parent traversal.
pub fn jb_relative_name(raw: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    let normalized = raw.replace('\\', "/");
    for seg in normalized.split('/') {
        match seg {
            "" | "." => continue,
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    let rest = if parts.len() >= 3 && parts[0] == "private" && parts[1] == "var" && parts[2] == "jb" {
        &parts[3..]
    } else if parts.len() >= 2 && parts[0] == "var" && parts[1] == "jb" {
        &parts[2..]
    } else {
        return None;
    };
    if rest.is_empty() {
        return None;
    }
    Some(rest.join("/"))
}

struct DebMember {
    name: String,
    body: Vec<u8>,
}

/// Parse an `ar` `.deb` archive and return `(control.tar.*, data.tar.*)`.
fn parse_deb_members(path: &Path) -> Result<(DebMember, DebMember), String> {
    let raw = fs::read(path)
        .map_err(|e| format!("读取 {} 失败: {e}", path.display()))?;
    const MAGIC: &[u8] = b"!<arch>\n";
    if !raw.starts_with(MAGIC) {
        return Err(format!(
            "{} 不是有效的 Debian (.deb) 包",
            path.file_name().and_then(|s| s.to_str()).unwrap_or("deb")
        ));
    }
    let mut control: Option<DebMember> = None;
    let mut data: Option<DebMember> = None;
    let mut off = MAGIC.len();
    while off + 60 <= raw.len() {
        let hdr = &raw[off..off + 60];
        let name_raw = std::str::from_utf8(&hdr[..16]).unwrap_or("");
        let name = name_raw.trim_end_matches(' ').trim_end_matches('/').to_string();
        let size_str = std::str::from_utf8(&hdr[48..58]).unwrap_or("").trim();
        let size: usize = size_str
            .parse()
            .map_err(|_| format!("损坏的 .deb 成员头: {name}"))?;
        off += 60;
        if size > raw.len().saturating_sub(off) {
            return Err(format!("损坏的 .deb 成员长度: {name}"));
        }
        let body = raw[off..off + size].to_vec();
        if name.starts_with("control.tar") {
            control = Some(DebMember { name, body });
        } else if name.starts_with("data.tar") {
            data = Some(DebMember { name, body });
        }
        off += size + (size & 1);
    }
    match (control, data) {
        (Some(c), Some(d)) => Ok((c, d)),
        _ => Err(format!(
            "{} 缺少 control.tar 或 data.tar",
            path.file_name().and_then(|s| s.to_str()).unwrap_or("deb")
        )),
    }
}

fn decompress_member(name: &str, body: Vec<u8>) -> Result<Vec<u8>, String> {
    if name.ends_with(".tar") {
        Ok(body)
    } else if name.ends_with(".gz") {
        let mut dec = flate2::read::GzDecoder::new(Cursor::new(body));
        let mut out = Vec::new();
        dec.read_to_end(&mut out)
            .map_err(|e| format!("解压 {name} (gzip) 失败: {e}"))?;
        Ok(out)
    } else if name.ends_with(".xz") {
        let mut out = Vec::new();
        lzma_rs::xz_decompress(&mut BufReader::new(Cursor::new(body)), &mut out)
            .map_err(|e| format!("解压 {name} (xz) 失败: {e}"))?;
        Ok(out)
    } else if name.ends_with(".zst") {
        let mut dec = ruzstd::decoding::StreamingDecoder::new(Cursor::new(body))
            .map_err(|e| format!("初始化 {name} (zstd) 解压器失败: {e}"))?;
        let mut out = Vec::new();
        dec.read_to_end(&mut out)
            .map_err(|e| format!("解压 {name} (zstd) 失败: {e}"))?;
        Ok(out)
    } else {
        Err(format!("不支持的 .deb 压缩格式: {name}"))
    }
}

fn extract_deb_control_stanza(control: DebMember) -> Result<String, String> {
    let tar_bytes = decompress_member(&control.name, control.body)?;
    let mut ar = tar::Archive::new(Cursor::new(tar_bytes));
    let entries = ar
        .entries()
        .map_err(|e| format!("读取 control.tar 失败: {e}"))?;
    for entry_res in entries {
        let mut entry = entry_res.map_err(|e| format!("读取 control.tar 条目失败: {e}"))?;
        let path = entry
            .path()
            .map_err(|e| format!("解析 control.tar 路径失败: {e}"))?;
        let norm = path.to_string_lossy().trim_start_matches("./").to_string();
        if norm != "control" {
            continue;
        }
        let mut raw = String::new();
        entry
            .read_to_string(&mut raw)
            .map_err(|e| format!("读取 control 文件失败: {e}"))?;
        let mut out = String::new();
        for line in raw.trim_end_matches('\n').split('\n') {
            out.push_str(line);
            out.push('\n');
            if line.starts_with("Package:") {
                out.push_str("Status: install ok installed\n");
            }
        }
        return Ok(out.trim_end_matches('\n').to_string());
    }
    Err("Debian 包缺少 control 文件".into())
}

/// Hold `launchctl` at a high epoch version so `apt` never overwrites our shim.
pub fn hold_launchctl_status(status: &str) -> String {
    let mut in_launchctl = false;
    let mut lines: Vec<String> = Vec::new();
    for line in status.split('\n') {
        if line.starts_with("Package: ") {
            in_launchctl = line == "Package: launchctl";
            lines.push(line.to_string());
        } else if in_launchctl && line == "Status: install ok installed" {
            lines.push("Status: hold ok installed".to_string());
        } else if in_launchctl && line.starts_with("Version: ") {
            lines.push("Version: 99:1.2.0-harmonios".to_string());
        } else {
            lines.push(line.to_string());
        }
    }
    lines.join("\n")
}

pub fn append_stanza(status: &str, stanza: &str) -> String {
    let mut s = status.trim_end_matches('\n').to_string();
    if !s.is_empty() {
        s.push_str("\n\n");
    }
    s.push_str(stanza.trim_end_matches('\n'));
    s.push('\n');
    s
}

/// Repair blank-line boundaries, hold `launchctl`, and ensure virtual packages
/// required by Procursus / Sileo repos are present in `Library/dpkg/status`.
pub fn ensure_virtual_packages(raw: &str) -> String {
    let mut repaired = String::with_capacity(raw.len() + 512);
    let mut prev = "";
    for (idx, line) in raw.split('\n').enumerate() {
        if idx > 0 && line.starts_with("Package: ") && !prev.is_empty() {
            repaired.push('\n');
        }
        if idx > 0 {
            repaired.push('\n');
        }
        repaired.push_str(line);
        prev = line;
    }

    let mut updated = hold_launchctl_status(&repaired);
    const VIRTUAL_PKGS: [(&str, &str, &str); 5] = [
        ("firmware", "27.2.1", "Virtual iOS firmware version package"),
        ("cy+os.ios", "27.2.1", "Virtual iOS operating system package"),
        ("cy+cpu.arm64", "0", "Virtual arm64 CPU architecture package"),
        ("org.swift.libswift", "5.0", "Virtual Swift runtime package"),
        ("libkrw0-plugin", "1.0", "Virtual libkrw plugin placeholder"),
    ];

    let mut add = String::new();
    for (pkg, ver, desc) in VIRTUAL_PKGS {
        let header = format!("Package: {pkg}\n");
        if !updated.starts_with(&header) && !updated.contains(&format!("\n{header}")) {
            add.push_str(&format!(
                "\nPackage: {pkg}\nStatus: install ok installed\nPriority: required\nSection: System\nMaintainer: Harmonios\nArchitecture: iphoneos-arm64\nVersion: {ver}\nDescription: {desc}\n"
            ));
        }
    }
    if !add.is_empty() {
        if !updated.is_empty() && !updated.ends_with('\n') {
            updated.push('\n');
        }
        updated.push_str(&add);
    }
    updated
}

const SILEO_KILL_PROC: &str = r#"#!/var/jb/bin/sh
export PATH="/var/jb/usr/bin:/var/jb/bin:/var/jb/usr/sbin:/var/jb/sbin:$PATH"
kill_proc() {
  name="$1"
  hit=0
  if command -v killall >/dev/null 2>&1; then
    killall -9 "$name" 2>/dev/null && hit=1 || true
  fi
  if [ "$hit" = "0" ] && command -v pkill >/dev/null 2>&1; then
    pkill -9 -x "$name" 2>/dev/null && hit=1 || true
  fi
  if [ "$hit" = "0" ]; then
    for pid in $(ps -ax -o pid=,comm= 2>/dev/null | awk -v n="$name" '$2 == n || $2 ~ ("/" n "$") { print $1 }'); do
      kill -9 "$pid" 2>/dev/null || true
    done
  fi
}
"#;

pub fn managed_shims() -> Vec<(&'static str, String)> {
    let restart_all = format!(
        "{SILEO_KILL_PROC}kill_proc Preferences\nkill_proc SpringBoard\nkill_proc Sileo\nexit 0\n"
    );
    vec![
        (
            "usr/bin/sbreload",
            format!("{SILEO_KILL_PROC}kill_proc SpringBoard\nexit 0\n"),
        ),
        ("usr/bin/ldrestart", restart_all.clone()),
        ("sbin/reboot", restart_all),
        (
            "usr/bin/launchctl",
            r#"#!/var/jb/bin/sh
export PATH="/var/jb/usr/bin:/var/jb/bin:/var/jb/usr/sbin:/var/jb/sbin:$PATH"
case "${1:-}" in
  reboot)
    exec /var/jb/usr/bin/ldrestart
    ;;
  kickstart|stop)
    if printf '%s' "$*" | grep -qi "SpringBoard"; then
      exec /var/jb/usr/bin/sbreload
    fi
    exit 0
    ;;
  *)
    exit 0
    ;;
esac
"#
            .to_string(),
        ),
        (
            "usr/bin/uicache",
            r#"#!/var/jb/bin/sh
exit 0
"#
            .to_string(),
        ),
    ]
}

const ROOT_OWNED_DIRS: &[&str] = &[
    "var/lib/apt",
    "var/lib/apt/lists",
    "var/lib/apt/lists/partial",
    "var/cache/apt",
    "var/cache/apt/archives",
    "var/cache/apt/archives/partial",
    "var/log/apt",
    "Library/dpkg",
    "Library/dpkg/info",
    "Library/dpkg/updates",
    "Library/dpkg/triggers",
    "usr/bin",
    "sbin",
    "usr/lib/TweakInject",
    "Library/MobileSubstrate",
];

const MOBILE_CACHE_DIRS: &[&str] = &[
    "var/lib/apt/sileolists",
    "var/lib/apt/sileolists/partial",
    "tmp",
];

fn append_tar_dir<W: Write>(tb: &mut tar::Builder<W>, path: &str, mode: u32) -> Result<(), String> {
    let mut hdr = tar::Header::new_ustar();
    hdr.set_entry_type(tar::EntryType::Directory);
    hdr.set_size(0);
    hdr.set_mode(mode);
    hdr.set_cksum();
    tb.append_data(&mut hdr, path, io::empty())
        .map_err(|e| format!("写入 tar 目录 {path} 失败: {e}"))
}

fn append_tar_file<W: Write>(
    tb: &mut tar::Builder<W>,
    path: &str,
    mode: u32,
    body: &[u8],
) -> Result<(), String> {
    let mut hdr = tar::Header::new_ustar();
    hdr.set_entry_type(tar::EntryType::Regular);
    hdr.set_size(body.len() as u64);
    hdr.set_mode(mode);
    hdr.set_cksum();
    tb.append_data(&mut hdr, path, body)
        .map_err(|e| format!("写入 tar 文件 {path} 失败: {e}"))
}

fn append_tar_symlink<W: Write>(
    tb: &mut tar::Builder<W>,
    path: &str,
    target: &str,
) -> Result<(), String> {
    let mut payload = Vec::with_capacity(HM_VIRTUAL_SYMLINK_MAGIC.len() + target.len());
    payload.extend_from_slice(HM_VIRTUAL_SYMLINK_MAGIC);
    payload.extend_from_slice(target.as_bytes());
    append_tar_file(tb, path, 0o644, &payload)
}

fn copy_jb_archive<R: Read, W: Write, F>(
    tb: &mut tar::Builder<W>,
    ar: &mut tar::Archive<R>,
    mut rewrite: Option<F>,
) -> Result<Vec<String>, String>
where
    F: FnMut(&str, Vec<u8>) -> Option<Vec<u8>>,
{
    let mut written = Vec::new();
    let entries = ar
        .entries()
        .map_err(|e| format!("读取源 tar 条目失败: {e}"))?;
    for entry_res in entries {
        let mut entry = entry_res.map_err(|e| format!("解析源 tar 条目失败: {e}"))?;
        let raw_path = entry
            .path()
            .map_err(|e| format!("读取 tar 路径失败: {e}"))?
            .to_string_lossy()
            .into_owned();
        let Some(rel) = jb_relative_name(&raw_path) else {
            continue;
        };
        let dst_path = format!("private/var/jb/{rel}");
        let entry_type = entry.header().entry_type();
        let mode = entry.header().mode().unwrap_or(0o644) & 0o7777;
        let mtime = entry.header().mtime().unwrap_or(0);

        match entry_type {
            tar::EntryType::Directory => {
                let mut hdr = tar::Header::new_ustar();
                hdr.set_entry_type(tar::EntryType::Directory);
                hdr.set_size(0);
                hdr.set_mode(if mode > 0 { mode } else { 0o755 });
                hdr.set_mtime(mtime);
                tb.append_data(&mut hdr, &dst_path, io::empty())
                    .map_err(|e| format!("写入目录 {dst_path} 失败: {e}"))?;
                written.push(rel);
            }
            tar::EntryType::Symlink => {
                let link = entry
                    .link_name()
                    .map_err(|e| format!("读取符号链接目标失败: {e}"))?
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if link.is_empty() {
                    continue;
                }
                append_tar_symlink(tb, &dst_path, &link)?;
                written.push(rel);
            }
            tar::EntryType::Link => {
                let link = entry
                    .link_name()
                    .map_err(|e| format!("读取硬链接目标失败: {e}"))?
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let Some(link_rel) = jb_relative_name(&link) else {
                    continue;
                };
                // HarmonyOS sandbox forbids POSIX `link()`; encode hard links as
                // virtual symlinks targeting `/var/jb/<link_rel>`.
                let guest_target = format!("/var/jb/{link_rel}");
                append_tar_symlink(tb, &dst_path, &guest_target)?;
                written.push(rel);
            }
            tar::EntryType::Regular => {
                let size = entry.header().size().unwrap_or(0);
                let mut hdr = tar::Header::new_ustar();
                hdr.set_entry_type(tar::EntryType::Regular);
                hdr.set_mode(if mode > 0 { mode } else { 0o644 });
                hdr.set_mtime(mtime);
                if rewrite.is_some() && size < (16 << 20) {
                    let mut body = Vec::with_capacity(size as usize);
                    entry
                        .read_to_end(&mut body)
                        .map_err(|e| format!("读取 {dst_path} 内容失败: {e}"))?;
                    if let Some(ref mut rw) = rewrite {
                        if let Some(changed) = rw(&rel, body.clone()) {
                            body = changed;
                        }
                    }
                    hdr.set_size(body.len() as u64);
                    tb.append_data(&mut hdr, &dst_path, body.as_slice())
                        .map_err(|e| format!("写入 {dst_path} 失败: {e}"))?;
                } else {
                    hdr.set_size(size);
                    tb.append_data(&mut hdr, &dst_path, &mut entry)
                        .map_err(|e| format!("流式写入 {dst_path} 失败: {e}"))?;
                }
                written.push(rel);
            }
            _ => continue,
        }
    }
    Ok(written)
}

/// Assemble a complete `/private/var/jb` + `/bin/sh` tar archive ready to be
/// unpacked into `ios-root`, mirroring `fwprep sileo tar` + `SileoBootstrap.java`.
pub fn build_sileo_jb_tar(
    dl_dir: &Path,
    out_tar_path: &Path,
) -> Result<BuildTarSummary, String> {
    verify_file_sha256(
        &dl_dir.join(SILEO_INPUTS[0].name),
        SILEO_INPUTS[0].size,
        SILEO_INPUTS[0].sha256,
    )?;
    let bootstrap_path = dl_dir.join(SILEO_INPUTS[0].name);
    let custom_sileo = dl_dir.join(CUSTOM_SILEO_DEB_NAME);
    let sileo_deb_path: Option<PathBuf> = if custom_sileo.is_file() {
        Some(custom_sileo)
    } else {
        let pinned = dl_dir.join(SILEO_INPUTS[1].name);
        if pinned.is_file() && verify_file_sha256(&pinned, SILEO_INPUTS[1].size, SILEO_INPUTS[1].sha256).is_ok() {
            Some(pinned)
        } else {
            None
        }
    };
    build_sileo_jb_tar_from_paths(&bootstrap_path, sileo_deb_path.as_deref(), out_tar_path)
}

pub fn build_sileo_jb_tar_from_paths(
    bootstrap_tar_zst: &Path,
    sileo_deb: Option<&Path>,
    out_tar_path: &Path,
) -> Result<BuildTarSummary, String> {
    let sileo_parsed = if let Some(deb_path) = sileo_deb {
        let (control, data) = parse_deb_members(deb_path)?;
        let stanza = extract_deb_control_stanza(control)?;
        let data_tar_bytes = decompress_member(&data.name, data.body)?;
        Some((stanza, data_tar_bytes))
    } else {
        None
    };

    if let Some(parent) = out_tar_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("创建输出目录 {} 失败: {e}", parent.display()))?;
    }
    let out_file = File::create(out_tar_path)
        .map_err(|e| format!("创建 {} 失败: {e}", out_tar_path.display()))?;
    let mut tb = tar::Builder::new(BufWriter::with_capacity(1 << 20, out_file));

    append_tar_dir(&mut tb, "private/var/jb", 0o755)?;

    let boot_file = File::open(bootstrap_tar_zst)
        .map_err(|e| format!("打开 {} 失败: {e}", bootstrap_tar_zst.display()))?;
    let zstd_dec = ruzstd::decoding::StreamingDecoder::new(BufReader::with_capacity(
        1 << 20,
        boot_file,
    ))
    .map_err(|e| format!("初始化 bootstrap zstd 解压器失败: {e}"))?;
    let mut boot_ar = tar::Archive::new(zstd_dec);

    let stanza_ref = sileo_parsed.as_ref().map(|(s, _)| s.as_str());
    let mut has_bin_sh = false;
    let boot_files = copy_jb_archive(
        &mut tb,
        &mut boot_ar,
        Some(|rel: &str, body: Vec<u8>| {
            if rel == "bin/sh" {
                has_bin_sh = true;
            }
            if rel != "Library/dpkg/status" {
                return None;
            }
            let text = String::from_utf8_lossy(&body);
            let mut updated = hold_launchctl_status(&text);
            if let Some(stanza) = stanza_ref {
                if !updated.contains("Package: org.coolstar.sileo\n") {
                    updated = append_stanza(&updated, stanza);
                }
            }
            updated = ensure_virtual_packages(&updated);
            Some(updated.into_bytes())
        }),
    )?;
    if boot_files.iter().any(|f| f == "bin/sh") {
        has_bin_sh = true;
    }

    let sileo_files = if let Some((_, data_tar_bytes)) = sileo_parsed {
        let mut sileo_ar = tar::Archive::new(Cursor::new(data_tar_bytes));
        let files = copy_jb_archive(
            &mut tb,
            &mut sileo_ar,
            None::<fn(&str, Vec<u8>) -> Option<Vec<u8>>>,
        )?;
        let mut file_list = String::from("/var\n/var/jb\n");
        for f in &files {
            file_list.push_str("/var/jb/");
            file_list.push_str(f);
            file_list.push('\n');
        }
        append_tar_file(
            &mut tb,
            "private/var/jb/Library/dpkg/info/org.coolstar.sileo.list",
            0o644,
            file_list.as_bytes(),
        )?;
        files
    } else {
        Vec::new()
    };

    for rel in ROOT_OWNED_DIRS {
        append_tar_dir(&mut tb, &format!("private/var/jb/{rel}"), 0o755)?;
    }
    for rel in MOBILE_CACHE_DIRS {
        append_tar_dir(&mut tb, &format!("private/var/jb/{rel}"), 0o777)?;
    }
    append_tar_file(&mut tb, "private/var/jb/.installed_dopamine", 0o644, b"")?;
    append_tar_symlink(
        &mut tb,
        "private/var/jb/Library/MobileSubstrate/DynamicLibraries",
        "/var/jb/usr/lib/TweakInject",
    )?;

    for (rel, body) in managed_shims() {
        append_tar_file(&mut tb, &format!("private/var/jb/{rel}"), 0o755, body.as_bytes())?;
    }

    if has_bin_sh {
        append_tar_dir(&mut tb, "bin", 0o755)?;
        append_tar_symlink(&mut tb, "bin/sh", "/var/jb/bin/sh")?;
    }

    tb.finish()
        .map_err(|e| format!("封装 {} 失败: {e}", out_tar_path.display()))?;
    Ok(BuildTarSummary {
        bootstrap_entries: boot_files.len(),
        sileo_entries: sileo_files.len(),
    })
}

/// Merge or remove `/var/jb/Library/LaunchDaemons/*.plist` jobs inside
/// `System/Library/xpc/launchd.plist`, mirroring `tools/fwprep/pkgjobs.go`.
/// Returns `Ok((Some(new_bplist_bytes), log_lines))` when modified, or
/// `Ok((None, log_lines))` when unchanged.
pub fn sync_package_jobs_in_plist(
    launchd_bytes: &[u8],
    pkg_plists: &[(String, Vec<u8>)],
    enable: bool,
) -> Result<(Option<Vec<u8>>, Vec<String>), String> {
    let mut logs = Vec::new();
    let mut root_val = plist::Value::from_reader(Cursor::new(launchd_bytes))
        .map_err(|e| format!("解析 launchd.plist 失败: {e}"))?;
    let root_dict = root_val
        .as_dictionary_mut()
        .ok_or_else(|| "launchd.plist 根节点不是字典".to_string())?;
    let lds = root_dict
        .get_mut("LaunchDaemons")
        .and_then(|v| v.as_dictionary_mut())
        .ok_or_else(|| "launchd.plist 缺少 LaunchDaemons".to_string())?;

    let mut have: BTreeMap<String, plist::Value> = BTreeMap::new();
    let mut labels: HashMap<String, String> = HashMap::new();
    let mut services: HashMap<String, String> = HashMap::new();

    for (k, v) in lds.iter() {
        if k.starts_with(PACKAGE_JOB_KEY_PREFIX) {
            have.insert(k.clone(), v.clone());
            continue;
        }
        if let Some(job) = v.as_dictionary() {
            if let Some(label) = job.get("Label").and_then(|x| x.as_string()) {
                labels.insert(label.to_string(), label.to_string());
                if let Some(ms) = job.get("MachServices").and_then(|x| x.as_dictionary()) {
                    for svc in ms.keys() {
                        services.insert(svc.clone(), label.to_string());
                    }
                }
            }
        }
    }

    let mut want: BTreeMap<String, plist::Value> = BTreeMap::new();
    if enable {
        let mut sorted: Vec<&(String, Vec<u8>)> = pkg_plists.iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        for (file_name, raw) in sorted {
            if !file_name.ends_with(".plist") || raw.len() > PACKAGE_JOB_MAX_SIZE {
                continue;
            }
            let val = match plist::Value::from_reader(Cursor::new(raw)) {
                Ok(v) => v,
                Err(e) => {
                    logs.push(format!("package job {file_name} left out: not a plist ({e})"));
                    continue;
                }
            };
            let Some(job) = val.as_dictionary() else {
                logs.push(format!("package job {file_name} left out: root not dict"));
                continue;
            };
            let Some(label) = job.get("Label").and_then(|x| x.as_string()).filter(|s| !s.is_empty()) else {
                logs.push(format!("package job {file_name} left out: no Label"));
                continue;
            };
            if label == "us.diatr.shshd" {
                logs.push(format!("package job {file_name} left out: shshd skipped"));
                continue;
            }
            let program = job
                .get("Program")
                .and_then(|x| x.as_string())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    job.get("ProgramArguments")
                        .and_then(|x| x.as_array())
                        .and_then(|arr| arr.first())
                        .and_then(|x| x.as_string())
                })
                .unwrap_or("");
            if !program.starts_with('/') {
                logs.push(format!("package job {file_name} left out: no absolute program"));
                continue;
            }
            if job.get("Disabled").and_then(|x| x.as_boolean()).unwrap_or(false) {
                logs.push(format!("package job {file_name} left out: Disabled"));
                continue;
            }
            if let Some(owner) = labels.get(label) {
                logs.push(format!("package job {file_name} left out: label {label} owned by {owner}"));
                continue;
            }
            let mut conflict = None;
            if let Some(ms) = job.get("MachServices").and_then(|x| x.as_dictionary()) {
                for svc in ms.keys() {
                    if let Some(owner) = services.get(svc) {
                        conflict = Some((svc.clone(), owner.clone()));
                        break;
                    }
                }
            }
            if let Some((svc, owner)) = conflict {
                logs.push(format!(
                    "package job {file_name} left out: Mach service {svc} owned by {owner}"
                ));
                continue;
            }
            labels.insert(label.to_string(), file_name.clone());
            if let Some(ms) = job.get("MachServices").and_then(|x| x.as_dictionary()) {
                for svc in ms.keys() {
                    services.insert(svc.clone(), label.to_string());
                }
            }
            let label_owned = label.to_string();
            want.insert(format!("{PACKAGE_JOB_KEY_PREFIX}{file_name}"), val);
            logs.push(format!("package job {file_name}: {label_owned}"));
        }
    }

    if have == want {
        return Ok((None, logs));
    }

    for k in have.keys() {
        lds.remove(k);
    }
    for (k, v) in want {
        lds.insert(k, v);
    }

    let mut out = Vec::new();
    root_val
        .to_writer_binary(&mut out)
        .map_err(|e| format!("序列化 launchd.plist 失败: {e}"))?;
    Ok((Some(out), logs))
}

/// Extract sorted, bounded daemon executable names requested by tweak filter
/// plists under `/var/jb/usr/lib/TweakInject/*.plist` (mirroring `pkgjobs.go`).
pub fn collect_tweak_daemons(tweak_plists: &[(String, Vec<u8>)]) -> Vec<String> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (name, raw) in tweak_plists {
        if !name.ends_with(".plist") || raw.len() > PACKAGE_JOB_MAX_SIZE {
            continue;
        }
        let Ok(val) = plist::Value::from_reader(Cursor::new(raw)) else {
            continue;
        };
        let Some(exes) = val
            .as_dictionary()
            .and_then(|d| d.get("Filter"))
            .and_then(|f| f.as_dictionary())
            .and_then(|f| f.get("Executables"))
            .and_then(|e| e.as_array())
        else {
            continue;
        };
        for item in exes {
            let Some(exe) = item.as_string() else {
                continue;
            };
            if exe.is_empty()
                || exe.contains('/')
                || exe.contains('\n')
                || exe.len() >= TWEAK_DAEMON_NAME_MAX
                || exe == "launchd"
                || exe.starts_with("idroid-")
                || exe.starts_with("harmonios-")
            {
                continue;
            }
            seen.insert(exe.to_string());
        }
    }
    seen.into_iter().take(TWEAK_DAEMONS_MAX).collect()
}

/// Build a small refresh-only tar containing managed runtime dirs/shims
/// (used when `/private/var/jb` is already installed, so user packages and
/// repositories are never overwritten).
pub fn build_managed_refresh_tar(out_tar_path: &Path) -> Result<(), String> {
    if let Some(parent) = out_tar_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("创建目录 {} 失败: {e}", parent.display()))?;
    }
    let out_file = File::create(out_tar_path)
        .map_err(|e| format!("创建 {} 失败: {e}", out_tar_path.display()))?;
    let mut tb = tar::Builder::new(BufWriter::new(out_file));
    for rel in ROOT_OWNED_DIRS {
        append_tar_dir(&mut tb, &format!("private/var/jb/{rel}"), 0o755)?;
    }
    for rel in MOBILE_CACHE_DIRS {
        append_tar_dir(&mut tb, &format!("private/var/jb/{rel}"), 0o777)?;
    }
    append_tar_file(&mut tb, "private/var/jb/.installed_dopamine", 0o644, b"")?;
    for (rel, body) in managed_shims() {
        append_tar_file(&mut tb, &format!("private/var/jb/{rel}"), 0o755, body.as_bytes())?;
    }
    tb.finish()
        .map_err(|e| format!("封装 refresh tar 失败: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jb_relative_name_handles_prefixes_and_traversal() {
        assert_eq!(
            jb_relative_name("./var/jb/usr/bin/dpkg").as_deref(),
            Some("usr/bin/dpkg")
        );
        assert_eq!(
            jb_relative_name("/private/var/jb/Applications/Sileo.app/Sileo").as_deref(),
            Some("Applications/Sileo.app/Sileo")
        );
        assert_eq!(jb_relative_name("/var/jb/").as_deref(), None);
        assert_eq!(jb_relative_name("/var/jb/../etc/passwd").as_deref(), None);
        assert_eq!(jb_relative_name("usr/bin/ls").as_deref(), None);
    }

    #[test]
    fn ensure_virtual_packages_repairs_and_holds_launchctl() {
        let raw = "Package: launchctl\nStatus: install ok installed\nVersion: 1.0.0\nPackage: dpkg\nStatus: install ok installed\nVersion: 1.21\n";
        let out = ensure_virtual_packages(raw);
        assert!(out.contains("Package: launchctl\nStatus: hold ok installed\nVersion: 99:1.2.0-harmonios\n\nPackage: dpkg"));
        assert!(out.contains("Package: firmware\n"));
        assert!(out.contains("Package: cy+os.ios\n"));
        assert!(out.contains("Package: cy+cpu.arm64\n"));
        assert!(out.contains("Package: org.swift.libswift\n"));
        assert!(out.contains("Package: libkrw0-plugin\n"));
        // Idempotent on second run
        assert_eq!(ensure_virtual_packages(&out), out);
    }

    #[test]
    fn sync_package_jobs_merges_and_cleans_up() {
        let mut sys_job = plist::Dictionary::new();
        sys_job.insert("Label".into(), plist::Value::String("com.apple.sys".into()));
        let mut sys_ms = plist::Dictionary::new();
        sys_ms.insert("com.apple.svc".into(), plist::Value::Boolean(true));
        sys_job.insert("MachServices".into(), plist::Value::Dictionary(sys_ms));

        let mut lds = plist::Dictionary::new();
        lds.insert(
            "/System/Library/LaunchDaemons/com.apple.sys.plist".into(),
            plist::Value::Dictionary(sys_job),
        );
        let mut root = plist::Dictionary::new();
        root.insert("LaunchDaemons".into(), plist::Value::Dictionary(lds));
        let mut launchd_bytes = Vec::new();
        plist::Value::Dictionary(root)
            .to_writer_binary(&mut launchd_bytes)
            .unwrap();

        let make_job = |label: &str, prog: &str, svc: Option<&str>| -> Vec<u8> {
            let mut d = plist::Dictionary::new();
            d.insert("Label".into(), plist::Value::String(label.into()));
            d.insert("Program".into(), plist::Value::String(prog.into()));
            if let Some(s) = svc {
                let mut ms = plist::Dictionary::new();
                ms.insert(s.into(), plist::Value::Boolean(true));
                d.insert("MachServices".into(), plist::Value::Dictionary(ms));
            }
            let mut buf = Vec::new();
            plist::Value::Dictionary(d).to_writer_binary(&mut buf).unwrap();
            buf
        };

        let pkg_plists = vec![
            ("good.plist".into(), make_job("com.example.good", "/var/jb/usr/libexec/good", Some("com.example.svc"))),
            ("shshd.plist".into(), make_job("us.diatr.shshd", "/var/jb/usr/bin/shshd", None)),
            ("clash.plist".into(), make_job("com.example.clash", "/var/jb/usr/bin/x", Some("com.apple.svc"))),
        ];

        let (updated, _logs) = sync_package_jobs_in_plist(&launchd_bytes, &pkg_plists, true).unwrap();
        let updated = updated.expect("should add good.plist");
        let parsed = plist::Value::from_reader(Cursor::new(&updated)).unwrap();
        let lds = parsed.as_dictionary().unwrap().get("LaunchDaemons").unwrap().as_dictionary().unwrap();
        assert!(lds.contains_key("/System/Library/LaunchDaemons/fun.oboard.harmonios.package.good.plist"));
        assert!(!lds.contains_key("/System/Library/LaunchDaemons/fun.oboard.harmonios.package.shshd.plist"));
        assert!(!lds.contains_key("/System/Library/LaunchDaemons/fun.oboard.harmonios.package.clash.plist"));

        // Second sync with same input is a no-op
        let (again, _) = sync_package_jobs_in_plist(&updated, &pkg_plists, true).unwrap();
        assert!(again.is_none());

        // Disable removes package jobs
        let (cleaned, _) = sync_package_jobs_in_plist(&updated, &pkg_plists, false).unwrap();
        let cleaned = cleaned.expect("should remove good.plist");
        let parsed2 = plist::Value::from_reader(Cursor::new(&cleaned)).unwrap();
        let lds2 = parsed2.as_dictionary().unwrap().get("LaunchDaemons").unwrap().as_dictionary().unwrap();
        assert!(!lds2.contains_key("/System/Library/LaunchDaemons/fun.oboard.harmonios.package.good.plist"));
        assert!(lds2.contains_key("/System/Library/LaunchDaemons/com.apple.sys.plist"));
    }

    #[test]
    fn collect_tweak_daemons_filters_and_sorts() {
        let mut filter = plist::Dictionary::new();
        filter.insert(
            "Executables".into(),
            plist::Value::Array(vec![
                plist::Value::String("backboardd".into()),
                plist::Value::String("launchd".into()),
                plist::Value::String("harmonios-helper".into()),
                plist::Value::String("mediaserverd".into()),
                plist::Value::String("bad/name".into()),
            ]),
        );
        let mut doc = plist::Dictionary::new();
        doc.insert("Filter".into(), plist::Value::Dictionary(filter));
        let mut raw = Vec::new();
        plist::Value::Dictionary(doc).to_writer_binary(&mut raw).unwrap();

        let daemons = collect_tweak_daemons(&[("Sample.plist".into(), raw)]);
        assert_eq!(daemons, vec!["backboardd".to_string(), "mediaserverd".to_string()]);
    }
}
