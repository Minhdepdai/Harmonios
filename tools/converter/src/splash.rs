use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use lzfse_rust::LzfseRingDecoder;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Serializable splash screen specification written to `resources/rawfile/target/splash.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplashSpec {
    pub background_color: String,
    pub background_color_dark: String,
    pub elements: Vec<SplashElement>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum SplashElement {
    Image {
        file: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        file_dark: Option<String>,
        /// One of: "fill", "contain", "cover", "center"
        content_mode: String,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        #[serde(skip_serializing_if = "Option::is_none")]
        point_width: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        point_height: Option<f64>,
        full_screen: bool,
    },
    Rect {
        color: String,
        color_dark: String,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    },
    Label {
        text: String,
        color: String,
        color_dark: String,
        font_size: f64,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    },
}

/// Complete extracted splash screen: JSON spec plus generated PNG asset files
/// (keyed by relative path under `resources/rawfile/`, e.g. `target/splash_0.png`).
#[derive(Debug, Clone)]
pub struct ExtractedSplash {
    pub spec: SplashSpec,
    pub assets: Vec<(String, Vec<u8>)>,
}

#[derive(Debug, Clone, Copy)]
struct Rgba {
    r: u8,
    g: u8,
    b: u8,
    a: u8,
}

impl Rgba {
    fn from_f64(r: f64, g: f64, b: f64, a: f64) -> Self {
        Self {
            r: (r.clamp(0.0, 1.0) * 255.0).round() as u8,
            g: (g.clamp(0.0, 1.0) * 255.0).round() as u8,
            b: (b.clamp(0.0, 1.0) * 255.0).round() as u8,
            a: (a.clamp(0.0, 1.0) * 255.0).round() as u8,
        }
    }

    fn to_hex(self) -> String {
        if self.a == 255 {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            // ArkUI #AARRGGBB format
            format!("#{:02X}{:02X}{:02X}{:02X}", self.a, self.r, self.g, self.b)
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct AdaptiveColor {
    light: Rgba,
    dark: Rgba,
    is_system_default_bg: bool,
}

impl AdaptiveColor {
    fn system_background() -> Self {
        Self {
            light: Rgba { r: 255, g: 255, b: 255, a: 255 },
            dark: Rgba { r: 0, g: 0, b: 0, a: 255 },
            is_system_default_bg: true,
        }
    }

    fn from_system_name(name: &str) -> Option<Self> {
        match name {
            "systemBackgroundColor" | "tableBackgroundColor" => Some(Self::system_background()),
            "secondarySystemBackgroundColor" | "systemGroupedBackgroundColor" => Some(Self {
                light: Rgba { r: 242, g: 242, b: 247, a: 255 },
                dark: Rgba { r: 0, g: 0, b: 0, a: 255 },
                is_system_default_bg: true,
            }),
            "tertiarySystemBackgroundColor" | "secondarySystemGroupedBackgroundColor" => Some(Self {
                light: Rgba { r: 255, g: 255, b: 255, a: 255 },
                dark: Rgba { r: 28, g: 28, b: 30, a: 255 },
                is_system_default_bg: true,
            }),
            "labelColor" => Some(Self {
                light: Rgba { r: 0, g: 0, b: 0, a: 255 },
                dark: Rgba { r: 255, g: 255, b: 255, a: 255 },
                is_system_default_bg: false,
            }),
            "secondaryLabelColor" => Some(Self {
                light: Rgba { r: 60, g: 60, b: 67, a: 153 },
                dark: Rgba { r: 235, g: 235, b: 245, a: 153 },
                is_system_default_bg: false,
            }),
            _ => None,
        }
    }
}

/// Extract an iOS app's splash / launch screen from an unpacked `.app` directory.
/// Returns `None` if the app does not define a meaningful splash screen.
pub fn extract_splash_from_app_dir(app_dir: &Path) -> Option<ExtractedSplash> {
    let info_path = app_dir.join("Info.plist");
    let plist_val = plist::Value::from_file(&info_path).ok()?;
    let dict = plist_val.as_dictionary()?;

    let car = AssetsCar::open(&app_dir.join("Assets.car"));

    // 1. UILaunchStoryboardName (most common in UIKit, Flutter, Capacitor, etc.)
    if let Some(sb_name) = dict
        .get("UILaunchStoryboardName")
        .and_then(|v| v.as_string())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(extracted) = extract_from_storyboard(app_dir, sb_name, car.as_ref()) {
            return Some(extracted);
        }
    }

    // 2. UILaunchScreen dictionary (iOS 14+ SwiftUI)
    if let Some(ls_dict) = dict.get("UILaunchScreen").and_then(|v| v.as_dictionary()) {
        if let Some(extracted) = extract_from_launch_screen_dict(app_dir, ls_dict, car.as_ref()) {
            return Some(extracted);
        }
    }

    // 3. Legacy UILaunchImages / UILaunchImageFile
    if let Some(extracted) = extract_from_legacy_launch_images(app_dir, dict, car.as_ref()) {
        return Some(extracted);
    }

    None
}

/// Write `splash.json` and `splash_*.png` into `target_dir` (e.g. `.../rawfile/target`).
pub fn write_splash_to_target_dir(
    target_dir: &Path,
    splash: &ExtractedSplash,
) -> Result<(), String> {
    for (rel, bytes) in &splash.assets {
        let local_rel = rel.strip_prefix("target/").unwrap_or(rel);
        let out_path = target_dir.join(local_rel);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(&out_path, bytes).map_err(|e| e.to_string())?;
    }
    let json_bytes = serde_json::to_vec_pretty(&splash.spec).map_err(|e| e.to_string())?;
    fs::write(target_dir.join("splash.json"), json_bytes).map_err(|e| e.to_string())?;
    Ok(())
}

fn find_storyboardc_dir(app_dir: &Path, raw_name: &str) -> Option<PathBuf> {
    let base = raw_name
        .strip_suffix(".storyboardc")
        .or_else(|| raw_name.strip_suffix(".storyboard"))
        .unwrap_or(raw_name);
    let dir_name = format!("{base}.storyboardc");

    let direct = app_dir.join(&dir_name);
    if direct.is_dir() {
        return Some(direct);
    }
    for lproj in ["Base.lproj", "en.lproj", "zh-Hans.lproj", "zh_CN.lproj"] {
        let candidate = app_dir.join(lproj).join(&dir_name);
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    if let Ok(entries) = fs::read_dir(app_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() && p.extension().and_then(|s| s.to_str()) == Some("lproj") {
                let candidate = p.join(&dir_name);
                if candidate.is_dir() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn find_view_nib_in_storyboardc(sb_dir: &Path) -> Option<PathBuf> {
    // Prefer the designated entry point's `-view-` nib if referenced, else any `-view-*.nib`.
    let mut view_nibs: Vec<PathBuf> = fs::read_dir(sb_dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension().and_then(|s| s.to_str()) == Some("nib")
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|n| n.contains("-view-"))
        })
        .collect();
    view_nibs.sort();
    view_nibs.into_iter().next()
}

fn extract_from_storyboard(
    app_dir: &Path,
    sb_name: &str,
    car: Option<&AssetsCar>,
) -> Option<ExtractedSplash> {
    let sb_dir = find_storyboardc_dir(app_dir, sb_name)?;
    let nib_path = find_view_nib_in_storyboardc(&sb_dir)?;
    let nib_bytes = fs::read(&nib_path).ok()?;
    let nib = NibArchive::parse(&nib_bytes)?;

    // Find the root view: first UIView or UIImageView object that has UIBounds and is not a subview of another view.
    let mut subview_indices = std::collections::HashSet::new();
    for obj_idx in 0..nib.objects.len() {
        if let Some(subs_ref) = nib.get_ref(obj_idx, "UISubviews") {
            for child in nib.get_array_refs(subs_ref) {
                subview_indices.insert(child);
            }
        }
    }
    let root_idx = (0..nib.objects.len()).find(|&idx| {
        let cls = nib.class_name(idx);
        (cls == "UIView" || cls == "UIImageView")
            && !subview_indices.contains(&idx)
            && nib.get_rect(idx, "UIBounds").is_some()
    })?;

    let root_bounds = nib.get_rect(root_idx, "UIBounds")?;
    let root_w = root_bounds.2.max(1.0);
    let root_h = root_bounds.3.max(1.0);

    let bg = nib
        .get_ref(root_idx, "UIBackgroundColor")
        .and_then(|c| nib.resolve_color(c, car))
        .unwrap_or_else(AdaptiveColor::system_background);

    let mut elements = Vec::new();
    let mut assets: Vec<(String, Vec<u8>)> = Vec::new();

    // If root itself is a UIImageView (e.g. Pocket8), emit it as a full-screen image element!
    if nib.class_name(root_idx) == "UIImageView" {
        if let Some(el) = extract_image_view(
            &nib,
            root_idx,
            root_w,
            root_h,
            (0.0, 0.0, root_w, root_h),
            app_dir,
            car,
            &mut assets,
        ) {
            elements.push(el);
        }
    }

    // Traverse subviews recursively
    if let Some(subs_ref) = nib.get_ref(root_idx, "UISubviews") {
        collect_subviews(
            &nib,
            subs_ref,
            0.0,
            0.0,
            root_w,
            root_h,
            app_dir,
            car,
            &mut elements,
            &mut assets,
        );
    }

    // Decide whether this storyboard is a meaningful splash screen:
    // - Has at least one resolved element (image, colored rect, or label), OR
    // - Has a non-default custom background color (not plain systemBackgroundColor / white-on-light).
    let has_custom_bg = !bg.is_system_default_bg
        && !(bg.light.r >= 250
            && bg.light.g >= 250
            && bg.light.b >= 250
            && bg.dark.r >= 250
            && bg.dark.g >= 250
            && bg.dark.b >= 250);
    if elements.is_empty() && !has_custom_bg {
        return None;
    }

    Some(ExtractedSplash {
        spec: SplashSpec {
            background_color: bg.light.to_hex(),
            background_color_dark: bg.dark.to_hex(),
            elements,
        },
        assets,
    })
}

#[allow(clippy::too_many_arguments)]
fn collect_subviews(
    nib: &NibArchive,
    subs_array_idx: usize,
    origin_x: f64,
    origin_y: f64,
    root_w: f64,
    root_h: f64,
    app_dir: &Path,
    car: Option<&AssetsCar>,
    elements: &mut Vec<SplashElement>,
    assets: &mut Vec<(String, Vec<u8>)>,
) {
    for child_idx in nib.get_array_refs(subs_array_idx) {
        if nib.get_bool(child_idx, "UIHidden") == Some(true) {
            continue;
        }
        if let Some(alpha) = nib.get_f64(child_idx, "UIAlpha") {
            if alpha <= 0.01 {
                continue;
            }
        }

        let bounds = nib
            .get_rect(child_idx, "UIBounds")
            .unwrap_or((0.0, 0.0, root_w, root_h));
        let center = nib
            .get_point(child_idx, "UICenter")
            .unwrap_or((root_w / 2.0, root_h / 2.0));
        let frame_x = origin_x + center.0 - bounds.2 / 2.0;
        let frame_y = origin_y + center.1 - bounds.3 / 2.0;
        let frame = (frame_x, frame_y, bounds.2, bounds.3);

        let cls = nib.class_name(child_idx);
        match cls {
            "UIImageView" => {
                if let Some(el) = extract_image_view(
                    nib,
                    child_idx,
                    root_w,
                    root_h,
                    frame,
                    app_dir,
                    car,
                    assets,
                ) {
                    elements.push(el);
                }
            }
            "UILabel" => {
                if let Some(text) = nib
                    .get_string(child_idx, "UIText")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                {
                    let color = nib
                        .get_ref(child_idx, "UITextColor")
                        .and_then(|c| nib.resolve_color(c, car))
                        .unwrap_or(AdaptiveColor {
                            light: Rgba { r: 0, g: 0, b: 0, a: 255 },
                            dark: Rgba { r: 255, g: 255, b: 255, a: 255 },
                            is_system_default_bg: false,
                        });
                    let font_size = nib
                        .get_ref(child_idx, "UIFont")
                        .and_then(|f| nib.get_f64(f, "UIFontPointSize"))
                        .unwrap_or(20.0)
                        .clamp(10.0, 72.0);
                    elements.push(SplashElement::Label {
                        text,
                        color: color.light.to_hex(),
                        color_dark: color.dark.to_hex(),
                        font_size,
                        x: (frame.0 / root_w).clamp(0.0, 1.0),
                        y: (frame.1 / root_h).clamp(0.0, 1.0),
                        width: (frame.2 / root_w).clamp(0.05, 1.0),
                        height: (frame.3 / root_h).clamp(0.03, 1.0),
                    });
                }
            }
            "UIView" => {
                if let Some(color_ref) = nib.get_ref(child_idx, "UIBackgroundColor") {
                    if let Some(color) = nib.resolve_color(color_ref, car) {
                        if color.light.a > 0 || color.dark.a > 0 {
                            elements.push(SplashElement::Rect {
                                color: color.light.to_hex(),
                                color_dark: color.dark.to_hex(),
                                x: (frame.0 / root_w).clamp(0.0, 1.0),
                                y: (frame.1 / root_h).clamp(0.0, 1.0),
                                width: (frame.2 / root_w).clamp(0.0, 1.0),
                                height: (frame.3 / root_h).clamp(0.0, 1.0),
                            });
                        }
                    }
                }
            }
            _ => {}
        }

        if let Some(child_subs) = nib.get_ref(child_idx, "UISubviews") {
            collect_subviews(
                nib, child_subs, frame_x, frame_y, root_w, root_h, app_dir, car, elements, assets,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn extract_image_view(
    nib: &NibArchive,
    view_idx: usize,
    root_w: f64,
    root_h: f64,
    frame: (f64, f64, f64, f64),
    app_dir: &Path,
    car: Option<&AssetsCar>,
    assets: &mut Vec<(String, Vec<u8>)>,
) -> Option<SplashElement> {
    let img_ref = nib.get_ref(view_idx, "UIImage")?;
    let res_name = nib.get_string(img_ref, "UIResourceName")?;
    if res_name.trim().is_empty() {
        return None;
    }

    let tint = nib
        .get_ref(view_idx, "UITintColor")
        .and_then(|c| nib.resolve_color(c, car));

    let resolved = resolve_image_asset(app_dir, car, &res_name, tint)?;

    // Ignore 1x1 or tiny placeholder images (e.g. Flutter's default 1x1 transparent LaunchImage)
    if resolved.width <= 4 || resolved.height <= 4 {
        return None;
    }

    let asset_idx = assets.len();
    let light_file = format!("target/splash_{asset_idx}.png");
    assets.push((light_file.clone(), resolved.light_png));
    let dark_file = if let Some(dark_png) = resolved.dark_png {
        let df = format!("target/splash_{asset_idx}_dark.png");
        assets.push((df.clone(), dark_png));
        Some(df)
    } else {
        None
    };

    let raw_mode = nib.get_i64(view_idx, "UIContentMode").unwrap_or(0);
    let is_oversized_placeholder = frame.2 >= root_w * 0.95 && frame.3 >= root_h * 0.95;
    let content_mode = match raw_mode {
        0 => {
            if is_oversized_placeholder {
                "fill"
            } else {
                "contain"
            }
        }
        1 => "contain",
        2 => "cover",
        4 => "center",
        _ => "contain",
    }
    .to_string();

    let full_screen = is_oversized_placeholder && content_mode != "center";

    let scale = resolved.scale.max(1) as f64;
    let pt_w = (resolved.width as f64) / scale;
    let pt_h = (resolved.height as f64) / scale;

    let (x, y, width, height) = if full_screen {
        (0.0, 0.0, 1.0, 1.0)
    } else if content_mode == "center" && is_oversized_placeholder {
        // Centered natural-size image (e.g. Flutter LaunchImage with mode=4 and 1000x1000 placeholder frame)
        let nw = (pt_w / root_w).clamp(0.05, 1.0);
        let nh = (pt_h / root_h).clamp(0.05, 1.0);
        ((1.0 - nw) / 2.0, (1.0 - nh) / 2.0, nw, nh)
    } else {
        (
            (frame.0 / root_w).clamp(0.0, 1.0),
            (frame.1 / root_h).clamp(0.0, 1.0),
            (frame.2 / root_w).clamp(0.02, 1.0),
            (frame.3 / root_h).clamp(0.02, 1.0),
        )
    };

    Some(SplashElement::Image {
        file: light_file,
        file_dark: dark_file,
        content_mode,
        x,
        y,
        width,
        height,
        point_width: Some(pt_w),
        point_height: Some(pt_h),
        full_screen,
    })
}

fn extract_from_launch_screen_dict(
    app_dir: &Path,
    ls_dict: &plist::Dictionary,
    car: Option<&AssetsCar>,
) -> Option<ExtractedSplash> {
    let color_name = ls_dict
        .get("UIColorName")
        .and_then(|v| v.as_string())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let image_name = ls_dict
        .get("UIImageName")
        .and_then(|v| v.as_string())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if color_name.is_none() && image_name.is_none() {
        return None;
    }

    let bg = color_name
        .and_then(|name| car.and_then(|c| c.resolve_color(name)))
        .unwrap_or_else(AdaptiveColor::system_background);

    let mut elements = Vec::new();
    let mut assets = Vec::new();
    if let Some(img_name) = image_name {
        if let Some(resolved) = resolve_image_asset(app_dir, car, img_name, None) {
            if resolved.width > 4 && resolved.height > 4 {
                let light_file = "target/splash_0.png".to_string();
                assets.push((light_file.clone(), resolved.light_png));
                let dark_file = resolved.dark_png.map(|dp| {
                    let df = "target/splash_0_dark.png".to_string();
                    assets.push((df.clone(), dp));
                    df
                });
                let scale = resolved.scale.max(1) as f64;
                elements.push(SplashElement::Image {
                    file: light_file,
                    file_dark: dark_file,
                    content_mode: "center".to_string(),
                    x: 0.2,
                    y: 0.2,
                    width: 0.6,
                    height: 0.6,
                    point_width: Some(resolved.width as f64 / scale),
                    point_height: Some(resolved.height as f64 / scale),
                    full_screen: false,
                });
            }
        }
    }

    if elements.is_empty() && bg.is_system_default_bg {
        return None;
    }

    Some(ExtractedSplash {
        spec: SplashSpec {
            background_color: bg.light.to_hex(),
            background_color_dark: bg.dark.to_hex(),
            elements,
        },
        assets,
    })
}

fn extract_from_legacy_launch_images(
    app_dir: &Path,
    dict: &plist::Dictionary,
    car: Option<&AssetsCar>,
) -> Option<ExtractedSplash> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(arr) = dict.get("UILaunchImages").and_then(|v| v.as_array()) {
        // Prefer portrait, reverse order (usually higher resolution entries are later)
        for item in arr.iter().rev() {
            if let Some(d) = item.as_dictionary() {
                let orient = d
                    .get("UILaunchImageOrientation")
                    .and_then(|v| v.as_string())
                    .unwrap_or("Portrait");
                if orient.eq_ignore_ascii_case("Portrait") {
                    if let Some(name) = d.get("UILaunchImageName").and_then(|v| v.as_string()) {
                        candidates.push(name.to_string());
                    }
                }
            }
        }
    }
    if let Some(name) = dict
        .get("UILaunchImageFile")
        .and_then(|v| v.as_string())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        candidates.push(name.to_string());
    }

    for name in candidates {
        if let Some(resolved) = resolve_image_asset(app_dir, car, &name, None) {
            if resolved.width > 4 && resolved.height > 4 {
                let mut assets = vec![("target/splash_0.png".to_string(), resolved.light_png)];
                let file_dark = resolved.dark_png.map(|dp| {
                    let df = "target/splash_0_dark.png".to_string();
                    assets.push((df.clone(), dp));
                    df
                });
                return Some(ExtractedSplash {
                    spec: SplashSpec {
                        background_color: "#000000".to_string(),
                        background_color_dark: "#000000".to_string(),
                        elements: vec![SplashElement::Image {
                            file: "target/splash_0.png".to_string(),
                            file_dark,
                            content_mode: "cover".to_string(),
                            x: 0.0,
                            y: 0.0,
                            width: 1.0,
                            height: 1.0,
                            point_width: None,
                            point_height: None,
                            full_screen: true,
                        }],
                    },
                    assets,
                });
            }
        }
    }
    None
}

struct ResolvedImage {
    width: u32,
    height: u32,
    scale: u32,
    light_png: Vec<u8>,
    dark_png: Option<Vec<u8>>,
}

fn resolve_image_asset(
    app_dir: &Path,
    car: Option<&AssetsCar>,
    name: &str,
    tint: Option<AdaptiveColor>,
) -> Option<ResolvedImage> {
    // 1. Try loose files in app bundle first
    let stem = name
        .strip_suffix(".png")
        .or_else(|| name.strip_suffix(".PNG"))
        .unwrap_or(name);
    for (suffix, scale) in [
        ("@3x.png", 3),
        ("@2x.png", 2),
        (".png", 1),
        ("@3x.jpg", 3),
        ("@2x.jpg", 2),
        (".jpg", 1),
    ] {
        let candidate = app_dir.join(format!("{stem}{suffix}"));
        if candidate.is_file() {
            if let Ok(raw) = fs::read(&candidate) {
                if candidate.extension().and_then(|s| s.to_str()) == Some("png") {
                    let normalized =
                        crate::unpacker::normalize_png_bytes_if_cgbi(&raw).unwrap_or(raw);
                    if let Some((w, h)) = png_dimensions(&normalized) {
                        return Some(ResolvedImage {
                            width: w,
                            height: h,
                            scale,
                            light_png: normalized,
                            dark_png: None,
                        });
                    }
                } else if raw.len() > 16 {
                    return Some(ResolvedImage {
                        width: 512,
                        height: 512,
                        scale,
                        light_png: raw,
                        dark_png: None,
                    });
                }
            }
        }
    }

    // 2. Look up in Assets.car
    car?.resolve_image(name, tint)
}

fn png_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 24 || &data[0..8] != b"\x89PNG\r\n\x1a\n" || &data[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(data[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(data[20..24].try_into().ok()?);
    Some((w, h))
}

// ============================================================================
// Pure Rust NIBArchive Parser
// ============================================================================

#[derive(Debug, Clone)]
enum NibVal {
    Int(i64),
    Bool(bool),
    Float(f64),
    Bytes(Vec<u8>),
    Null,
    Ref(usize),
}

struct NibArchive {
    classes: Vec<String>,
    objects: Vec<(usize, usize, usize)>, // (class_idx, val_start, val_count)
    values: Vec<(String, NibVal)>,
}

impl NibArchive {
    fn parse(data: &[u8]) -> Option<Self> {
        if data.len() < 50 || &data[0..10] != b"NIBArchive" {
            return None;
        }
        let u32_at = |off: usize| -> u32 {
            u32::from_le_bytes(data[off..off + 4].try_into().unwrap())
        };
        let obj_count = u32_at(18) as usize;
        let obj_off = u32_at(22) as usize;
        let key_count = u32_at(26) as usize;
        let key_off = u32_at(30) as usize;
        let val_count = u32_at(34) as usize;
        let val_off = u32_at(38) as usize;
        let cls_count = u32_at(42) as usize;
        let cls_off = u32_at(46) as usize;

        let mut classes = Vec::with_capacity(cls_count);
        let mut pos = cls_off;
        for _ in 0..cls_count {
            let name_len = read_nib_varint(data, &mut pos)?;
            let extra_count = read_nib_varint(data, &mut pos)?;
            pos = pos.checked_add(extra_count * 4)?;
            let end = pos.checked_add(name_len)?;
            if end > data.len() {
                return None;
            }
            let raw = &data[pos..end];
            let trimmed = raw.strip_suffix(b"\0").unwrap_or(raw);
            classes.push(String::from_utf8_lossy(trimmed).into_owned());
            pos = end;
        }

        let mut keys = Vec::with_capacity(key_count);
        pos = key_off;
        for _ in 0..key_count {
            let klen = read_nib_varint(data, &mut pos)?;
            let end = pos.checked_add(klen)?;
            if end > data.len() {
                return None;
            }
            keys.push(String::from_utf8_lossy(&data[pos..end]).into_owned());
            pos = end;
        }

        let mut objects = Vec::with_capacity(obj_count);
        pos = obj_off;
        for _ in 0..obj_count {
            let ci = read_nib_varint(data, &mut pos)?;
            let vi = read_nib_varint(data, &mut pos)?;
            let vc = read_nib_varint(data, &mut pos)?;
            objects.push((ci, vi, vc));
        }

        let mut values = Vec::with_capacity(val_count);
        pos = val_off;
        for _ in 0..val_count {
            let ki = read_nib_varint(data, &mut pos)?;
            if pos >= data.len() {
                return None;
            }
            let vtype = data[pos];
            pos += 1;
            let key = keys.get(ki).cloned().unwrap_or_default();
            let val = match vtype {
                0 => {
                    let v = *data.get(pos)? as i8 as i64;
                    pos += 1;
                    NibVal::Int(v)
                }
                1 => {
                    let v = i16::from_le_bytes(data.get(pos..pos + 2)?.try_into().ok()?) as i64;
                    pos += 2;
                    NibVal::Int(v)
                }
                2 => {
                    let v = i32::from_le_bytes(data.get(pos..pos + 4)?.try_into().ok()?) as i64;
                    pos += 4;
                    NibVal::Int(v)
                }
                3 => {
                    let v = i64::from_le_bytes(data.get(pos..pos + 8)?.try_into().ok()?);
                    pos += 8;
                    NibVal::Int(v)
                }
                4 => NibVal::Bool(true),
                5 => NibVal::Bool(false),
                6 => {
                    let v = f32::from_le_bytes(data.get(pos..pos + 4)?.try_into().ok()?) as f64;
                    pos += 4;
                    NibVal::Float(v)
                }
                7 => {
                    let v = f64::from_le_bytes(data.get(pos..pos + 8)?.try_into().ok()?);
                    pos += 8;
                    NibVal::Float(v)
                }
                8 => {
                    let blen = read_nib_varint(data, &mut pos)?;
                    let end = pos.checked_add(blen)?;
                    let b = data.get(pos..end)?.to_vec();
                    pos = end;
                    NibVal::Bytes(b)
                }
                9 => NibVal::Null,
                10 => {
                    let r = u32::from_le_bytes(data.get(pos..pos + 4)?.try_into().ok()?) as usize;
                    pos += 4;
                    NibVal::Ref(r)
                }
                _ => return None,
            };
            values.push((key, val));
        }

        Some(Self {
            classes,
            objects,
            values,
        })
    }

    fn class_name(&self, obj_idx: usize) -> &str {
        self.objects
            .get(obj_idx)
            .and_then(|(ci, _, _)| self.classes.get(*ci))
            .map(String::as_str)
            .unwrap_or("")
    }

    fn props(&self, obj_idx: usize) -> &[(String, NibVal)] {
        if let Some(&(_, vi, vc)) = self.objects.get(obj_idx) {
            if vi + vc <= self.values.len() {
                return &self.values[vi..vi + vc];
            }
        }
        &[]
    }

    fn get_val(&self, obj_idx: usize, key: &str) -> Option<&NibVal> {
        self.props(obj_idx)
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }

    fn get_ref(&self, obj_idx: usize, key: &str) -> Option<usize> {
        match self.get_val(obj_idx, key)? {
            NibVal::Ref(r) => Some(*r),
            _ => None,
        }
    }

    fn get_bool(&self, obj_idx: usize, key: &str) -> Option<bool> {
        match self.get_val(obj_idx, key)? {
            NibVal::Bool(b) => Some(*b),
            _ => None,
        }
    }

    fn get_i64(&self, obj_idx: usize, key: &str) -> Option<i64> {
        match self.get_val(obj_idx, key)? {
            NibVal::Int(i) => Some(*i),
            _ => None,
        }
    }

    fn get_f64(&self, obj_idx: usize, key: &str) -> Option<f64> {
        match self.get_val(obj_idx, key)? {
            NibVal::Float(f) => Some(*f),
            NibVal::Int(i) => Some(*i as f64),
            _ => None,
        }
    }

    fn get_string(&self, obj_idx: usize, key: &str) -> Option<String> {
        let r = self.get_ref(obj_idx, key)?;
        self.read_nsstring(r)
    }

    fn read_nsstring(&self, obj_idx: usize) -> Option<String> {
        match self.get_val(obj_idx, "NS.bytes")? {
            NibVal::Bytes(b) => Some(String::from_utf8_lossy(b).into_owned()),
            _ => None,
        }
    }

    fn get_array_refs(&self, array_obj_idx: usize) -> Vec<usize> {
        self.props(array_obj_idx)
            .iter()
            .filter_map(|(k, v)| {
                if k == "UINibEncoderEmptyKey" {
                    if let NibVal::Ref(r) = v {
                        return Some(*r);
                    }
                }
                None
            })
            .collect()
    }

    fn get_rect(&self, obj_idx: usize, key: &str) -> Option<(f64, f64, f64, f64)> {
        let b = match self.get_val(obj_idx, key)? {
            NibVal::Bytes(b) => b,
            _ => return None,
        };
        if b.len() == 33 && b[0] == 7 {
            Some((
                f64::from_le_bytes(b[1..9].try_into().ok()?),
                f64::from_le_bytes(b[9..17].try_into().ok()?),
                f64::from_le_bytes(b[17..25].try_into().ok()?),
                f64::from_le_bytes(b[25..33].try_into().ok()?),
            ))
        } else if b.len() == 17 && b[0] == 6 {
            Some((
                f32::from_le_bytes(b[1..5].try_into().ok()?) as f64,
                f32::from_le_bytes(b[5..9].try_into().ok()?) as f64,
                f32::from_le_bytes(b[9..13].try_into().ok()?) as f64,
                f32::from_le_bytes(b[13..17].try_into().ok()?) as f64,
            ))
        } else {
            None
        }
    }

    fn get_point(&self, obj_idx: usize, key: &str) -> Option<(f64, f64)> {
        let b = match self.get_val(obj_idx, key)? {
            NibVal::Bytes(b) => b,
            _ => return None,
        };
        if b.len() == 17 && b[0] == 7 {
            Some((
                f64::from_le_bytes(b[1..9].try_into().ok()?),
                f64::from_le_bytes(b[9..17].try_into().ok()?),
            ))
        } else if b.len() == 9 && b[0] == 6 {
            Some((
                f32::from_le_bytes(b[1..5].try_into().ok()?) as f64,
                f32::from_le_bytes(b[5..9].try_into().ok()?) as f64,
            ))
        } else {
            None
        }
    }

    fn resolve_color(&self, obj_idx: usize, car: Option<&AssetsCar>) -> Option<AdaptiveColor> {
        if let Some(sys_name) = self.get_string(obj_idx, "UISystemColorName") {
            if let Some(c) = AdaptiveColor::from_system_name(&sys_name) {
                return Some(c);
            }
        }
        if let Some(cat_name) = self.get_string(obj_idx, "UIDynamicCatalogName") {
            if let Some(c) = car.and_then(|c| c.resolve_color(&cat_name)) {
                return Some(c);
            }
        }
        let alpha = self.get_f64(obj_idx, "UIAlpha").unwrap_or(1.0);
        if let (Some(r), Some(g), Some(b)) = (
            self.get_f64(obj_idx, "UIRed"),
            self.get_f64(obj_idx, "UIGreen"),
            self.get_f64(obj_idx, "UIBlue"),
        ) {
            let c = Rgba::from_f64(r, g, b, alpha);
            return Some(AdaptiveColor {
                light: c,
                dark: c,
                is_system_default_bg: false,
            });
        }
        if let Some(w) = self.get_f64(obj_idx, "UIWhite") {
            let c = Rgba::from_f64(w, w, w, alpha);
            return Some(AdaptiveColor {
                light: c,
                dark: c,
                is_system_default_bg: false,
            });
        }
        None
    }
}

fn read_nib_varint(data: &[u8], pos: &mut usize) -> Option<usize> {
    let mut val: usize = 0;
    let mut shift: u32 = 0;
    loop {
        let b = *data.get(*pos)?;
        *pos += 1;
        val |= ((b & 0x7f) as usize) << shift;
        if b & 0x80 != 0 {
            return Some(val);
        }
        shift += 7;
        if shift > 63 {
            return None;
        }
    }
}

// ============================================================================
// Pure Rust Assets.car (BOM + CoreUI CSI + Deepmap2 / LZFSE / RLOC) Parser
// ============================================================================

struct AssetsCar {
    data: Vec<u8>,
    blocks: Vec<(usize, usize)>,
    facet_ids: HashMap<String, u16>,
    keyformat: Vec<u32>,
    dark_appearance_ids: Vec<u16>,
    renditions_tree: (usize, usize),
}

impl AssetsCar {
    fn open(path: &Path) -> Option<Self> {
        let data = fs::read(path).ok()?;
        Self::parse(data)
    }

    fn parse(data: Vec<u8>) -> Option<Self> {
        if data.len() < 32 || &data[0..8] != b"BOMStore" {
            return None;
        }
        let be_u32 = |off: usize| -> Option<u32> {
            Some(u32::from_be_bytes(data.get(off..off + 4)?.try_into().ok()?))
        };
        let index_off = be_u32(16)? as usize;
        let vars_off = be_u32(24)? as usize;

        let block_count = be_u32(index_off)? as usize;
        let mut blocks = Vec::with_capacity(block_count);
        let mut pos = index_off + 4;
        for _ in 0..block_count {
            let addr = be_u32(pos)? as usize;
            let len = be_u32(pos + 4)? as usize;
            blocks.push((addr, len));
            pos += 8;
        }

        let var_count = be_u32(vars_off)? as usize;
        pos = vars_off + 4;
        let mut vars: HashMap<String, (usize, usize)> = HashMap::new();
        for _ in 0..var_count {
            let blk_idx = be_u32(pos)? as usize;
            let nlen = *data.get(pos + 4)? as usize;
            let name = String::from_utf8_lossy(data.get(pos + 5..pos + 5 + nlen)?).into_owned();
            pos += 5 + nlen;
            if let Some(&blk) = blocks.get(blk_idx) {
                vars.insert(name, blk);
            }
        }

        // KEYFORMAT
        let &(kf_addr, kf_len) = vars.get("KEYFORMAT")?;
        let kf = data.get(kf_addr..kf_addr + kf_len)?;
        if kf.len() < 12 {
            return None;
        }
        let kf_cnt = u32::from_le_bytes(kf[8..12].try_into().ok()?) as usize;
        let mut keyformat = Vec::with_capacity(kf_cnt);
        for i in 0..kf_cnt {
            let off = 12 + i * 4;
            keyformat.push(u32::from_le_bytes(kf.get(off..off + 4)?.try_into().ok()?));
        }

        // APPEARANCEKEYS (optional)
        let mut dark_appearance_ids = vec![1u16];
        if let Some(&app_tree) = vars.get("APPEARANCEKEYS") {
            let mut found_dark = Vec::new();
            for (k, v) in read_bom_btree(&data, &blocks, app_tree) {
                if v.len() >= 2 {
                    let id = u16::from_le_bytes([v[0], v[1]]);
                    let name = String::from_utf8_lossy(k);
                    if name.contains("Dark") {
                        found_dark.push(id);
                    }
                }
            }
            if !found_dark.is_empty() {
                dark_appearance_ids = found_dark;
            }
        }

        // FACETKEYS -> name -> identifier (attr 17)
        let &facet_tree = vars.get("FACETKEYS")?;
        let mut facet_ids = HashMap::new();
        for (k, v) in read_bom_btree(&data, &blocks, facet_tree) {
            if v.len() < 6 {
                continue;
            }
            let nattrs = u16::from_le_bytes([v[4], v[5]]) as usize;
            for i in 0..nattrs {
                let off = 6 + i * 4;
                if off + 4 > v.len() {
                    break;
                }
                let attr_id = u16::from_le_bytes([v[off], v[off + 1]]);
                let attr_val = u16::from_le_bytes([v[off + 2], v[off + 3]]);
                if attr_id == 17 {
                    let name = String::from_utf8_lossy(k).into_owned();
                    facet_ids.insert(name, attr_val);
                    break;
                }
            }
        }

        let &renditions_tree = vars.get("RENDITIONS")?;

        Some(Self {
            data,
            blocks,
            facet_ids,
            keyformat,
            dark_appearance_ids,
            renditions_tree,
        })
    }

    fn key_attr(&self, rk: &[u8], attr_id: u32) -> Option<u16> {
        let idx = self.keyformat.iter().position(|&id| id == attr_id)?;
        let off = idx * 2;
        Some(u16::from_le_bytes([*rk.get(off)?, *rk.get(off + 1)?]))
    }

    fn resolve_color(&self, name: &str) -> Option<AdaptiveColor> {
        let fid = *self.facet_ids.get(name)?;
        let mut light: Option<Rgba> = None;
        let mut dark: Option<Rgba> = None;

        for (rk, rv) in read_bom_btree(&self.data, &self.blocks, self.renditions_tree) {
            if self.key_attr(rk, 17) != Some(fid) || rv.len() < 180 || &rv[0..4] != b"ISTC" {
                continue;
            }
            if let Some(rgba) = parse_rloc_color(rv) {
                let app = self.key_attr(rk, 7).unwrap_or(0);
                if self.dark_appearance_ids.contains(&app) {
                    dark = Some(rgba);
                } else if light.is_none() {
                    light = Some(rgba);
                }
            }
        }

        let l = light.or(dark)?;
        let d = dark.unwrap_or(l);
        Some(AdaptiveColor {
            light: l,
            dark: d,
            is_system_default_bg: false,
        })
    }

    fn resolve_image(&self, name: &str, tint: Option<AdaptiveColor>) -> Option<ResolvedImage> {
        let fid = *self.facet_ids.get(name)?;

        struct Candidate<'a> {
            w: u32,
            h: u32,
            scale: u32,
            pixfmt: [u8; 4],
            is_dark: bool,
            rv: &'a [u8],
        }

        let mut light_candidates: Vec<Candidate> = Vec::new();
        let mut dark_candidates: Vec<Candidate> = Vec::new();

        for (rk, rv) in read_bom_btree(&self.data, &self.blocks, self.renditions_tree) {
            if self.key_attr(rk, 17) != Some(fid) || rv.len() < 180 || &rv[0..4] != b"ISTC" {
                continue;
            }
            let w = u32::from_le_bytes(rv[12..16].try_into().ok()?);
            let h = u32::from_le_bytes(rv[16..20].try_into().ok()?);
            let scale_factor = u32::from_le_bytes(rv[20..24].try_into().ok()?);
            let scale = (scale_factor / 100).max(1);
            let pixfmt: [u8; 4] = [rv[27], rv[26], rv[25], rv[24]];
            if w == 0 || h == 0 || (&pixfmt != b"ARGB" && &pixfmt != b"GA8 ") {
                continue;
            }
            let app = self.key_attr(rk, 7).unwrap_or(0);
            let is_dark = self.dark_appearance_ids.contains(&app);
            let cand = Candidate {
                w,
                h,
                scale,
                pixfmt,
                is_dark,
                rv,
            };
            if is_dark {
                dark_candidates.push(cand);
            } else {
                light_candidates.push(cand);
            }
        }

        // Prefer a crisp but reasonably sized rendition (<= 1600px preferred, highest scale within that).
        let pick_best = |cands: &[Candidate]| -> Option<usize> {
            if cands.is_empty() {
                return None;
            }
            cands
                .iter()
                .enumerate()
                .max_by_key(|(_, c)| {
                    let max_dim = c.w.max(c.h);
                    let in_budget = if max_dim <= 1600 { 1u32 } else { 0u32 };
                    let size_score = if max_dim <= 1600 {
                        max_dim
                    } else {
                        u32::MAX - max_dim
                    };
                    (in_budget, c.scale.min(3), size_score)
                })
                .map(|(i, _)| i)
        };

        let light_cand = pick_best(&light_candidates)
            .map(|i| &light_candidates[i])
            .or_else(|| pick_best(&dark_candidates).map(|i| &dark_candidates[i]))?;

        let (lw, lh, l_rgba) = decode_csi_bitmap(light_cand.rv, light_cand.w, light_cand.h, &light_cand.pixfmt)?;
        let (lw, lh, l_rgba) = maybe_downsample_rgba(lw, lh, l_rgba, 1536);

        let is_monochrome = &light_cand.pixfmt == b"GA8 ";

        let (light_png, dark_png) = if let Some(t) = tint.filter(|_| is_monochrome) {
            let lp = encode_rgba_png(lw, lh, &apply_tint(&l_rgba, t.light))?;
            let dp = if (t.light.r, t.light.g, t.light.b, t.light.a)
                != (t.dark.r, t.dark.g, t.dark.b, t.dark.a)
            {
                encode_rgba_png(lw, lh, &apply_tint(&l_rgba, t.dark))
            } else {
                None
            };
            (lp, dp)
        } else {
            let lp = encode_rgba_png(lw, lh, &l_rgba)?;
            let dp = if let Some(di) = pick_best(&dark_candidates) {
                let dc = &dark_candidates[di];
                if !light_cand.is_dark {
                    decode_csi_bitmap(dc.rv, dc.w, dc.h, &dc.pixfmt).and_then(|(dw, dh, d_rgba)| {
                        let (dw, dh, d_rgba) = maybe_downsample_rgba(dw, dh, d_rgba, 1536);
                        let png = encode_rgba_png(dw, dh, &d_rgba)?;
                        if png != lp {
                            Some(png)
                        } else {
                            None
                        }
                    })
                } else {
                    None
                }
            } else {
                None
            };
            (lp, dp)
        };

        Some(ResolvedImage {
            width: light_cand.w,
            height: light_cand.h,
            scale: light_cand.scale,
            light_png,
            dark_png,
        })
    }
}

fn read_bom_btree<'a>(
    data: &'a [u8],
    blocks: &[(usize, usize)],
    tree_blk: (usize, usize),
) -> Vec<(&'a [u8], &'a [u8])> {
    let mut out = Vec::new();
    let Some(tree) = data.get(tree_blk.0..tree_blk.0 + tree_blk.1) else {
        return out;
    };
    if tree.len() < 20 || &tree[0..4] != b"tree" {
        return out;
    }
    let mut cur = u32::from_be_bytes(tree[8..12].try_into().unwrap()) as usize;
    let mut guard = 0;
    loop {
        if cur == 0 || cur >= blocks.len() || guard > 64 {
            return out;
        }
        guard += 1;
        let (addr, len) = blocks[cur];
        let Some(node) = data.get(addr..addr + len) else {
            return out;
        };
        if node.len() < 12 {
            return out;
        }
        let is_leaf = u16::from_be_bytes([node[0], node[1]]);
        if is_leaf != 0 {
            break;
        }
        if node.len() < 16 {
            return out;
        }
        cur = u32::from_be_bytes(node[12..16].try_into().unwrap()) as usize;
    }

    let mut leaf_guard = 0;
    while cur != 0 && cur < blocks.len() && leaf_guard < 4096 {
        leaf_guard += 1;
        let (addr, len) = blocks[cur];
        let Some(node) = data.get(addr..addr + len) else {
            break;
        };
        if node.len() < 12 {
            break;
        }
        let count = u16::from_be_bytes([node[2], node[3]]) as usize;
        let fwd = u32::from_be_bytes(node[4..8].try_into().unwrap()) as usize;
        let mut pos = 12;
        for _ in 0..count {
            if pos + 8 > node.len() {
                break;
            }
            let val_idx = u32::from_be_bytes(node[pos..pos + 4].try_into().unwrap()) as usize;
            let key_idx = u32::from_be_bytes(node[pos + 4..pos + 8].try_into().unwrap()) as usize;
            pos += 8;
            if let (Some(&(ka, kl)), Some(&(va, vl))) = (blocks.get(key_idx), blocks.get(val_idx)) {
                if let (Some(k), Some(v)) = (data.get(ka..ka + kl), data.get(va..va + vl)) {
                    out.push((k, v));
                }
            }
        }
        cur = fwd;
    }
    out
}

fn parse_rloc_color(rv: &[u8]) -> Option<Rgba> {
    let idx = rv
        .windows(4)
        .enumerate()
        .skip(160)
        .find(|(_, w)| *w == b"RLOC")?
        .0;
    if idx + 16 > rv.len() {
        return None;
    }
    let ncomp = u32::from_le_bytes(rv[idx + 12..idx + 16].try_into().ok()?) as usize;
    if ncomp == 0 || idx + 16 + ncomp * 8 > rv.len() {
        return None;
    }
    let mut comps = Vec::with_capacity(ncomp);
    for i in 0..ncomp {
        let off = idx + 16 + i * 8;
        comps.push(f64::from_le_bytes(rv[off..off + 8].try_into().ok()?));
    }
    match comps.as_slice() {
        [r, g, b, a, ..] => Some(Rgba::from_f64(*r, *g, *b, *a)),
        [w, a] => Some(Rgba::from_f64(*w, *w, *w, *a)),
        [w] => Some(Rgba::from_f64(*w, *w, *w, 1.0)),
        _ => None,
    }
}

fn decode_csi_bitmap(rv: &[u8], w: u32, h: u32, pixfmt: &[u8; 4]) -> Option<(u32, u32, Vec<u8>)> {
    let mlec_off = rv
        .windows(4)
        .enumerate()
        .skip(160)
        .find(|(_, w)| *w == b"MLEC")?
        .0;
    if mlec_off + 16 > rv.len() {
        return None;
    }
    let flags = u32::from_le_bytes(rv[mlec_off + 8..mlec_off + 12].try_into().ok()?);
    let data_len = u32::from_le_bytes(rv[mlec_off + 12..mlec_off + 16].try_into().ok()?) as usize;
    let payload = &rv[mlec_off + 16..];
    let enc = flags & 0x0f;

    let bpp: usize = if pixfmt == b"GA8 " { 2 } else { 4 };
    let expected_raw = (w as usize).checked_mul(h as usize)?.checked_mul(bpp)?;

    let raw_pixels = match enc {
        // 0: uncompressed
        0 => payload.get(..expected_raw)?.to_vec(),
        // 3: zlib
        3 => {
            let slice = payload.get(..data_len.min(payload.len()))?;
            let mut dec = ZlibDecoder::new(slice);
            let mut out = Vec::with_capacity(expected_raw);
            dec.read_to_end(&mut out).ok()?;
            out
        }
        // 5: raw LZFSE
        5 => {
            let slice = payload.get(..data_len.min(payload.len()))?;
            decode_lzfse_stream(slice)?
        }
        // 11: Deepmap2 (dmp2) — single block or KCBC chunked
        11 => decode_deepmap2_mlec(payload, data_len, w, h, bpp)?,
        _ => return None,
    };

    if raw_pixels.len() < expected_raw {
        return None;
    }

    let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
    if pixfmt == b"GA8 " {
        for i in 0..(w as usize * h as usize) {
            let g_pm = raw_pixels[i * 2];
            let a = raw_pixels[i * 2 + 1];
            let g = unpremultiply(g_pm, a);
            rgba[i * 4] = g;
            rgba[i * 4 + 1] = g;
            rgba[i * 4 + 2] = g;
            rgba[i * 4 + 3] = a;
        }
    } else {
        // CoreUI ARGB in little-endian memory is premultiplied BGRA
        for i in 0..(w as usize * h as usize) {
            let b_pm = raw_pixels[i * 4];
            let g_pm = raw_pixels[i * 4 + 1];
            let r_pm = raw_pixels[i * 4 + 2];
            let a = raw_pixels[i * 4 + 3];
            rgba[i * 4] = unpremultiply(r_pm, a);
            rgba[i * 4 + 1] = unpremultiply(g_pm, a);
            rgba[i * 4 + 2] = unpremultiply(b_pm, a);
            rgba[i * 4 + 3] = a;
        }
    }

    Some((w, h, rgba))
}

fn decode_deepmap2_mlec(
    payload: &[u8],
    data_len: usize,
    w: u32,
    h: u32,
    bpp: usize,
) -> Option<Vec<u8>> {
    if payload.starts_with(b"KCBC") {
        let mut out = vec![0u8; (w as usize) * (h as usize) * bpp];
        let mut pos = 0usize;
        let mut cur_row = 0usize;
        let chunk_count = data_len;
        for _ in 0..chunk_count {
            if pos + 20 > payload.len() || &payload[pos..pos + 4] != b"KCBC" {
                break;
            }
            let row_count = u32::from_le_bytes(payload[pos + 12..pos + 16].try_into().ok()?) as usize;
            let chunk_size = u32::from_le_bytes(payload[pos + 16..pos + 20].try_into().ok()?) as usize;
            pos += 20;
            let chunk = payload.get(pos..pos + chunk_size)?;
            pos += chunk_size;
            let decoded = decode_dmp2_block(chunk, w as usize, row_count, bpp)?;
            let dst_off = cur_row * (w as usize) * bpp;
            let copy_len = decoded.len().min(out.len().saturating_sub(dst_off));
            out[dst_off..dst_off + copy_len].copy_from_slice(&decoded[..copy_len]);
            cur_row += row_count;
        }
        return Some(out);
    }

    decode_dmp2_block(payload, w as usize, h as usize, bpp)
}

fn decode_dmp2_block(block: &[u8], w: usize, h: usize, bpp: usize) -> Option<Vec<u8>> {
    // 16-byte wrapper (version=1, channels, block_len, reserved=0) followed by "dmp2"
    let dmp_off = if block.len() >= 32 && &block[16..20] == b"dmp2" {
        16
    } else if block.len() >= 16 && &block[0..4] == b"dmp2" {
        0
    } else {
        return None;
    };
    let dmp = &block[dmp_off..];
    if dmp.len() < 16 {
        return None;
    }
    let encoding = dmp[4];
    let comp = dmp[6]; // 0x0a = LZFSE, 0x00 = raw
    let dmp_bpp = dmp[7] as usize;
    let dmp_w = u16::from_le_bytes([dmp[8], dmp[9]]) as usize;
    let dmp_h = u16::from_le_bytes([dmp[10], dmp[11]]) as usize;
    let eff_w = if dmp_w > 0 { dmp_w } else { w };
    let eff_h = if h > 0 { h } else { dmp_h };
    let eff_bpp = if dmp_bpp > 0 { dmp_bpp } else { bpp };
    let expected_bytes = eff_w.checked_mul(eff_h)?.checked_mul(eff_bpp)?;

    match encoding {
        // 0x02 = raw BGRA/RGBA, 0x03 = raw GA8
        // May contain one or multiple `[u32 stream_len][lzfse_stream]` strips starting at offset 12.
        2 | 3 => {
            if comp == 0x0a {
                let mut out = Vec::with_capacity(expected_bytes);
                let mut pos = 12usize;
                while pos + 4 <= dmp.len() && out.len() < expected_bytes {
                    let stream_len =
                        u32::from_le_bytes(dmp[pos..pos + 4].try_into().ok()?) as usize;
                    pos += 4;
                    let end = pos.checked_add(stream_len)?;
                    let slice = dmp.get(pos..end.min(dmp.len()))?;
                    let strip = decode_lzfse_stream(slice)?;
                    out.extend_from_slice(&strip);
                    pos = end;
                }
                if out.len() < expected_bytes {
                    return None;
                }
                Some(out)
            } else {
                let body = &dmp[16..];
                Some(body.get(..expected_bytes)?.to_vec())
            }
        }
        // 0x04 = palette-indexed (16-byte header + palette + [u32 stream_len][lzfse_stream]...)
        4 => {
            if dmp.len() < 16 {
                return None;
            }
            let pal_count = u16::from_le_bytes([dmp[12], dmp[13]]) as usize;
            let pal_entry_size = u16::from_le_bytes([dmp[14], dmp[15]]) as usize;
            let entry_bpp = if pal_entry_size > 0 { pal_entry_size } else { eff_bpp };
            let pal_bytes = pal_count * entry_bpp;
            let pal_off = 16;
            let palette = dmp.get(pal_off..pal_off + pal_bytes)?;
            let idx_data = &dmp[pal_off + pal_bytes..];
            let pixel_count = eff_w * eff_h;
            let indices = if comp == 0x0a {
                let mut out = Vec::with_capacity(pixel_count);
                let mut pos = 0usize;
                while pos + 4 <= idx_data.len() && out.len() < pixel_count {
                    let stream_len =
                        u32::from_le_bytes(idx_data[pos..pos + 4].try_into().ok()?) as usize;
                    if stream_len > 0 && pos + 4 + stream_len <= idx_data.len() {
                        let slice = &idx_data[pos + 4..pos + 4 + stream_len];
                        if let Some(strip) = decode_lzfse_stream(slice) {
                            out.extend_from_slice(&strip);
                            pos += 4 + stream_len;
                            continue;
                        }
                    }
                    // Fallback: scan for bvx* marker
                    if let Some(off) = find_bvx_start(&idx_data[pos..]) {
                        let strip = decode_lzfse_stream(&idx_data[pos + off..])?;
                        out.extend_from_slice(&strip);
                    }
                    break;
                }
                out
            } else {
                idx_data.to_vec()
            };
            if indices.len() < pixel_count {
                return None;
            }
            let mut out = Vec::with_capacity(pixel_count * eff_bpp);
            for &idx in &indices[..pixel_count] {
                let p_off = (idx as usize) * entry_bpp;
                if p_off + eff_bpp <= palette.len() {
                    out.extend_from_slice(&palette[p_off..p_off + eff_bpp]);
                } else {
                    out.extend(std::iter::repeat(0).take(eff_bpp));
                }
            }
            Some(out)
        }
        _ => None,
    }
}

fn find_bvx_start(data: &[u8]) -> Option<usize> {
    let limit = data.len().min(32);
    for i in 0..limit.saturating_sub(3) {
        let sig = &data[i..i + 4];
        if sig == b"bvx2" || sig == b"bvxn" || sig == b"bvx-" || sig == b"bvx1" {
            return Some(i);
        }
    }
    None
}

fn decode_lzfse_stream(data: &[u8]) -> Option<Vec<u8>> {
    let mut decoder = LzfseRingDecoder::default();
    let mut out = Vec::new();
    decoder.decode_bytes(data, &mut out).ok()?;
    Some(out)
}

fn unpremultiply(c: u8, a: u8) -> u8 {
    if a == 0 || a == 255 {
        return c;
    }
    (((c as u32) * 255 + (a as u32) / 2) / (a as u32)).min(255) as u8
}

fn apply_tint(rgba: &[u8], tint: Rgba) -> Vec<u8> {
    let mut out = vec![0u8; rgba.len()];
    for i in (0..rgba.len()).step_by(4) {
        let a = ((rgba[i + 3] as u32 * tint.a as u32) / 255) as u8;
        out[i] = tint.r;
        out[i + 1] = tint.g;
        out[i + 2] = tint.b;
        out[i + 3] = a;
    }
    out
}

fn maybe_downsample_rgba(mut w: u32, mut h: u32, mut rgba: Vec<u8>, max_dim: u32) -> (u32, u32, Vec<u8>) {
    while w.max(h) > max_dim && w >= 2 && h >= 2 {
        let nw = w / 2;
        let nh = h / 2;
        let mut next = vec![0u8; (nw as usize) * (nh as usize) * 4];
        for y in 0..nh {
            for x in 0..nw {
                let mut sums = [0u32; 4];
                for dy in 0..2 {
                    for dx in 0..2 {
                        let off = (((y * 2 + dy) * w + (x * 2 + dx)) as usize) * 4;
                        for c in 0..4 {
                            sums[c] += rgba[off + c] as u32;
                        }
                    }
                }
                let dst = ((y * nw + x) as usize) * 4;
                for c in 0..4 {
                    next[dst + c] = (sums[c] / 4) as u8;
                }
            }
        }
        w = nw;
        h = nh;
        rgba = next;
    }
    (w, h, rgba)
}

fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let stride = (width as usize).checked_mul(4)?;
    if rgba.len() < stride.checked_mul(height as usize)? {
        return None;
    }
    let mut raw = Vec::with_capacity((stride + 1) * (height as usize));
    for y in 0..height as usize {
        raw.push(0); // filter type 0 (None)
        raw.extend_from_slice(&rgba[y * stride..(y + 1) * stride]);
    }
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&raw).ok()?;
    let idat = encoder.finish().ok()?;

    let mut out = Vec::with_capacity(idat.len() + 64);
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(6); // RGBA
    ihdr.push(0); // compression
    ihdr.push(0); // filter
    ihdr.push(0); // interlace
    write_png_chunk(&mut out, b"IHDR", &ihdr);
    write_png_chunk(&mut out, b"IDAT", &idat);
    write_png_chunk(&mut out, b"IEND", &[]);
    Some(out)
}

fn write_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(data);
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(chunk_type);
    hasher.update(data);
    out.extend_from_slice(&hasher.finalize().to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn extract_ipa_and_test(ipa_rel: &str) -> Option<ExtractedSplash> {
        let ipa_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(ipa_rel);
        if !ipa_path.is_file() {
            return None;
        }
        let file = fs::File::open(&ipa_path).ok()?;
        let mut archive = zip::ZipArchive::new(file).ok()?;
        let tmp = std::env::temp_dir().join(format!(
            "hm_splash_test_{}_{}",
            std::process::id(),
            ipa_path.file_stem()?.to_string_lossy()
        ));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).ok()?;

        let mut app_root: Option<PathBuf> = None;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).ok()?;
            let name = entry.name().to_string();
            // Only extract Info.plist, Assets.car, and Launch* storyboardc files for speed
            if !name.starts_with("Payload/") {
                continue;
            }
            let parts: Vec<&str> = name.split('/').collect();
            if parts.len() < 3 || !parts[1].ends_with(".app") {
                continue;
            }
            let rel = parts[2..].join("/");
            if rel != "Info.plist"
                && rel != "Assets.car"
                && !rel.contains("Launch")
                && !rel.contains("launch")
                && !rel.contains("Default")
            {
                continue;
            }
            if entry.is_dir() {
                continue;
            }
            let dst = tmp.join(&rel);
            if let Some(p) = dst.parent() {
                let _ = fs::create_dir_all(p);
            }
            let mut buf = Vec::new();
            entry.read_to_end(&mut buf).ok()?;
            fs::write(&dst, buf).ok()?;
            app_root = Some(tmp.clone());
        }

        let res = app_root.and_then(|root| extract_splash_from_app_dir(&root));
        let _ = fs::remove_dir_all(&tmp);
        res
    }

    #[test]
    fn extracts_real_ipa_splashes_when_suite_present() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        if !root.join("artifacts/ipa-suite/level3/Delta.ipa").is_file() {
            return;
        }

        // Delta: dark gray background + Delta logo from Assets.car (Deepmap2 palette 0x04)
        let delta = extract_ipa_and_test("artifacts/ipa-suite/level3/Delta.ipa")
            .expect("Delta should have a splash screen");
        assert_eq!(delta.spec.background_color, "#323232");
        assert_eq!(delta.spec.elements.len(), 1);
        assert_eq!(delta.assets.len(), 1);
        assert!(png_dimensions(&delta.assets[0].1).is_some());
        let delta_json = serde_json::to_string(&delta.spec).unwrap();
        assert!(delta_json.contains("\"contentMode\":\"contain\""));
        assert!(delta_json.contains("\"fullScreen\":false"));

        // Pocket8: full-screen Splash image from Assets.car (Deepmap2 KCBC chunked)
        let pocket8 = extract_ipa_and_test("artifacts/ipa-suite/level3/Pocket8.ipa")
            .expect("Pocket8 should have a splash screen");
        assert_eq!(pocket8.spec.elements.len(), 1);
        assert!(!pocket8.assets.is_empty());
        assert!(png_dimensions(&pocket8.assets[0].1).is_some());
        let pocket8_json = serde_json::to_string(&pocket8.spec).unwrap();
        assert!(pocket8_json.contains("\"contentMode\":\"cover\""));
        assert!(pocket8_json.contains("\"fullScreen\":true"));

        // Feather: Glyph GA8 tinted with labelColor (light=black, dark=white)
        let feather = extract_ipa_and_test("artifacts/ipa-suite/level2/Feather.ipa")
            .expect("Feather should have a splash screen");
        assert_eq!(feather.spec.elements.len(), 1);
        assert_eq!(feather.assets.len(), 2, "Feather should have light + dark tinted glyph PNGs");

        // Spotube5: LaunchBackground + LaunchImage + BrandingImage
        let spotube5 = extract_ipa_and_test("artifacts/ipa-suite/level3/Spotube5.ipa")
            .expect("Spotube5 should have a splash screen");
        assert!(spotube5.spec.elements.len() >= 2);
        assert!(spotube5.assets.len() >= 2);

        // CodeApp: VS Code colored UIView layout
        let codeapp = extract_ipa_and_test("artifacts/ipa-suite/level4/CodeApp.ipa")
            .expect("CodeApp should have a splash screen");
        assert_eq!(codeapp.spec.elements.len(), 3);

        // SideStore: custom adaptive Background color (light=#FFFFFF, dark=#1C1C1E)
        let sidestore = extract_ipa_and_test("artifacts/ipa-suite/level2/SideStore.ipa")
            .expect("SideStore should have a splash screen");
        assert_eq!(sidestore.spec.background_color, "#FFFFFF");
        assert_eq!(sidestore.spec.background_color_dark, "#1C1C1E");

        // Calculator: empty UILaunchStoryboardName -> NO splash
        assert!(extract_ipa_and_test("artifacts/ipa-suite/Calculator.tipa").is_none());

        // Aidoku: empty UILaunchScreen {} -> NO splash
        assert!(extract_ipa_and_test("artifacts/ipa-suite/level2/Aidoku.ipa").is_none());

        // Mirarr: 1x1 placeholder LaunchImage -> NO splash
        assert!(extract_ipa_and_test("artifacts/ipa-suite/level3/Mirarr.ipa").is_none());
    }
}
