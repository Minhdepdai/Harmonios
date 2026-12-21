//! Lock-free radio policy state for Bluetooth, Wi-Fi, Cellular, and Airplane Mode.

#[path = "bluetooth_hci.rs"]
pub mod hci;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

pub const CB_MANAGER_STATE_POWERED_OFF: u32 = 4;
pub const CB_MANAGER_STATE_POWERED_ON: u32 = 5;

static BT_STATE: AtomicU32 = AtomicU32::new(CB_MANAGER_STATE_POWERED_ON);
static BT_POWERED_ON: AtomicBool = AtomicBool::new(true);
static BT_SCANNING: AtomicBool = AtomicBool::new(false);
static BT_USER_ENABLED: AtomicBool = AtomicBool::new(true);
static WIFI_USER_ENABLED: AtomicBool = AtomicBool::new(true);
static CELLULAR_USER_ENABLED: AtomicBool = AtomicBool::new(true);
static AIRPLANE_MODE_ENABLED: AtomicBool = AtomicBool::new(false);

pub fn set_bluetooth_state(cb_state: u32, powered_on: bool) {
    let clamped_state = cb_state.min(CB_MANAGER_STATE_POWERED_ON);
    BT_STATE.store(clamped_state, Ordering::Release);
    BT_POWERED_ON.store(powered_on, Ordering::Release);
}

#[inline]
pub fn bluetooth_state() -> u32 {
    if !bluetooth_effective_enabled() {
        return CB_MANAGER_STATE_POWERED_OFF;
    }
    BT_STATE.load(Ordering::Acquire)
}

#[inline]
pub fn bluetooth_powered_on() -> bool {
    bluetooth_effective_enabled()
}

#[inline]
pub fn bluetooth_scanning() -> bool {
    BT_SCANNING.load(Ordering::Acquire)
}

#[inline]
pub fn set_bluetooth_scanning(scanning: bool) {
    BT_SCANNING.store(scanning, Ordering::Release);
}

#[inline]
pub fn wifi_user_enabled() -> bool {
    WIFI_USER_ENABLED.load(Ordering::Acquire)
}

#[inline]
pub fn set_wifi_user_enabled(enabled: bool) {
    WIFI_USER_ENABLED.store(enabled, Ordering::Release);
}

#[inline]
pub fn cellular_user_enabled() -> bool {
    CELLULAR_USER_ENABLED.load(Ordering::Acquire)
}

#[inline]
pub fn set_cellular_user_enabled(enabled: bool) {
    CELLULAR_USER_ENABLED.store(enabled, Ordering::Release);
}

#[inline]
pub fn bt_user_enabled() -> bool {
    BT_USER_ENABLED.load(Ordering::Acquire)
}

#[inline]
pub fn set_bt_user_enabled(enabled: bool) {
    BT_USER_ENABLED.store(enabled, Ordering::Release);
}

#[inline]
pub fn airplane_mode_enabled() -> bool {
    AIRPLANE_MODE_ENABLED.load(Ordering::Acquire)
}

#[inline]
pub fn set_airplane_mode_enabled(enabled: bool) {
    AIRPLANE_MODE_ENABLED.store(enabled, Ordering::Release);
}

#[inline]
pub fn wifi_effective_enabled() -> bool {
    !AIRPLANE_MODE_ENABLED.load(Ordering::Acquire) && WIFI_USER_ENABLED.load(Ordering::Acquire)
}

#[inline]
pub fn cellular_effective_enabled() -> bool {
    !AIRPLANE_MODE_ENABLED.load(Ordering::Acquire) && CELLULAR_USER_ENABLED.load(Ordering::Acquire)
}

#[inline]
pub fn bluetooth_effective_enabled() -> bool {
    !AIRPLANE_MODE_ENABLED.load(Ordering::Acquire)
        && BT_USER_ENABLED.load(Ordering::Acquire)
        && BT_POWERED_ON.load(Ordering::Acquire)
}

#[inline]
pub fn external_network_allowed() -> bool {
    wifi_effective_enabled() || cellular_effective_enabled()
}
