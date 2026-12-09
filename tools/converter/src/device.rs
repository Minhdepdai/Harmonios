use std::path::PathBuf;
use std::process::Command;

pub struct DeviceManager {
    pub hdc_path: PathBuf,
}

impl DeviceManager {
    pub fn new() -> Result<Self, String> {
        let hdc_path = find_hdc().ok_or_else(|| {
            "Could not locate 'hdc' binary. Please ensure DevEco Studio toolchains are in your PATH.".to_string()
        })?;
        Ok(Self { hdc_path })
    }

    pub fn list_targets(&self) -> Result<Vec<String>, String> {
        let output = Command::new(&self.hdc_path)
            .arg("list")
            .arg("targets")
            .output()
            .map_err(|e| format!("Failed to execute hdc: {e}"))?;

        let stdout = String::from_utf8_lossy(&output.stdout);
        if !output.status.success() {
            return Err(format!(
                "hdc list targets failed: {} {}",
                stdout.trim(),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let mut targets = Vec::new();
        for line in stdout.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty()
                && !trimmed.contains("[Fail]")
                && !trimmed.contains("No any target")
                && !trimmed.contains("empty")
            {
                targets.push(trimmed.to_string());
            }
        }
        Ok(targets)
    }

    pub fn resolve_device(&self, user_device: Option<&str>) -> Result<String, String> {
        let targets = self.list_targets()?;
        select_device(&targets, user_device, false)
    }

    pub fn resolve_deployment_device(&self, user_device: Option<&str>) -> Result<String, String> {
        let targets = self.list_targets()?;
        select_device(&targets, user_device, true)
    }

    pub fn list_apps_on_device(&self, device: &str) -> Result<Vec<String>, String> {
        let output = Command::new(&self.hdc_path)
            .args([
                "-t",
                device,
                "shell",
                "ls",
                "/data/app/el2/100/base/fun.oboard.harmonios/haps/harmonios/files/apps",
            ])
            .output()
            .map_err(|e| format!("Failed to list apps on device: {e}"))?;

        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut apps = Vec::new();
        for line in stdout.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && trimmed.ends_with(".app") {
                apps.push(trimmed.to_string());
            }
        }
        Ok(apps)
    }

    pub fn remove_app_from_device(&self, device: &str, app_dir_name: &str) -> Result<(), String> {
        let target_dir = format!(
            "/data/app/el2/100/base/fun.oboard.harmonios/haps/harmonios/files/apps/{}",
            app_dir_name
        );
        let output = Command::new(&self.hdc_path)
            .args(["-t", device, "shell", "rm", "-rf", &target_dir])
            .output()
            .map_err(|e| format!("Failed to remove app on device: {e}"))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!("Failed to delete {target_dir}: {stderr}"));
        }
        Ok(())
    }
}

fn select_device(
    targets: &[String],
    requested: Option<&str>,
    require_explicit_when_multiple: bool,
) -> Result<String, String> {
    if targets.is_empty() {
        return Err("No HarmonyOS device connected via HDC. Run 'hdc list targets' after connecting via USB or Wi-Fi.".into());
    }
    if let Some(device) = requested {
        if targets.iter().any(|target| target == device) {
            return Ok(device.into());
        }
        return Err(format!(
            "Specified device '{device}' not found. Available targets: {}",
            targets.join(", ")
        ));
    }
    if require_explicit_when_multiple && targets.len() > 1 {
        return Err(format!(
            "Multiple HDC targets connected ({}). Specify --device <id>.",
            targets.join(", ")
        ));
    }
    Ok(targets[0].clone())
}

fn find_hdc() -> Option<PathBuf> {
    if let Ok(path) = which::which("hdc") {
        return Some(path);
    }

    let candidates = [
        "/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc",
        "/Applications/DevEco-Studio.app/Contents/sdk/HarmonyOS-NEXT-DB6/openharmony/toolchains/hdc",
    ];

    for c in &candidates {
        let p = PathBuf::from(c);
        if p.is_file() {
            return Some(p);
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::select_device;

    #[test]
    fn deployment_requires_an_explicit_choice_with_multiple_targets() {
        let targets = ["usb".into(), "wifi".into()];
        assert_eq!(select_device(&targets[..1], None, true).unwrap(), "usb");
        assert!(select_device(&targets, None, true).unwrap_err().contains("--device"));
        assert_eq!(select_device(&targets, Some("wifi"), true).unwrap(), "wifi");
        assert!(select_device(&targets, Some("absent"), true).is_err());
        assert!(select_device(&[], None, true).is_err());
        assert_eq!(select_device(&targets, None, false).unwrap(), "usb");
    }
}

mod which {
    use std::env;
    use std::path::PathBuf;

    pub fn which(name: &str) -> Result<PathBuf, ()> {
        if let Ok(paths) = env::var("PATH") {
            for path_str in env::split_paths(&paths) {
                let candidate = path_str.join(name);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
        Err(())
    }
}
