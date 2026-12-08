use super::{hash, read, root, run, write, write_json, Result};
use std::{
    collections::BTreeSet,
    fmt::Write as _,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};
const CODE: &[u8] = &[0x40, 5, 0x80, 0x52, 0xc0, 3, 0x5f, 0xd6];
fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|v| v.to_le_bytes()).collect()
}
fn segment(name: &str, vo: u64, fo: u64, size: u64, prot: u32) -> Vec<u8> {
    let mut b = u32s(&[25, 72]);
    let mut n = [0; 16];
    n[..name.len()].copy_from_slice(name.as_bytes());
    b.extend(n);
    for v in [0x100000000 + vo, 0x4000, fo, size] {
        b.extend(v.to_le_bytes())
    }
    b.extend(u32s(&[prot, prot, 0, 0]));
    b
}
pub fn probe(code: &[u8]) -> Vec<u8> {
    let mut b = u32s(&[0xfeedfacf, 0x100000c, 0, 2, 2, 96, 0, 0]);
    b.extend(segment("__TEXT", 0, 0, 0x1000 + code.len() as u64, 5));
    b.extend(u32s(&[0x80000028, 24]));
    b.extend(0x1000u64.to_le_bytes());
    b.extend(0u64.to_le_bytes());
    b.resize(0x1000, 0);
    b.extend(code);
    b
}
fn write_probe_fixtures() -> Result<()> {
    let raw = root().join("harmonios/src/main/resources/rawfile");
    write(&raw.join("probes/execution_probe.bin"), CODE)?;
    write(&raw.join("probes/return42.macho"), probe(CODE))?;
    write(&root().join("tests/fixtures/return42.macho"), probe(CODE))?;
    Ok(())
}
/// A virtual archive member: either an entry of the source IPA zip or a file
/// of the source .app directory, named with the same `Payload/<App>.app/...`
/// layout so both inputs share validation and staging.
struct Member {
    name: String,
    dir: bool,
    zip: Option<usize>,
    file: Option<PathBuf>,
}
const STAGING_LIMIT: u64 = 2 * 1024 * 1024 * 1024;
fn is_top_level_info_plist(name: &str) -> bool {
    name.starts_with("Payload/")
        && name.ends_with(".app/Info.plist")
        && name.matches('/').count() == 2
}
fn collect_zip_members(z: &mut zip::ZipArchive<std::fs::File>) -> Result<(Vec<Member>, String)> {
    let mut names = BTreeSet::new();
    let mut total = 0u64;
    let mut info = None;
    let mut members = vec![];
    for i in 0..z.len() {
        let m = z.by_index(i).map_err(|e| e.to_string())?;
        let n = m.name();
        if !names.insert(n.to_owned())
            || m.enclosed_name().is_none()
            || n.contains('\\')
            || m.unix_mode().is_some_and(|v| v & 0o170000 == 0o120000)
        {
            return Err(format!("unsafe/duplicate IPA member: {n}"));
        }
        total = total.checked_add(m.size()).ok_or("IPA size overflow")?;
        if total > STAGING_LIMIT {
            return Err("IPA exceeds staging limit".into());
        }
        if is_top_level_info_plist(n) {
            if info.is_some() {
                return Err("multiple top-level apps".into());
            }
            info = Some(n.to_owned())
        }
        members.push(Member {
            name: n.to_owned(),
            dir: m.is_dir(),
            zip: Some(i),
            file: None,
        });
    }
    let info = info.ok_or("missing top-level App Info.plist")?;
    Ok((members, info))
}
fn collect_app_members(app: &Path) -> Result<(Vec<Member>, String)> {
    if !app.is_dir() {
        return Err(format!("app bundle is not a directory: {:?}", app));
    }
    let bundle_dir = app
        .file_name()
        .ok_or("invalid app bundle name")?
        .to_string_lossy()
        .into_owned();
    let mut names = BTreeSet::new();
    let mut total = 0u64;
    let mut info = None;
    let mut members = vec![];
    collect_dir_members(
        app,
        Path::new(""),
        &bundle_dir,
        &mut names,
        &mut total,
        &mut info,
        &mut members,
    )?;
    let info = info.ok_or("missing top-level App Info.plist")?;
    Ok((members, info))
}
fn collect_dir_members(
    dir: &Path,
    rel: &Path,
    bundle_dir: &str,
    names: &mut BTreeSet<String>,
    total: &mut u64,
    info: &mut Option<String>,
    members: &mut Vec<Member>,
) -> Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .collect::<std::result::Result<_, _>>()
        .map_err(|e| e.to_string())?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel_child = if rel.as_os_str().is_empty() {
            Path::new(&name).to_path_buf()
        } else {
            rel.join(&name)
        };
        if rel_child
            .components()
            .any(|c| c.as_os_str().to_string_lossy().starts_with("._"))
        {
            continue;
        }
        let vname = format!("Payload/{bundle_dir}/{}", rel_child.to_string_lossy());
        let meta = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if meta.file_type().is_symlink() {
            return Err(format!("unsafe/duplicate app member: {vname}"));
        }
        if meta.is_dir() {
            collect_dir_members(&path, &rel_child, bundle_dir, names, total, info, members)?;
            continue;
        }
        if !names.insert(vname.clone()) {
            return Err(format!("unsafe/duplicate app member: {vname}"));
        }
        *total = total.checked_add(meta.len()).ok_or("app size overflow")?;
        if *total > STAGING_LIMIT {
            return Err("app exceeds staging limit".into());
        }
        if is_top_level_info_plist(&vname) {
            if info.is_some() {
                return Err("multiple top-level apps".into());
            }
            *info = Some(vname.clone());
        }
        members.push(Member {
            name: vname,
            dir: false,
            zip: None,
            file: Some(path),
        });
    }
    Ok(())
}
fn read_zip_member(z: &mut zip::ZipArchive<std::fs::File>, m: &Member) -> Result<Vec<u8>> {
    let mut b = vec![];
    z.by_index(m.zip.ok_or("member missing zip source")?)
        .map_err(|e| e.to_string())?
        .read_to_end(&mut b)
        .map_err(|e| e.to_string())?;
    Ok(b)
}
fn stage_bundle(
    members: &[Member],
    info: &str,
    source: &Path,
    dest_root: &Path,
    mut read_member: impl FnMut(&Member) -> Result<Vec<u8>>,
) -> Result<()> {
    let raw = dest_root.join("harmonios/src/main/resources/rawfile");
    let info_member = members
        .iter()
        .find(|m| m.name == info)
        .ok_or("missing top-level App Info.plist")?;
    let data = read_member(info_member)?;
    let p = plist::Value::from_reader(std::io::Cursor::new(data)).map_err(|e| e.to_string())?;
    let dict = p.as_dictionary().ok_or("Info.plist is not dictionary")?;
    let get = |k: &str| dict.get(k).and_then(plist::Value::as_string);
    let exe = get("CFBundleExecutable").ok_or("missing executable")?;
    if exe.is_empty()
        || Path::new(exe).components().count() != 1
        || exe.contains(['/', '\\'])
        || matches!(exe, "." | "..")
    {
        return Err("invalid executable name".into());
    }
    let bundle = info.strip_suffix("/Info.plist").unwrap();
    let dir = Path::new(bundle).file_name().ok_or("invalid bundle")?;
    let imported = dest_root.join("artifacts/imported").join(dir);
    let target = raw.join("target");
    let staged = target.join("bundle");
    for d in [&imported, &staged] {
        if d.exists() {
            std::fs::remove_dir_all(d).map_err(|e| e.to_string())?
        }
    }
    let prefix = format!("{bundle}/");
    let mut files = vec![];
    for m in members {
        if m.dir {
            continue;
        }
        let Some(rel) = m.name.strip_prefix(&prefix) else {
            continue;
        };
        // Skip macOS metadata junk (.DS_Store, AppleDouble ._*) while preserving
        // real dot-prefixed app assets such as Flutter's .env config files.
        if rel
            .split('/')
            .any(|component| component == ".DS_Store" || component.starts_with("._"))
        {
            continue;
        }
        let rel = rel.to_owned();
        let b = read_member(m)?;
        write(&imported.join(&rel), &b)?;
        // HarmonyOS restool/hvigor strips dot-prefixed entries from rawfile/;
        // encode leading dots as "__hm_dot__" in the staged rawfile tree so
        // AppRunner.ets restores the exact original filename (e.g. ".env").
        let staged_rel = rel
            .split('/')
            .map(|c| {
                if let Some(rest) = c.strip_prefix('.') {
                    format!("__hm_dot__{rest}")
                } else {
                    c.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("/");
        write(&staged.join(&staged_rel), &b)?;
        files.push(rel)
    }
    files.sort();
    super::macho::ensure_embedded_dylibs_signed(&staged);
    super::macho::ensure_embedded_dylibs_signed(&imported);
    let binary = read(&imported.join(exe))?;
    write(&target.join("executable"), &binary)?;
    let icon_path = target.join("icon.png");
    let icon_entry = if let Some((_, icon_bytes)) =
        crate::unpacker::select_best_icon_from_app_dir(&staged, None)
    {
        write(&icon_path, &icon_bytes)?;
        Some("target/icon.png")
    } else {
        let _ = std::fs::remove_file(&icon_path);
        None
    };
    let mut manifest = serde_json::json!({"name":get("CFBundleDisplayName").or_else(||get("CFBundleName")).unwrap_or(exe),"bundleId":get("CFBundleIdentifier").ok_or("missing bundle ID")?,"executable":exe,"version":get("CFBundleShortVersionString").unwrap_or("unknown"),"minimumOS":get("MinimumOSVersion").unwrap_or("unknown"),"sdk":get("DTSDKName").unwrap_or("unknown"),"sha256":hash(&binary),"sourceIPA":source.canonicalize().map_err(|e|e.to_string())?,"bundleDirectory":dir.to_string_lossy(),"bundleFiles":files});
    if let Some(icon) = icon_entry {
        manifest["icon"] = serde_json::json!(icon);
    }
    write_json(&target.join("manifest.json"), &manifest)?;
    println!("{}", serde_json::to_string_pretty(&manifest).unwrap());
    Ok(())
}
fn stage_ipa_at(ipa: &Path, dest_root: &Path) -> Result<()> {
    let file = std::fs::File::open(ipa).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let (members, info) = collect_zip_members(&mut z)?;
    stage_bundle(&members, &info, ipa, dest_root, |m| read_zip_member(&mut z, m))
}
fn stage_app_at(app: &Path, dest_root: &Path) -> Result<()> {
    let (members, info) = collect_app_members(app)?;
    stage_bundle(&members, &info, app, dest_root, |m| {
        std::fs::read(m.file.as_ref().ok_or("member missing file source")?)
            .map_err(|e| e.to_string())
    })
}
fn stage_deb_at(deb: &Path, dest_root: &Path) -> Result<()> {
    let extracted = crate::deb::extract_deb_app(deb)?;
    let (members, info) = collect_app_members(&extracted.app_dir)?;
    stage_bundle(&members, &info, deb, dest_root, |m| {
        std::fs::read(m.file.as_ref().ok_or("member missing file source")?)
            .map_err(|e| e.to_string())
    })
}
pub fn prepare_ipa(ipa: Option<&Path>) -> Result<()> {
    write_probe_fixtures()?;
    let Some(ipa) = ipa else { return Ok(()) };
    if crate::deb::is_deb_path(ipa) {
        return stage_deb_at(ipa, &root());
    }
    stage_ipa_at(ipa, &root())
}
pub fn prepare_deb(deb: &Path) -> Result<()> {
    write_probe_fixtures()?;
    stage_deb_at(deb, &root())
}
pub fn prepare_app(app: &Path) -> Result<()> {
    if std::env::var_os("HM_PREPARE_DEBUG").is_some() {
        eprintln!("[prepare_app] input={:?} root={:?}", app, root());
    }
    write_probe_fixtures().map_err(|e| format!("write_probe_fixtures: {e}"))?;
    // stage_bundle wipes artifacts/imported/<App>.app before writing. When the
    // input bundle IS that staged copy (guest-only reinstall), snapshot it to a
    // temp dir first so the member reads below still have a source.
    let canonical = app.canonicalize().map_err(|e| e.to_string())?;
    let imported = root().join("artifacts/imported");
    if canonical.starts_with(&imported) {
        // Keep the original <Name>.app directory name: member naming and the
        // manifest's bundleDirectory derive from it.
        let file_name = canonical
            .file_name()
            .ok_or("invalid bundle")?
            .to_owned();
        let temp = std::env::temp_dir()
            .join(format!("harmonios-app-snapshot-{}", std::process::id()))
            .join(file_name);
        let _ = std::fs::remove_dir_all(&temp);
        let result = copy_dir(&canonical, &temp)
            .and_then(|_| stage_app_at(&temp, &root()));
        let _ = std::fs::remove_dir_all(&temp);
        result
    } else {
        stage_app_at(app, &root())
    }
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for entry in std::fs::read_dir(from).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        let target = to.join(path.file_name().ok_or("invalid bundle member")?);
        if path.is_dir() {
            copy_dir(&path, &target)?;
        } else {
            std::fs::copy(&path, &target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
pub fn pack_probe(input: &Path, out: &Path) -> Result<()> {
    let p = input.canonicalize().map_err(|e| e.to_string())?;
    if read(&p)? != probe(CODE) {
        return Err("only audited return-42 fixture is allowed".into());
    }
    let p = p
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    write(out,format!("// Generated by hm-tools. Original Mach-O bytes.\n.section .text.hm_guest,\"ax\",%progbits\n.p2align 14\n.global hm_packaged_probe_image\n.hidden hm_packaged_probe_image\n.type hm_packaged_probe_image,%object\nhm_packaged_probe_image:\n.incbin \"{p}\"\n.size hm_packaged_probe_image, .-hm_packaged_probe_image\n.section .note.GNU-stack,\"\",%progbits\n"))
}
pub fn darwin(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let mut asm = String::from("// Generated from owned Mach-O fixtures.\n");
    let mut h = String::from("#pragma once\n#include <stdint.h>\n");
    let probes = [
        (
            "getpid",
            vec![
                0xeb1f03ff, 0xd2800290, 0xd4001001, 0x54000042, 0xd65f03c0, 0x52800000, 0xd65f03c0,
            ],
        ),
        (
            "unix_error",
            vec![
                0xd28ffff0, 0xd4001001, 0x54000043, 0xd65f03c0, 0x52800000, 0xd65f03c0,
            ],
        ),
        ("mach_self", vec![0x92800370, 0xd4001001, 0xd65f03c0]),
        (
            "mach_error",
            vec![
                0x928fffd0, 0xd4001001, 0x54000042, 0xd65f03c0, 0x52800000, 0xd65f03c0,
            ],
        ),
    ];
    for (name, code) in probes {
        let b = probe(&u32s(&code));
        let path = out.join(format!("darwin_{name}.macho"));
        write(&path, &b)?;
        let p = path
            .canonicalize()
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        let sym = format!("hm_darwin_{name}_image");
        writeln!(asm,".section .text.hm_darwin,\"ax\",%progbits\n.p2align 14\n.global {sym}\n.hidden {sym}\n{sym}:").unwrap();
        let mut start = 0;
        for (i, &w) in code.iter().enumerate() {
            if w == 0xd4001001 {
                let at = 0x1000 + i * 4;
                writeln!(asm, ".incbin \"{p}\",{start},{}\n.word 0xd42909a0", at - start).unwrap();
                start = at + 4
            }
        }
        writeln!(asm, ".incbin \"{p}\",{start},{}", b.len() - start).unwrap();
        writeln!(
            h,
            "extern \"C\" const uint8_t {sym}[{}];\n#define HM_DARWIN_{}_CODE_SIZE {}",
            b.len(),
            name.to_uppercase(),
            code.len() * 4
        )
        .unwrap()
    }
    asm.push_str(".section .note.GNU-stack,\"\",%progbits\n");
    write(&out.join("darwin_probes.S"), asm)?;
    write(&out.join("darwin_probes.h"), h)
}
pub fn bootstrap(out: &Path, clang: &str, objcopy: &str) -> Result<()> {
    let source = out.join("entry.S");
    write(&source,".arch armv8.3-a\n.arch_extension pauth\n.text\n.org 0x1000\n.Lentry:\n pacibsp\n stp x29,x30,[sp,#-16]!\n adr x8,.Lslot\n ldr x9,[x8]\n mov x10,x8\n movk x10,#0x1234,lsl #48\n blraa x9,x10\n ldp x29,x30,[sp],#16\n autibsp\n ret\n.org 0x1100\n.Lcallee:\n mov w0,#42\n ret\n.org 0x4000\n.Lslot:\n .quad 0x8001123400001100\n")?;
    let obj = out.join("entry.o");
    let raw = out.join("entry.bin");
    run(Command::new(clang)
        .args(["--target=aarch64-linux-ohos", "-c"])
        .arg(&source)
        .arg("-o")
        .arg(&obj))?;
    run(Command::new(objcopy)
        .arg("--dump-section")
        .arg(format!(".text={}", raw.display()))
        .arg(&obj))?;
    let text = read(&raw)?;
    if text.len() != 0x4008 {
        return Err("unexpected fixture size".into());
    }
    let adr = super::cache::u32le(&text, 0x1008)?;
    let imm = ((adr >> 5) & 0x7ffff) << 2 | ((adr >> 29) & 3);
    let imm = ((imm << 11) as i32 >> 11) as i64;
    if 0x1008 + imm != 0x4000 {
        return Err("unresolved fixture ADR".into());
    }
    let mut starts = u32s(&[3, 0, 16, 0]);
    starts.extend(24u32.to_le_bytes());
    starts.extend(0x4000u16.to_le_bytes());
    starts.extend(9u16.to_le_bytes());
    starts.extend(0x4000u64.to_le_bytes());
    starts.extend(0u32.to_le_bytes());
    starts.extend(1u16.to_le_bytes());
    starts.extend(0u16.to_le_bytes());
    let mut payload = u32s(&[
        0,
        28,
        28 + starts.len() as u32,
        28 + starts.len() as u32,
        0,
        1,
        0,
    ]);
    payload.extend(starts);
    let mut cmds = segment("__TEXT", 0, 0, 0x4000, 5);
    cmds.extend(segment("__AUTH_CONST", 0x4000, 0x4000, 0x4000, 3));
    cmds.extend(segment(
        "__LINKEDIT",
        0x8000,
        0x8000,
        payload.len() as u64,
        1,
    ));
    cmds.extend(u32s(&[5, 288, 6, 68]));
    let mut state = vec![0; 272];
    state[256..264].copy_from_slice(&0x100001000u64.to_le_bytes());
    cmds.extend(state);
    cmds.extend(u32s(&[
        0x80000034,
        16,
        0x8000,
        payload.len() as u32,
        0x32,
        24,
        2,
        27 << 16,
        27 << 16,
        0,
    ]));
    let mut header = u32s(&[
        0xfeedfacf,
        0x100000c,
        0x80000002,
        7,
        6,
        cmds.len() as u32,
        0,
        0,
    ]);
    header.extend(cmds);
    let mut b = text;
    b.resize(0x8000, 0);
    b.extend(payload);
    b[..header.len()].copy_from_slice(&header);
    write(&out.join("bootstrap.macho"), b)
}

pub fn pack_cache_overlay(subcache: &Path, out_dir: &Path) -> Result<()> {
    use std::io::Seek as _;
    const FILE_OFF: u64 = 0x5ed_0000;
    const LEN: usize = 0x2_8000;
    const HEADER_OFF: usize = 0x2000;
    const TEXT_OFF: usize = 0x3830;
    const TEXT_LEN: usize = 0x1_d584;

    let mut file = std::fs::File::open(subcache)
        .map_err(|e| format!("open subcache {}: {e}", subcache.display()))?;
    file.seek(std::io::SeekFrom::Start(FILE_OFF))
        .map_err(|e| format!("seek subcache: {e}"))?;
    let mut buf = vec![0u8; LEN];
    file.read_exact(&mut buf)
        .map_err(|e| format!("read subcache overlay: {e}"))?;
    let magic = u32::from_le_bytes(buf[HEADER_OFF..HEADER_OFF + 4].try_into().unwrap());
    if magic != 0xfeed_facf {
        return Err(format!(
            "unexpected _SwiftData_SwiftUI Mach-O magic: {magic:#x}"
        ));
    }
    let probe_word = u32::from_le_bytes(buf[0x1_2ba4..0x1_2ba8].try_into().unwrap());
    if probe_word == 0 {
        return Err(format!(
            "subcache {} has zero-punched _SwiftData_SwiftUI __text pages",
            subcache.display()
        ));
    }
    let mut rewritten = 0usize;
    let mut off = TEXT_OFF;
    while off + 4 <= TEXT_OFF + TEXT_LEN {
        let word = u32::from_le_bytes(buf[off..off + 4].try_into().unwrap());
        if super::pacstrip::may_contain_pac(word) {
            let (replacement, _class) = super::pacstrip::rewrite_word(word);
            if let Some(new_word) = replacement {
                buf[off..off + 4].copy_from_slice(&new_word.to_le_bytes());
                rewritten += 1;
            }
        }
        off += 4;
    }
    std::fs::create_dir_all(out_dir)
        .map_err(|e| format!("create overlay out dir {}: {e}", out_dir.display()))?;
    let bin_path = out_dir.join("swiftdata_overlay.bin");
    write(&bin_path, &buf)?;
    let bin_abs = std::fs::canonicalize(&bin_path).unwrap_or(bin_path);
    let asm = format!(
        ".section .text.hm_cache_overlay,\"ax\",%progbits\n\
         .p2align 14\n\
         .global hm_swiftdata_overlay_begin\n\
         .hidden hm_swiftdata_overlay_begin\n\
         hm_swiftdata_overlay_begin:\n\
         .incbin \"{}\"\n\
         .global hm_swiftdata_overlay_end\n\
         .hidden hm_swiftdata_overlay_end\n\
         hm_swiftdata_overlay_end:\n\
         /* rewritten_pac_words={} */\n",
        bin_abs.display(),
        rewritten
    );
    write(&out_dir.join("swiftdata_overlay.S"), asm)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    const INFO_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key>
    <string>Test</string>
    <key>CFBundleIdentifier</key>
    <string>com.example.test</string>
    <key>CFBundleName</key>
    <string>Test</string>
    <key>CFBundleShortVersionString</key>
    <string>1.0</string>
</dict>
</plist>
"#;
    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "harmonios-fixtures-{}-{}-{:?}",
            tag,
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn fixture_app(dir: &Path) -> (PathBuf, Vec<u8>) {
        let app = dir.join("Test.app");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join("Info.plist"), INFO_PLIST).unwrap();
        let exe = vec![0xcf, 0xfa, 0xed, 0xfe, 7, 7, 7, 7];
        std::fs::write(app.join("Test"), &exe).unwrap();
        std::fs::write(app.join("resource.bin"), b"owned fixture bytes").unwrap();
        (app, exe)
    }
    fn fixture_ipa(dir: &Path, exe: &[u8]) -> PathBuf {
        let ipa = dir.join("Test.ipa");
        let file = std::fs::File::create(&ipa).unwrap();
        let mut z = zip::ZipWriter::new(file);
        let opts = zip::write::FileOptions::default();
        z.add_directory("Payload/Test.app/", opts).unwrap();
        for (name, bytes) in [
            ("Payload/Test.app/Info.plist", INFO_PLIST.as_bytes()),
            ("Payload/Test.app/Test", exe),
            ("Payload/Test.app/resource.bin", &b"owned fixture bytes"[..]),
        ] {
            z.start_file(name, opts).unwrap();
            z.write_all(bytes).unwrap();
        }
        z.finish().unwrap();
        ipa
    }
    #[test]
    fn app_bundle_stages_same_layout_as_equivalent_ipa() {
        let work = temp_dir("app-vs-ipa");
        let (app, exe) = fixture_app(&work);
        let ipa = fixture_ipa(&work, &exe);
        let app_dest = work.join("app-dest");
        let ipa_dest = work.join("ipa-dest");
        stage_app_at(&app, &app_dest).unwrap();
        stage_ipa_at(&ipa, &ipa_dest).unwrap();
        for rel in [
            "artifacts/imported/Test.app/Info.plist",
            "artifacts/imported/Test.app/Test",
            "artifacts/imported/Test.app/resource.bin",
            "harmonios/src/main/resources/rawfile/target/bundle/Info.plist",
            "harmonios/src/main/resources/rawfile/target/bundle/Test",
            "harmonios/src/main/resources/rawfile/target/bundle/resource.bin",
            "harmonios/src/main/resources/rawfile/target/executable",
        ] {
            assert_eq!(
                read(&app_dest.join(rel)).unwrap(),
                read(&ipa_dest.join(rel)).unwrap(),
                "staged bytes diverge at {rel}"
            );
        }
        let mut app_manifest: serde_json::Value = serde_json::from_slice(
            &read(&app_dest.join("harmonios/src/main/resources/rawfile/target/manifest.json"))
                .unwrap(),
        )
        .unwrap();
        let mut ipa_manifest: serde_json::Value = serde_json::from_slice(
            &read(&ipa_dest.join("harmonios/src/main/resources/rawfile/target/manifest.json"))
                .unwrap(),
        )
        .unwrap();
        // The recorded source path necessarily differs between the two inputs.
        for manifest in [&mut app_manifest, &mut ipa_manifest] {
            manifest.as_object_mut().unwrap().remove("sourceIPA");
        }
        assert_eq!(app_manifest, ipa_manifest);
        let _ = std::fs::remove_dir_all(&work);
    }
    #[test]
    fn app_bundle_rejects_missing_info_plist() {
        let work = temp_dir("missing-plist");
        let app = work.join("Test.app");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join("Test"), b"binary").unwrap();
        let err = stage_app_at(&app, &work.join("dest")).unwrap_err();
        assert_eq!(err, "missing top-level App Info.plist");
        let _ = std::fs::remove_dir_all(&work);
    }
    #[test]
    #[cfg(unix)]
    fn app_bundle_rejects_symlink_members() {
        let work = temp_dir("symlink");
        let (app, _) = fixture_app(&work);
        std::os::unix::fs::symlink("Test", app.join("linked-binary")).unwrap();
        let err = stage_app_at(&app, &work.join("dest")).unwrap_err();
        assert!(
            err.starts_with("unsafe/duplicate app member:"),
            "unexpected error: {err}"
        );
        let _ = std::fs::remove_dir_all(&work);
    }
}
