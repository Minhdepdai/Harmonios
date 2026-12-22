//! Camera profile & preference preparation for Harmonios iOS roots.
//!
//! Configures `AVCaptureSession.plist`, installs `System/Library/MediaCapture/ISP.mediacapture`,
//! seeds JPEG default encoding (`com.apple.camera.plist`) and disables robust panorama
//! (`com.apple.act.plist`) so `/usr/libexec/cameracaptured` runs cleanly against the
//! HarmonyOS camera bridge without pinning large Apple-ISP memory pools.

use plist::{Dictionary, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, String>;

pub const CAMERA_PROFILE_D27: &str =
    "System/Library/PrivateFrameworks/CMCapture.framework/D27/AVCaptureSession.plist";
pub const CAMERA_PROFILE_D28: &str =
    "System/Library/PrivateFrameworks/CMCapture.framework/D28/AVCaptureSession.plist";
pub const CAMERA_PROFILE_J310: &str =
    "System/Library/PrivateFrameworks/CMCapture.framework/J310/AVCaptureSession.plist";
pub const ISP_MODULE_REL_PATH: &str = "System/Library/MediaCapture/ISP.mediacapture";
pub const ULTRA_WIDE_CAMERA: &str = "Back Ultra Wide Camera";
const PAD_FRONT_CAMERA: &str = "Front Ultra Wide Camera";

#[derive(Debug, Clone)]
pub struct CameraLensSpec {
    pub width: u32,
    pub height: u32,
    pub pixel_size: Option<f64>,
    pub focal_length: Option<f64>,
    pub lens_f_number: Option<f64>,
    pub has_auto_focus: Option<bool>,
}

fn lens_kind(name: &str) -> Option<(i64, &'static str)> {
    match name {
        "Back Camera" => Some((5, "PortTypeBack")),
        ULTRA_WIDE_CAMERA => Some((6, "PortTypeBackSuperWide")),
        "Front Camera" => Some((7, "PortTypeFront")),
        _ => None,
    }
}

fn profile_lens_name(unique: &str) -> Option<&'static str> {
    match unique {
        "Back Camera" => return Some("Back Camera"),
        "Front Camera" => return Some("Front Camera"),
        ULTRA_WIDE_CAMERA => return Some(ULTRA_WIDE_CAMERA),
        _ => {}
    }
    let folded: String = unique
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(|c| c.to_lowercase())
        .collect();
    if folded.starts_with("back")
        && (folded.contains("ultrawide") || folded.contains("superwide"))
        && !folded.contains("dual")
        && !folded.contains("triple")
    {
        return Some(ULTRA_WIDE_CAMERA);
    }
    None
}

fn validate_lens(name: &str, lens: &CameraLensSpec) -> Result<()> {
    if lens_kind(name).is_none()
        || lens.width == 0
        || lens.height == 0
        || lens.width > 4096
        || lens.height > 4096
        || u64::from(lens.width) * u64::from(lens.height) > 4096 * 3072
        || ((lens.width | lens.height) & 1) != 0
    {
        return Err(format!(
            "unsupported camera {name:?} geometry {}x{}",
            lens.width, lens.height
        ));
    }
    Ok(())
}

