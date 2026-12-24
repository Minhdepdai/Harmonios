//! `lite-pack` — zero-dependency CLI for initializing and verifying
//! HarmoniosLite standalone iOS app packages.

#[allow(dead_code)]
mod aot_opt;
#[allow(dead_code)]
mod ipa;
mod manifest;

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use aot_opt::{inspect_opt, HotClusterProfile};
use manifest::{init_app, verify_manifest, InitAppOptions};

fn usage() -> &'static str {
    "Usage:
  lite-pack init-app --bundle-id <id> --name <name> --executable <exe> --soname <libhm_target_*.so> --out <dir> [--app-dir <dir>]
  lite-pack verify <manifest.json>
  lite-pack inspect-opt --app-dir <dir> --bundle-id <id> [--out <dir>]"
}

fn run(args: &[String]) -> Result<String, String> {
    if args.len() < 2 {
        return Err(usage().to_string());
    }

    match args[1].as_str() {
        "init-app" => {
            let mut bundle_id = None;
            let mut name = None;
            let mut executable = None;
            let mut soname = None;
            let mut out_dir = None;
            let mut app_dir = None;

            let mut i = 2;
            while i < args.len() {
                let flag = args[i].as_str();
                if i + 1 >= args.len() {
                    return Err(format!("missing value for {flag}\n{}", usage()));
                }
                let val = args[i + 1].clone();
                match flag {
                    "--bundle-id" => bundle_id = Some(val),
                    "--name" => name = Some(val),
                    "--executable" => executable = Some(val),
                    "--soname" => soname = Some(val),
                    "--out" => out_dir = Some(PathBuf::from(val)),
                    "--app-dir" => app_dir = Some(PathBuf::from(val)),
                    other => return Err(format!("unknown option '{other}'\n{}", usage())),
                }
                i += 2;
            }

            let opts = InitAppOptions {
                bundle_id: bundle_id.ok_or_else(|| format!("missing --bundle-id\n{}", usage()))?,
                name: name.ok_or_else(|| format!("missing --name\n{}", usage()))?,
                executable: executable
                    .ok_or_else(|| format!("missing --executable\n{}", usage()))?,
                soname: soname.ok_or_else(|| format!("missing --soname\n{}", usage()))?,
                out_dir: out_dir.ok_or_else(|| format!("missing --out\n{}", usage()))?,
            };

            let pkg = init_app(&opts)?;
            let mut aot_summary = String::new();
            if let Some(dir) = app_dir {
                let opt = inspect_opt(&dir, &opts.bundle_id, Some(&opts.out_dir))?;
                let mut macho_note = String::new();
                let exe_path = dir.join(&opts.executable);
                if exe_path.is_file() {
                    if let Ok(bytes) = std::fs::read(&exe_path) {
                        if let Ok(img) = lite_pager::macho::parse(&bytes) {
                            macho_note = format!(
                                "\n  machoArch: {} (segments={}, entryVm={:#x}, span={:#x})",
                                img.architecture,
                                img.segments.len(),
                                img.entry_vm_address.unwrap_or(0),
                                img.mapped_vm_span
                            );
                        }
                    }
                }
                aot_summary = format!(
                    "\n  aotGotPatches: {} ({} rules)\n  aotShaders: {} ({} metallibs)\n  aotHotClusters: {} ({} records){}",
                    opt.got_patches_path.display(),
                    opt.got_rule_count,
                    opt.shader_prewarm_path.display(),
                    opt.metallib_count,
                    opt.hot_clusters_path.display(),
                    opt.hot_cluster_count,
                    macho_note
                );
            }
            Ok(format!(
                "Initialized standalone app package:\n  manifest: {}\n  shortcut: {}\n  guest-data: {}{}",
                pkg.manifest_path.display(),
                pkg.shortcut_path.display(),
                pkg.guest_data_path.display(),
                aot_summary
            ))
        }
        "verify" => {
            if args.len() != 3 {
                return Err(format!("verify expects <manifest.json>\n{}", usage()));
            }
            let path = PathBuf::from(&args[2]);
            let report = verify_manifest(&path)?;
            let mut aot_status = "none".to_string();
            if let Some(parent) = path.parent() {
                let hot_path = parent.join(HotClusterProfile::filename_for_bundle(&report.bundle_id));
                if hot_path.is_file() {
                    let profile = HotClusterProfile::read_from_file(&hot_path)?;
                    aot_status = format!("{} ({} hot clusters)", hot_path.display(), profile.records.len());
                }
            }
            Ok(format!(
                "Verified standalone app package:\n  bundleId: {}\n  soname: {}\n  guestData: {}\n  sharedHsps: {}\n  aotHotClusters: {}",
                report.bundle_id,
                report.soname,
                report.guest_data_path.display(),
                report.shared_hsps.join(", "),
                aot_status
            ))
        }
        "inspect-opt" => {
            let mut app_dir = None;
            let mut bundle_id = None;
            let mut out_dir = None;

            let mut i = 2;
            while i < args.len() {
                let flag = args[i].as_str();
                if i + 1 >= args.len() {
                    return Err(format!("missing value for {flag}\n{}", usage()));
                }
                let val = args[i + 1].clone();
                match flag {
                    "--app-dir" => app_dir = Some(PathBuf::from(val)),
                    "--bundle-id" => bundle_id = Some(val),
                    "--out" => out_dir = Some(PathBuf::from(val)),
                    other => return Err(format!("unknown option '{other}'\n{}", usage())),
                }
                i += 2;
            }

            let app_dir = app_dir.ok_or_else(|| format!("missing --app-dir\n{}", usage()))?;
            let bundle_id =
                bundle_id.ok_or_else(|| format!("missing --bundle-id\n{}", usage()))?;

            let report = inspect_opt(&app_dir, &bundle_id, out_dir.as_deref())?;
            Ok(format!(
                "Inspected AOT optimization artifacts for {}:\n  gotPatches: {} ({} rules)\n  shaderPrewarm: {} ({} metallibs, {} bytes)\n  hotClusters: {} ({} records)",
                report.bundle_id,
                report.got_patches_path.display(),
                report.got_rule_count,
                report.shader_prewarm_path.display(),
                report.metallib_count,
                report.metallib_total_bytes,
                report.hot_clusters_path.display(),
                report.hot_cluster_count
            ))
        }
        "-h" | "--help" | "help" => Ok(usage().to_string()),
        other => Err(format!("unknown subcommand '{other}'\n{}", usage())),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    match run(&args) {
        Ok(msg) => {
            println!("{msg}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn cli_inspect_opt_parses_flags_and_emits_artifacts() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "lite_pack_cli_opt_{}_{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).expect("create dir");
        fs::write(dir.join("Shaders.metallib"), b"MTLB_CLI").expect("write metallib");

        let args = vec![
            "lite-pack".to_string(),
            "inspect-opt".to_string(),
            "--app-dir".to_string(),
            dir.to_string_lossy().into_owned(),
            "--bundle-id".to_string(),
            "com.example.cli".to_string(),
        ];
        let out = run(&args).expect("inspect-opt cli");
        assert!(out.contains("com.example.cli"));
        assert!(out.contains("11 rules"));
        assert!(out.contains("1 metallibs"));
        assert!(dir.join("got_patches.json").is_file());
        assert!(dir.join("shader_prewarm.json").is_file());
        assert!(dir.join("hot_clusters_com.example.cli.bin").is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_init_app_with_app_dir_emits_and_verifies_aot_cache() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "lite_pack_init_aot_{}_{}",
            std::process::id(),
            nanos
        ));
        let app_dir = base.join("Demo.app");
        let out_dir = base.join("pkg");
        fs::create_dir_all(&app_dir).expect("create app_dir");
        fs::write(app_dir.join("Shaders.metallib"), b"MTLB_DEMO").expect("write metallib");

        let init_args = vec![
            "lite-pack".to_string(),
            "init-app".to_string(),
            "--bundle-id".to_string(),
            "com.example.demo".to_string(),
            "--name".to_string(),
            "Demo".to_string(),
            "--executable".to_string(),
            "Demo".to_string(),
            "--soname".to_string(),
            "libhm_target_demo.so".to_string(),
            "--out".to_string(),
            out_dir.to_string_lossy().into_owned(),
            "--app-dir".to_string(),
            app_dir.to_string_lossy().into_owned(),
        ];
        let out = run(&init_args).expect("init-app with --app-dir");
        assert!(out.contains("aotGotPatches:"));
        assert!(out.contains("aotHotClusters:"));

        let verify_args = vec![
            "lite-pack".to_string(),
            "verify".to_string(),
            out_dir.join("manifest.json").to_string_lossy().into_owned(),
        ];
        let verified = run(&verify_args).expect("verify with valid HMLHC001");
        assert!(verified.contains("hot_clusters_com.example.demo.bin"));

        // Corrupt HMLHC001 and ensure verify catches it.
        let hot_path = out_dir.join("hot_clusters_com.example.demo.bin");
        let mut bytes = fs::read(&hot_path).unwrap();
        bytes[0] = b'X';
        fs::write(&hot_path, bytes).unwrap();
        assert!(run(&verify_args).is_err());

        let _ = fs::remove_dir_all(&base);
    }
}
