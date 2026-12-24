//! Shared desktop simulator session state in the common Rust kernel.
//!
//! Coordinates the `MirrorServer` framebuffer, device display profiles
//! (iPhone / Apple Watch), touch/key event history, console ring buffer, and
//! Mach-O run metadata so both CLI and GUI frontends share one state model.

use crate::host::framebuffer::{Framebuffer, MirrorServer};
use crate::host::supervisor::ExecutionMode;
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

const MAX_LOG_LINES: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceProfile {
    Iphone,
    Watch,
}

impl DeviceProfile {
    pub fn logical_dimensions(self) -> (u32, u32) {
        match self {
            DeviceProfile::Iphone => (1272, 2860),
            DeviceProfile::Watch => (868, 1061),
        }
    }

    /// Preview framebuffer resolution scaled down for fast CPU status painting.
    pub fn preview_dimensions(self) -> (u32, u32) {
        match self {
            DeviceProfile::Iphone => (360, 810),
            DeviceProfile::Watch => (360, 440),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            DeviceProfile::Iphone => "iPhone (iOS 27.3)",
            DeviceProfile::Watch => "Apple Watch (watchOS 27.2)",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSnapshot {
    pub profile: DeviceProfile,
    pub execution_mode: ExecutionMode,
    pub device_name: String,
    pub width: u32,
    pub height: u32,
    pub preview_width: u32,
    pub preview_height: u32,
    pub seq: u64,
    pub bytes: usize,
    pub base_url: String,
    pub status: String,
    pub image_path: String,
    pub traps: u64,
    pub tls_traps: u64,
    pub pac_stripped: u64,
    pub elapsed_ms: u64,
    pub returned: Option<i64>,
    pub console_lines: Vec<String>,
    pub last_event: String,
}

struct SessionInner {
    profile: DeviceProfile,
    execution_mode: ExecutionMode,
    status: String,
    image_path: String,
    traps: u64,
    tls_traps: u64,
    pac_stripped: u64,
    elapsed_ms: u64,
    returned: Option<i64>,
    console: VecDeque<String>,
    last_event: String,
    last_touch: Option<(i32, i32)>,
}

/// Thread-safe simulator session exposing a live HTTP mirror endpoint.
pub struct EmulatorSession {
    inner: Mutex<SessionInner>,
    mirror: MirrorServer,
}

impl EmulatorSession {
    pub fn new(profile: DeviceProfile) -> Result<Self, String> {
        let (pw, ph) = profile.preview_dimensions();
        let fb = Arc::new(Mutex::new(Framebuffer::new(pw, ph)));
        let mirror = MirrorServer::start(fb)?;
        let session = Self {
            inner: Mutex::new(SessionInner {
                profile,
                execution_mode: ExecutionMode::SingleProcess,
                status: "ready".into(),
                image_path: String::new(),
                traps: 0,
                tls_traps: 0,
                pac_stripped: 0,
                elapsed_ms: 0,
                returned: None,
                console: VecDeque::new(),
                last_event: "Kernel ready".into(),
                last_touch: None,
            }),
            mirror,
        };
        session.append_log("Harmonios Rust kernel initialised");
        session.append_log("Mirror server listening on localhost");
        session.render_frame();
        Ok(session)
    }

    pub fn base_url(&self) -> &str {
        self.mirror.base_url()
    }

    pub fn set_profile(&self, profile: DeviceProfile) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.profile = profile;
            inner.last_event = format!("Profile -> {}", profile.label());
            inner.last_touch = None;
        }
        let (pw, ph) = profile.preview_dimensions();
        if let Ok(mut fb) = self.mirror.frame().lock() {
            fb.resize(pw, ph);
        }
        self.render_frame();
    }

    pub fn set_execution_mode(&self, mode: ExecutionMode) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.execution_mode = mode;
            inner.last_event = format!("Mode -> {}", mode.label());
        }
        self.append_log(format!("Execution mode -> {}", mode.label()));
        self.render_frame();
    }

    pub fn append_log(&self, line: impl Into<String>) {
        if let Ok(mut inner) = self.inner.lock() {
            let line = line.into();
            for part in line.lines() {
                if inner.console.len() >= MAX_LOG_LINES {
                    inner.console.pop_front();
                }
                inner.console.push_back(part.to_string());
            }
        }
    }

    pub fn clear_logs(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.console.clear();
        }
        self.render_frame();
    }

    pub fn record_run_result(
        &self,
        image_path: String,
        status: String,
        traps: u64,
        tls_traps: u64,
        pac_stripped: u64,
        elapsed_ms: u64,
        returned: Option<i64>,
        console: &str,
    ) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.image_path = image_path;
            inner.status = status;
            inner.traps = traps;
            inner.tls_traps = tls_traps;
            inner.pac_stripped = pac_stripped;
            inner.elapsed_ms = elapsed_ms;
            inner.returned = returned;
            inner.last_event = format!("Run finished ({traps} traps, {elapsed_ms}ms)");
        }
        if !console.is_empty() {
            self.append_log(console);
        }
        self.render_frame();
    }

    pub fn handle_tap(&self, x: i32, y: i32) {
        self.record_touch("Tap", x, y);
    }

    pub fn handle_long_press(&self, x: i32, y: i32) {
        self.record_touch("Long Press", x, y);
    }

    pub fn handle_swipe(&self, x1: i32, y1: i32, x2: i32, y2: i32, duration_ms: i32) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.last_event = format!("Swipe ({x1},{y1}) -> ({x2},{y2}) {duration_ms}ms");
            inner.last_touch = Some((x2, y2));
        }
        self.append_log(format!("HID swipe ({x1},{y1})->({x2},{y2}) {duration_ms}ms"));
        self.render_frame();
    }

    pub fn handle_key(&self, key: &str) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.last_event = format!("Key: {key}");
        }
        self.append_log(format!("HID key: {key}"));
        self.render_frame();
    }

    pub fn handle_text(&self, text: &str) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.last_event = format!("Text: {text}");
        }
        self.append_log(format!("HID text: {text}"));
        self.render_frame();
    }

    fn record_touch(&self, kind: &str, x: i32, y: i32) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.last_event = format!("{kind} ({x}, {y})");
            inner.last_touch = Some((x, y));
        }
        self.append_log(format!("HID {kind} ({x},{y})"));
        self.render_frame();
    }

    pub fn snapshot(&self) -> SessionSnapshot {
        let inner = self.inner.lock().expect("session lock");
        let (w, h) = inner.profile.logical_dimensions();
        let (pw, ph, seq, bytes) = self
            .mirror
            .frame()
            .lock()
            .map(|fb| (fb.width, fb.height, fb.seq(), fb.bmp_bytes().len()))
            .unwrap_or((0, 0, 0, 0));
        SessionSnapshot {
            profile: inner.profile,
            execution_mode: inner.execution_mode,
            device_name: inner.profile.label().to_string(),
            width: w,
            height: h,
            preview_width: pw,
            preview_height: ph,
            seq,
            bytes,
            base_url: self.mirror.base_url().to_string(),
            status: inner.status.clone(),
            image_path: inner.image_path.clone(),
            traps: inner.traps,
            tls_traps: inner.tls_traps,
            pac_stripped: inner.pac_stripped,
            elapsed_ms: inner.elapsed_ms,
            returned: inner.returned,
            console_lines: inner.console.iter().cloned().collect(),
            last_event: inner.last_event.clone(),
        }
    }

    /// Scan out a BGRA8888 `IOSurface` backing file published via `hub.sock`
    /// straight into the `MirrorServer` framebuffer.
    pub fn present_surface_descriptor(
        &self,
        desc: &crate::host::hub_relay::SurfaceDescriptor,
    ) -> Result<(), String> {
        let bytes = std::fs::read(&desc.backing_path)
            .map_err(|e| format!("read surface {}: {e}", desc.backing_path))?;
        let mut fb = self
            .mirror
            .frame()
            .lock()
            .map_err(|_| "framebuffer mutex poisoned".to_string())?;
        if !fb.blit_iosurface_bgra(desc.width, desc.height, desc.bytes_per_row, &bytes) {
            return Err(format!(
                "invalid surface dimensions/stride ({}x{}, stride={}, bytes={})",
                desc.width,
                desc.height,
                desc.bytes_per_row,
                bytes.len()
            ));
        }
        if let Ok(mut inner) = self.inner.lock() {
            inner.status = "presenting".into();
            inner.last_event = format!(
                "Surface #{} ({}x{}) from pid {}",
                desc.surface_id, desc.width, desc.height, desc.pid
            );
        }
        Ok(())
    }

    pub fn render_frame(&self) {
        let Ok(inner) = self.inner.lock() else { return };
        let Ok(mut fb) = self.mirror.frame().lock() else { return };
        let (lw, lh) = inner.profile.logical_dimensions();
        let w = fb.width as i32;
        let h = fb.height as i32;

        // Crisp dark iOS-style wallpaper gradient
        match inner.profile {
            DeviceProfile::Iphone => {
                fb.fill_vertical_gradient((14, 22, 46), (8, 12, 24));
            }
            DeviceProfile::Watch => {
                fb.fill_vertical_gradient((10, 14, 20), (4, 6, 10));
            }
        }

        // Dynamic Island / watch top bar
        if inner.profile == DeviceProfile::Iphone {
            fb.fill_rounded_rect(w / 2 - 46, 16, 92, 24, 12, (0, 0, 0, 255));
        }

        // Status card
        let card_x = 18;
        let card_y = if inner.profile == DeviceProfile::Iphone { 84 } else { 32 };
        let card_w = w - 36;
        let card_h = 156;
        fb.fill_rounded_rect(card_x, card_y, card_w, card_h, 20, (255, 255, 255, 22));
        fb.draw_text(card_x + 18, card_y + 20, 2, "HARMONIOS KERNEL", (244, 246, 255, 255));
        fb.draw_text(
            card_x + 18,
            card_y + 48,
            1,
            &format!("STATUS: {}", inner.status.to_ascii_uppercase()),
            (94, 234, 175, 255),
        );
        fb.draw_text(
            card_x + 18,
            card_y + 68,
            1,
            &format!("DISPLAY: {}X{}", lw, lh),
            (180, 194, 220, 255),
        );
        fb.draw_text(
            card_x + 18,
            card_y + 88,
            1,
            &format!("TRAPS: {}  TLS: {}", inner.traps, inner.tls_traps),
            (180, 194, 220, 255),
        );
        fb.draw_text(
            card_x + 18,
            card_y + 108,
            1,
            &format!("PAC STRIPPED: {}", inner.pac_stripped),
            (180, 194, 220, 255),
        );
        let ev = if inner.last_event.len() > 38 {
            &inner.last_event[..38]
        } else {
            &inner.last_event
        };
        fb.draw_text(card_x + 18, card_y + 128, 1, ev, (147, 197, 253, 255));

        // Console output card
        let log_y = card_y + card_h + 18;
        let log_h = (h - log_y - 46).max(60);
        fb.fill_rounded_rect(card_x, log_y, card_w, log_h, 16, (0, 0, 0, 140));
        fb.draw_text(card_x + 14, log_y + 14, 1, "GUEST CONSOLE", (125, 140, 168, 255));
        let max_lines = ((log_h - 38) / 14).max(1) as usize;
        let start = inner.console.len().saturating_sub(max_lines);
        for (idx, line) in inner.console.iter().skip(start).enumerate() {
            let trimmed: String = line.chars().take(46).collect();
            fb.draw_text(
                card_x + 14,
                log_y + 32 + idx as i32 * 14,
                1,
                &trimmed,
                (218, 226, 240, 255),
            );
        }

        // Last touch indicator dot
        if let Some((tx, ty)) = inner.last_touch {
            let px = ((tx as f32 / lw.max(1) as f32) * w as f32) as i32;
            let py = ((ty as f32 / lh.max(1) as f32) * h as f32) as i32;
            fb.draw_circle(px, py, 14, (56, 189, 248, 90));
            fb.draw_circle(px, py, 5, (255, 255, 255, 220));
        }

        // Home Indicator
        if inner.profile == DeviceProfile::Iphone {
            fb.fill_rounded_rect(w / 2 - 58, h - 18, 116, 5, 3, (255, 255, 255, 180));
        }

        fb.commit();
    }
}