/// Transform a stock Apple `AVCaptureSession.plist` byte slice for the Harmonios camera bridge.
pub fn configure_camera_profile(
    source_plist: &[u8],
    lenses: &BTreeMap<String, CameraLensSpec>,
    with_mic: bool,
) -> Result<Vec<u8>> {
    for (name, lens) in lenses {
        validate_lens(name, lens)?;
    }

    let root = Value::from_reader(std::io::Cursor::new(source_plist))
        .map_err(|e| format!("parse AVCaptureSession.plist: {e}"))?;
    let mut profile = root
        .into_dictionary()
        .ok_or_else(|| "AVCaptureSession.plist root is not a dictionary".to_string())?;

    let devices = profile
        .get("AVCaptureDevices")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut microphone: Option<Value> = None;
    let mut back_presets = Dictionary::new();
    let mut has_front = false;

    for entry in &devices {
        let Some(dev) = entry.as_dictionary() else {
            continue;
        };
        match dev.get("uniqueName").and_then(Value::as_string) {
            Some("Microphone") => microphone = Some(entry.clone()),
            Some("Back Camera") => {
                if let Some(p) = dev
                    .get("MultiStream")
                    .and_then(Value::as_dictionary)
                    .and_then(|m| m.get("AVCaptureSessionPresets"))
                    .and_then(Value::as_dictionary)
                {
                    back_presets = p.clone();
                }
            }
            Some("Front Camera") => has_front = true,
            _ => {}
        }
    }

    let mut active: Vec<Value> = Vec::new();
    let mut seen: std::collections::BTreeSet<&'static str> = std::collections::BTreeSet::new();

    for entry in devices {
        let Some(mut device) = entry.into_dictionary() else {
            continue;
        };
        let unique = device
            .get("uniqueName")
            .and_then(Value::as_string)
            .unwrap_or("")
            .to_string();
        let mut name = profile_lens_name(&unique);
        if unique == PAD_FRONT_CAMERA && !has_front {
            name = Some("Front Camera");
            device.insert("uniqueName".into(), Value::String("Front Camera".into()));
            device.remove("geometricDistortionCorrection");
            device.remove("GeometricDistortionCorrectionExpandsImageDimensions");
        }
        let Some(canon_name) = name else {
            continue;
        };
        let Some(lens) = lenses.get(canon_name) else {
            continue;
        };
        if !seen.insert(canon_name) {
            continue;
        }

        let mut presets = device
            .get("MultiStream")
            .and_then(Value::as_dictionary)
            .and_then(|m| m.get("AVCaptureSessionPresets"))
            .and_then(Value::as_dictionary)
            .cloned()
            .unwrap_or_default();

        if presets.is_empty() && canon_name == ULTRA_WIDE_CAMERA {
            for k in back_presets.keys() {
                presets.insert(k.clone(), Value::Dictionary(Dictionary::new()));
            }
        }
        if presets.is_empty() {
            if canon_name == ULTRA_WIDE_CAMERA {
                seen.remove(canon_name);
                continue;
            }
            return Err(format!("{canon_name} has no D27 session presets"));
        }

        let format_key = format!("{}x{}", lens.width, lens.height);
        let mut formats = Dictionary::new();
        formats.insert("Common".into(), Value::Dictionary(Dictionary::new()));
        let mut native_fmt = Dictionary::new();
        native_fmt.insert("Width".into(), Value::Integer(i64::from(lens.width).into()));
        native_fmt.insert("Height".into(), Value::Integer(i64::from(lens.height).into()));
        native_fmt.insert(
            "CaptureStreamFormat".into(),
            Value::String(format_key.clone()),
        );
        native_fmt.insert("MaxFrameRateOverride".into(), Value::Integer(30.into()));
        formats.insert(format_key.clone(), Value::Dictionary(native_fmt));

        let mut video_key = format_key.clone();
        if lens.width >= 1280 && lens.height >= 720 {
            video_key = "720p30".into();
            let mut hd = Dictionary::new();
            hd.insert("Width".into(), Value::Integer(1280.into()));
            hd.insert("Height".into(), Value::Integer(720.into()));
            hd.insert(
                "CaptureStreamFormat".into(),
                Value::String(format_key.clone()),
            );
            hd.insert("MaxFrameRateOverride".into(), Value::Integer(30.into()));
            formats.insert(video_key.clone(), Value::Dictionary(hd));
        }

        let preset_names: Vec<String> = presets.keys().cloned().collect();
        for p in preset_names {
            if p == "Common" {
                continue;
            }
            let mut chosen = video_key.clone();
            if p.contains("Photo") {
                chosen = format_key.clone();
            } else {
                for (w, h) in [(640u32, 480u32), (1920, 1080), (3840, 2160)] {
                    let key = format!("{w}x{h}");
                    if p.ends_with(&key) && lens.width >= w && lens.height >= h {
                        chosen = key.clone();
                        let mut sz = Dictionary::new();
                        sz.insert("Width".into(), Value::Integer(i64::from(w).into()));
                        sz.insert("Height".into(), Value::Integer(i64::from(h).into()));
                        sz.insert(
                            "CaptureStreamFormat".into(),
                            Value::String(format_key.clone()),
                        );
                        sz.insert("MaxFrameRateOverride".into(), Value::Integer(30.into()));
                        formats.insert(key, Value::Dictionary(sz));
                        break;
                    }
                }
            }
            let mut cfg = Dictionary::new();
            cfg.insert("DeviceFormat".into(), Value::String(chosen));
            cfg.insert("MinFrameRate".into(), Value::Integer(15.into()));
            cfg.insert("MaxFrameRate".into(), Value::Integer(30.into()));
            presets.insert(p, Value::Dictionary(cfg));
        }

        if device.contains_key("visionDataDeliverySupported") {
            device.insert("visionDataDeliverySupported".into(), Value::Boolean(false));
        }
        device.insert(
            "stillImageNoiseReductionAndFusionScheme".into(),
            Value::Integer(0.into()),
        );

        let mut stream_fmt = Dictionary::new();
        stream_fmt.insert(
            "SensorWidth".into(),
            Value::Integer(i64::from(lens.width).into()),
        );
        stream_fmt.insert(
            "SensorHeight".into(),
            Value::Integer(i64::from(lens.height).into()),
        );
        stream_fmt.insert("MaxFrameRate".into(), Value::Integer(30.into()));
        let mut fig_formats = Dictionary::new();
        fig_formats.insert(format_key, Value::Dictionary(stream_fmt));

        let mut multi = Dictionary::new();
        multi.insert("AVCaptureSessionPresets".into(), Value::Dictionary(presets));
        multi.insert("AVCaptureDeviceFormats".into(), Value::Dictionary(formats));
        multi.insert(
            "FigCaptureStreamFormats".into(),
            Value::Dictionary(fig_formats),
        );
        device.insert("MultiStream".into(), Value::Dictionary(multi));

        if let Some(af) = lens.has_auto_focus {
            device.insert("hasAutoFocus".into(), Value::Boolean(af));
            if !af {
                device.insert("smoothAutoFocusSupported".into(), Value::Boolean(false));
            }
        }

        let mut props = Dictionary::new();
        if let Some(v) = lens.pixel_size {
            props.insert("PixelSize".into(), Value::Real(v));
        }
        if let Some(v) = lens.focal_length {
            props.insert("FocalLength".into(), Value::Real(v));
        }
        if let Some(v) = lens.lens_f_number {
            props.insert("LensFNumber".into(), Value::Real(v));
        }
        device.insert("HarmoniosLensProperties".into(), Value::Dictionary(props));

        if let Some((stream_id, port_type)) = lens_kind(canon_name) {
            device.insert("HarmoniosStream".into(), Value::Integer(stream_id.into()));
            device.insert(
                "HarmoniosPortType".into(),
                Value::String(port_type.into()),
            );
        }
        active.push(Value::Dictionary(device));
    }

    let mut want = lenses.len();
    if lenses.contains_key(ULTRA_WIDE_CAMERA) && !seen.contains(ULTRA_WIDE_CAMERA) {
        want = want.saturating_sub(1);
    }
    if active.is_empty() || active.len() != want {
        return Err("no matching D27 profile for the available lenses".into());
    }

    if with_mic {
        if let Some(mic) = microphone {
            active.push(mic);
        }
    }
    profile.insert("AVCaptureDevices".into(), Value::Array(active));

    // Trim initial camera memory pools and disable Apple-ISP/Neural effects unused
    // by the NV12 passthrough bridge.
    if let Some(common) = profile
        .get_mut("AVCaptureDeviceCommonSettings")
        .and_then(Value::as_dictionary_mut)
    {
        if let Some(pools) = common
            .get_mut("initialMemoryPoolSizeDistributionsMB")
            .and_then(Value::as_dictionary_mut)
        {
            pools.insert("Default".into(), Value::Integer(8.into()));
            pools.insert("RealTime".into(), Value::Integer(24.into()));
            pools.insert("WriteCombine".into(), Value::Integer(4.into()));
        }
        for key in [
            "BackgroundBlurSupported",
            "BackgroundReplacementSupported",
            "ReactionEffectsSupported",
            "StudioLightingSupported",
            "smartCameraSupported",
            "softISPSupported",
            "livePhotoVitalityScoringSupported",
            "objectDetectionSupported",
            "faceTrackingSupported",
            "visionDataDeliverySupported",
        ] {
            if common.contains_key(key) {
                common.insert(key.into(), Value::Boolean(false));
            }
        }
        for key in ["SemanticRenderingVersion", "SWFRVersion", "DCProcessorVersion"] {
            if common.contains_key(key) {
                common.insert(key.into(), Value::Integer(0.into()));
            }
        }
    }

    let mut out = Vec::new();
    Value::Dictionary(profile)
        .to_writer_binary(&mut out)
        .map_err(|e| format!("encode AVCaptureSession.plist: {e}"))?;
    Ok(out)
}

fn seed_pref_if_absent(ios_root: &Path, file: &str, key: &str, value: Value) -> Result<()> {
    let path = ios_root
        .join("private/var/mobile/Library/Preferences")
        .join(file);
    let mut dict = if path.is_file() {
        Value::from_file(&path)
            .ok()
            .and_then(Value::into_dictionary)
            .unwrap_or_default()
    } else {
        Dictionary::new()
    };
    if dict.contains_key(key) {
        return Ok(());
    }
    dict.insert(key.into(), value);
    if key == "CAMUserPreferenceCaptureEncodingBehavior" {
        dict.insert(
            "CAMUserPreferenceDidPerformSpatialOverCaptureHighEfficiencyUpgrade".into(),
            Value::Boolean(true),
        );
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    Value::Dictionary(dict)
        .to_file_binary(&path)
        .map_err(|e| format!("write {}: {e}", path.display()))
}

/// Install `ISP.mediacapture` and configure `AVCaptureSession.plist` + default camera prefs.
pub fn install_camera_provider_to_root(
    ios_root: &Path,
    isp_module_bytes: &[u8],
    lenses: &BTreeMap<String, CameraLensSpec>,
    with_mic: bool,
) -> Result<PathBuf> {
    if isp_module_bytes.is_empty() {
        return Err("empty camera provider module".into());
    }
    let j310 = ios_root.join(CAMERA_PROFILE_J310);
    let d28 = ios_root.join(CAMERA_PROFILE_D28);
    let d27 = ios_root.join(CAMERA_PROFILE_D27);
    let profile_path = if j310.is_file() {
        j310
    } else if d28.is_file() {
        d28
    } else {
        d27.clone()
    };
    let backup = PathBuf::from(format!("{}.harmonios-original", profile_path.display()));
    let source = if backup.is_file() {
        fs::read(&backup).map_err(|e| e.to_string())?
    } else {
        let raw = fs::read(&profile_path)
            .map_err(|e| format!("read {}: {e}", profile_path.display()))?;
        fs::write(&backup, &raw).map_err(|e| e.to_string())?;
        raw
    };

    let configured = configure_camera_profile(&source, lenses, with_mic)?;

    let target = ios_root.join(ISP_MODULE_REL_PATH);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&target, isp_module_bytes).map_err(|e| e.to_string())?;
    fs::write(&profile_path, &configured).map_err(|e| e.to_string())?;
    if profile_path != d27 {
        if let Some(parent) = d27.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(&d27, &configured).map_err(|e| e.to_string())?;
    }

    seed_pref_if_absent(
        ios_root,
        "com.apple.camera.plist",
        "CAMUserPreferenceCaptureEncodingBehavior",
        Value::Integer(1.into()),
    )?;
    if lenses.contains_key("Back Camera") {
        seed_pref_if_absent(
            ios_root,
            "com.apple.act.plist",
            "robustPano.enable",
            Value::Boolean(false),
        )?;
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_profile() -> Vec<u8> {
        let mut back_presets = Dictionary::new();
        back_presets.insert(
            "AVCaptureSessionPresetPhoto".into(),
            Value::Dictionary(Dictionary::new()),
        );
        back_presets.insert(
            "AVCaptureSessionPreset1280x720".into(),
            Value::Dictionary(Dictionary::new()),
        );
        let mut back_multi = Dictionary::new();
        back_multi.insert(
            "AVCaptureSessionPresets".into(),
            Value::Dictionary(back_presets),
        );
        let mut back = Dictionary::new();
        back.insert("uniqueName".into(), Value::String("Back Camera".into()));
        back.insert("MultiStream".into(), Value::Dictionary(back_multi));
        back.insert("visionDataDeliverySupported".into(), Value::Boolean(true));

        let mut front_presets = Dictionary::new();
        front_presets.insert(
            "AVCaptureSessionPresetPhoto".into(),
            Value::Dictionary(Dictionary::new()),
        );
        let mut front_multi = Dictionary::new();
        front_multi.insert(
            "AVCaptureSessionPresets".into(),
            Value::Dictionary(front_presets),
        );
        let mut front = Dictionary::new();
        front.insert("uniqueName".into(), Value::String("Front Camera".into()));
        front.insert("MultiStream".into(), Value::Dictionary(front_multi));

        let mut common = Dictionary::new();
        common.insert("BackgroundBlurSupported".into(), Value::Boolean(true));
        common.insert("SemanticRenderingVersion".into(), Value::Integer(3.into()));

        let mut root = Dictionary::new();
        root.insert(
            "AVCaptureDevices".into(),
            Value::Array(vec![Value::Dictionary(back), Value::Dictionary(front)]),
        );
        root.insert(
            "AVCaptureDeviceCommonSettings".into(),
            Value::Dictionary(common),
        );

        let mut buf = Vec::new();
        Value::Dictionary(root).to_writer_binary(&mut buf).unwrap();
        buf
    }

    #[test]
    fn configures_back_and_front_lenses_and_disables_isp_effects() {
        let mut lenses = BTreeMap::new();
        lenses.insert(
            "Back Camera".into(),
            CameraLensSpec {
                width: 1280,
                height: 720,
                pixel_size: Some(1.4),
                focal_length: Some(4.2),
                lens_f_number: Some(1.8),
                has_auto_focus: Some(true),
            },
        );
        lenses.insert(
            "Front Camera".into(),
            CameraLensSpec {
                width: 1280,
                height: 720,
                pixel_size: None,
                focal_length: None,
                lens_f_number: None,
                has_auto_focus: Some(false),
            },
        );
        let out = configure_camera_profile(&sample_profile(), &lenses, false).unwrap();
        let parsed = Value::from_reader(std::io::Cursor::new(out))
            .unwrap()
            .into_dictionary()
            .unwrap();
        let devs = parsed.get("AVCaptureDevices").unwrap().as_array().unwrap();
        assert_eq!(devs.len(), 2);
        let back = devs[0].as_dictionary().unwrap();
        assert_eq!(back.get("HarmoniosStream").unwrap().as_signed_integer(), Some(5));
        assert_eq!(back.get("HarmoniosPortType").unwrap().as_string(), Some("PortTypeBack"));
        assert_eq!(back.get("visionDataDeliverySupported").unwrap().as_boolean(), Some(false));
        let front = devs[1].as_dictionary().unwrap();
        assert_eq!(front.get("HarmoniosStream").unwrap().as_signed_integer(), Some(7));
        assert_eq!(front.get("smoothAutoFocusSupported").unwrap().as_boolean(), Some(false));
        let common = parsed
            .get("AVCaptureDeviceCommonSettings")
            .unwrap()
            .as_dictionary()
            .unwrap();
        assert_eq!(common.get("BackgroundBlurSupported").unwrap().as_boolean(), Some(false));
        assert_eq!(common.get("SemanticRenderingVersion").unwrap().as_signed_integer(), Some(0));
    }
}
