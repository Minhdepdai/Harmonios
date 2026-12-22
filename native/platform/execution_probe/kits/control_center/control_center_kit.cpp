#include "control_center_kit.h"
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
#include "../bluetooth/bluetooth_kit.h"
#include "../../../vpm_hardware_bridge.h"
#include "hm_log.h"

extern "C" {
float hm_iokit_get_display_brightness();
void hm_iokit_set_display_brightness(float brightness);
float hm_iokit_get_audio_volume();
bool hm_iokit_get_wifi_enabled();
void hm_iokit_set_wifi_enabled(bool enabled);
bool hm_iokit_get_cellular_enabled();
void hm_iokit_set_cellular_enabled(bool enabled);
bool hm_iokit_get_airplane_mode();
void hm_iokit_set_airplane_mode(bool enabled);
}

namespace hm::probe::kits {
namespace {

struct ControlCenterKitState {
    bool wifiMonInstalled = false;
    bool radiosInstalled = false;
    bool cellularInstalled = false;
    bool displayInstalled = false;
    bool volumeDsInstalled = false;
    bool volumeRouteDsInstalled = false;
    bool volumeCtrlInstalled = false;
    bool mruVolumeCtrlInstalled = false;
    bool mruVolumeVcInstalled = false;
    bool avSysCtrlInstalled = false;
    bool bundleHookInstalled = false;
    void *origDisplaySliderDidChange = nullptr;
    void *origDisplaySetBacklight = nullptr;
    void *origCellularButtonTapped = nullptr;
    void *origCellularSetEnabled = nullptr;
    void *origCellularSetSelected = nullptr;
    void *origCellularSetInoperative = nullptr;
    void *origMruSliderDidChange = nullptr;
    void *origBundleLoad = nullptr;
    void *origBundleLoadError = nullptr;
};

PerGuestState<ControlCenterKitState> gCcState;

bool AllControlCenterHooksInstalled(const ControlCenterKitState &st) {
    return st.wifiMonInstalled && st.radiosInstalled && st.cellularInstalled &&
           st.displayInstalled && st.volumeDsInstalled && st.volumeRouteDsInstalled &&
           st.volumeCtrlInstalled && st.mruVolumeCtrlInstalled &&
           st.mruVolumeVcInstalled && st.avSysCtrlInstalled;
}

bool HookReturnTrue(void *, void *) { return true; }

void PostGuestNotificationUtf8(const char *name, void *sender) {
    GuestSceneCalls calls;
    void *nsName = Utf8ToGuestString(calls, name);
    if (!nsName) return;
    void *ncCls = calls.getClass("NSNotificationCenter");
    if (!ncCls) return;
    void *defImp = calls.lookup(ncCls, "defaultCenter");
    if (!defImp) return;
    using Msg0 = void *(*)(void *, void *);
    void *nc = reinterpret_cast<Msg0>(defImp)(ncCls, calls.selector("defaultCenter"));
    if (!nc) return;
    void *postImp = calls.lookup(nc, "postNotificationName:object:");
    if (!postImp) return;
    using Msg2 = void (*)(void *, void *, void *, void *);
    reinterpret_cast<Msg2>(postImp)(nc, calls.selector("postNotificationName:object:"), nsName, sender);
}

bool HookBundleLoad(void *self, void *cmd) {
    GuestX18Guard guard;
    void *orig = gCcState.current().origBundleLoad;
    if (!orig) return false;
    using OrigFn = bool (*)(void *, void *);
    const bool ok = reinterpret_cast<OrigFn>(orig)(self, cmd);
    if (ok && !AllControlCenterHooksInstalled(gCcState.current())) {
        GuestSceneCalls calls;
        InstallControlCenterKit(calls);
        InstallBluetoothKit(calls);
    }
    return ok;
}

bool HookBundleLoadError(void *self, void *cmd, void **errOut) {
    GuestX18Guard guard;
    void *orig = gCcState.current().origBundleLoadError;
    if (!orig) return false;
    using OrigFn = bool (*)(void *, void *, void **);
    const bool ok = reinterpret_cast<OrigFn>(orig)(self, cmd, errOut);
    if (ok && !AllControlCenterHooksInstalled(gCcState.current())) {
        GuestSceneCalls calls;
        InstallControlCenterKit(calls);
        InstallBluetoothKit(calls);
    }
    return ok;
}

// ---- WFControlCenterStateMonitor (Control Center Wi-Fi virtual switch) ----
// WFControlCenterState: 1=Off, 2=Disconnected, 3=Associating, 4=Associated(ON)
int64_t HookWfState(void *, void *) {
    GuestX18Guard guard;
    return hm_iokit_get_wifi_enabled() ? 4 : 1;
}

void HookWfPerformAction(void *self, void *) {
    GuestX18Guard guard;
    const bool next = !hm_iokit_get_wifi_enabled();
    hm_iokit_set_wifi_enabled(next);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCC", "WiFi toggle -> %{public}d", next ? 1 : 0);
    GuestSceneCalls calls;
    if (void *hImp = calls.lookup(self, "handler")) {
        using Msg0 = void *(*)(void *, void *);
        if (void *handler = reinterpret_cast<Msg0>(hImp)(self, calls.selector("handler"))) {
            InvokeVoidBlock(handler);
            return;
        }
    }
    if (void *sImp = calls.lookup(self, "setState:")) {
        using Msg1 = void (*)(void *, void *, int64_t);
        reinterpret_cast<Msg1>(sImp)(self, calls.selector("setState:"), next ? 4 : 1);
    }
}

void HookWfPerformActionCompletion(void *self, void *, void *completion) {
    GuestX18Guard guard;
    HookWfPerformAction(self, nullptr);
    if (completion) InvokeVoidBlock(completion);
}

// ---- RadiosPreferences (Control Center Airplane Mode virtual switch) ----
bool HookRadiosAirplaneMode(void *, void *) {
    GuestX18Guard guard;
    return hm_iokit_get_airplane_mode();
}

void HookRadiosSetAirplaneMode(void *self, void *, bool enabled) {
    GuestX18Guard guard;
    hm_iokit_set_airplane_mode(enabled);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCC", "AirplaneMode toggle -> %{public}d", enabled ? 1 : 0);
    GuestSceneCalls calls;
    if (void *dImp = calls.lookup(self, "delegate")) {
        using Msg0 = void *(*)(void *, void *);
        if (void *del = reinterpret_cast<Msg0>(dImp)(self, calls.selector("delegate"))) {
            if (void *cImp = calls.lookup(del, "airplaneModeChanged")) {
                using MsgVoid0 = void (*)(void *, void *);
                reinterpret_cast<MsgVoid0>(cImp)(del, calls.selector("airplaneModeChanged"));
            }
        }
    }
    PostGuestNotificationUtf8("BluetoothPowerChangedNotification", nullptr);
}

// ---- CCUICellularDataModuleViewController (Control Center Cellular Data virtual switch) ----
bool HookCellularSelected(void *, void *) {
    GuestX18Guard guard;
    return hm_iokit_get_cellular_enabled();
}

bool HookCellularOff(void *, void *) {
    GuestX18Guard guard;
    return !hm_iokit_get_cellular_enabled();
}

void HookCellularSetEnabled(void *self, void *cmd, bool) {
    GuestX18Guard guard;
    if (void *orig = gCcState.current().origCellularSetEnabled) {
        using OrigFn = void (*)(void *, void *, bool);
        reinterpret_cast<OrigFn>(orig)(self, cmd, true);
    }
}

void HookCellularSetSelected(void *self, void *cmd, bool) {
    GuestX18Guard guard;
    if (void *orig = gCcState.current().origCellularSetSelected) {
        using OrigFn = void (*)(void *, void *, bool);
        reinterpret_cast<OrigFn>(orig)(self, cmd, hm_iokit_get_cellular_enabled());
    }
}

void HookCellularSetInoperative(void *self, void *cmd, bool) {
    GuestX18Guard guard;
    if (void *orig = gCcState.current().origCellularSetInoperative) {
        using OrigFn = void (*)(void *, void *, bool);
        reinterpret_cast<OrigFn>(orig)(self, cmd, false);
    }
}

void HookCellularButtonTapped(void *self, void *cmd, void *button, void *event) {
    GuestX18Guard guard;
    const bool next = !hm_iokit_get_cellular_enabled();
    hm_iokit_set_cellular_enabled(next);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCC", "Cellular toggle -> %{public}d", next ? 1 : 0);
    GuestSceneCalls calls;
    if (void *sImp = calls.lookup(self, "setSelected:")) {
        using MsgBool = void (*)(void *, void *, bool);
        reinterpret_cast<MsgBool>(sImp)(self, calls.selector("setSelected:"), next);
    }
    if (void *subImp = calls.lookup(self, "setSubtitle:")) {
        using MsgObj = void (*)(void *, void *, void *);
        reinterpret_cast<MsgObj>(subImp)(self, calls.selector("setSubtitle:"),
            Utf8ToGuestString(calls, next ? "On" : "Off"));
    }
    void *orig = gCcState.current().origCellularButtonTapped;
    if (orig) {
        using OrigFn = void (*)(void *, void *, void *, void *);
        reinterpret_cast<OrigFn>(orig)(self, cmd, button, event);
    }
}

// ---- CCUIDisplayModuleViewController (Real Brightness -> HarmonyOS window.setWindowBrightness) ----
float HookDisplayBacklightLevel(void *, void *) {
    GuestX18Guard guard;
    return hm_iokit_get_display_brightness();
}

void HookDisplaySetBacklightLevel(void *self, void *cmd, float level) {
    GuestX18Guard guard;
    hm_iokit_set_display_brightness(level);
    void *orig = gCcState.current().origDisplaySetBacklight;
    if (orig) {
        using OrigFn = void (*)(void *, void *, float);
        reinterpret_cast<OrigFn>(orig)(self, cmd, level);
    }
}

void HookDisplaySliderValueDidChange(void *self, void *cmd, void *slider) {
    GuestX18Guard guard;
    if (slider) {
        GuestSceneCalls calls;
        if (void *vImp = calls.lookup(slider, "value")) {
            using MsgFloat = float (*)(void *, void *);
            const float val = reinterpret_cast<MsgFloat>(vImp)(slider, calls.selector("value"));
            hm_iokit_set_display_brightness(val);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCC", "Brightness slider -> %{public}.3f", val);
        }
    }
    void *orig = gCcState.current().origDisplaySliderDidChange;
    if (orig) {
        using OrigFn = void (*)(void *, void *, void *);
        reinterpret_cast<OrigFn>(orig)(self, cmd, slider);
    }
}

// ---- MPVolumeController / MRUVolumeController / AVSystemController (Real Volume -> OHAudio) ----
uint32_t HookVolumeCapabilities(void *, void *) {
    return 7; // Relative (1) | Absolute (2) | Mute (4)
}

float HookVolumeDsGetVolume(void *, void *) {
    GuestX18Guard guard;
    return hm_iokit_get_audio_volume();
}

void NotifyVolumeDsDelegate(void *self, float vol) {
    GuestSceneCalls calls;
    void *dImp = calls.lookup(self, "delegate");
    if (!dImp) return;
    using Msg0 = void *(*)(void *, void *);
    void *del = reinterpret_cast<Msg0>(dImp)(self, calls.selector("delegate"));
    if (!del) return;
    if (void *cImp = calls.lookup(del, "volumeControllerDataSource:didChangeVolume:")) {
        using MsgVol = void (*)(void *, void *, void *, float);
        reinterpret_cast<MsgVol>(cImp)(
            del, calls.selector("volumeControllerDataSource:didChangeVolume:"), self, vol);
    }
}

void HookVolumeDsSetVolume(void *self, void *, float vol) {
    GuestX18Guard guard;
    hm_vpm_audio_output_set_volume(vol);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCC", "Volume slider -> %{public}.3f", vol);
    NotifyVolumeDsDelegate(self, hm_iokit_get_audio_volume());
}

void HookVolumeDsSetVolumeDelay(void *self, void *, float vol, double) {
    GuestX18Guard guard;
    hm_vpm_audio_output_set_volume(vol);
    NotifyVolumeDsDelegate(self, hm_iokit_get_audio_volume());
}

void HookVolumeDsNoop(void *, void *) {}

bool HookVolumeDsReturnFalse(void *, void *) { return false; }

void HookMruSliderValueDidChange(void *self, void *cmd, void *slider) {
    GuestX18Guard guard;
    if (slider) {
        GuestSceneCalls calls;
        if (void *vImp = calls.lookup(slider, "value")) {
            using MsgFloat = float (*)(void *, void *);
            const float val = reinterpret_cast<MsgFloat>(vImp)(slider, calls.selector("value"));
            hm_vpm_audio_output_set_volume(val);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCC", "MRUVolume slider -> %{public}.3f", val);
        }
    }
    void *orig = gCcState.current().origMruSliderDidChange;
    if (orig) {
        using OrigFn = void (*)(void *, void *, void *);
        reinterpret_cast<OrigFn>(orig)(self, cmd, slider);
    }
}

bool HookAvSysCtrlGetVolume(void *, void *, float *outVol, void *) {
    GuestX18Guard guard;
    if (outVol) *outVol = hm_iokit_get_audio_volume();
    return true;
}

bool HookAvSysCtrlSetVolume(void *, void *, float vol, void *) {
    GuestX18Guard guard;
    hm_vpm_audio_output_set_volume(vol);
    return true;
}

} // namespace

void ResetControlCenterKit() { gCcState.eraseCurrent(); }

bool IsSpringBoardProcess()
{
    const auto &argv = CurrentSession().customArgv;
    if (argv.empty()) return false;
    const std::string &exe = argv[0];
    return exe.find("SpringBoard") != std::string::npos;
}

bool InstallControlCenterKit(GuestSceneCalls &calls)
{
    if (!IsSpringBoardProcess()) {
        return false;
    }
    auto &st = gCcState.current();
    bool installedAny = false;

    if (!st.wifiMonInstalled) {
        if (void *cls = calls.getClass("WFControlCenterStateMonitor")) {
            SwizzleInstanceMethod(calls, cls, "state", reinterpret_cast<void *>(HookWfState));
            SwizzleInstanceMethod(calls, cls, "performAction", reinterpret_cast<void *>(HookWfPerformAction));
            SwizzleInstanceMethod(calls, cls, "performAction:", reinterpret_cast<void *>(HookWfPerformActionCompletion));
            st.wifiMonInstalled = true;
            installedAny = true;
        }
    }
    if (!st.radiosInstalled) {
        if (void *cls = calls.getClass("RadiosPreferences")) {
            SwizzleInstanceMethod(calls, cls, "airplaneMode", reinterpret_cast<void *>(HookRadiosAirplaneMode));
            SwizzleInstanceMethod(calls, cls, "setAirplaneMode:", reinterpret_cast<void *>(HookRadiosSetAirplaneMode));
            st.radiosInstalled = true;
            installedAny = true;
        }
    }
    if (!st.cellularInstalled) {
        if (void *cls = calls.getClass("CCUICellularDataModuleViewController")) {
            SwizzleInstanceMethod(calls, cls, "isEnabled", reinterpret_cast<void *>(HookReturnTrue));
            SwizzleInstanceMethod(calls, cls, "isInoperative", reinterpret_cast<void *>(HookReturnFalse));
            SwizzleInstanceMethod(calls, cls, "isSelected", reinterpret_cast<void *>(HookCellularSelected));
            SwizzleInstanceMethod(calls, cls, "_isCellularDataDisabled", reinterpret_cast<void *>(HookReturnFalse));
            SwizzleInstanceMethod(calls, cls, "_isCellularDataActive", reinterpret_cast<void *>(HookCellularSelected));
            SwizzleInstanceMethod(calls, cls, "_isCellularDataOff", reinterpret_cast<void *>(HookCellularOff));
            st.origCellularSetEnabled = SwizzleInstanceMethod(
                calls, cls, "setEnabled:", reinterpret_cast<void *>(HookCellularSetEnabled));
            st.origCellularSetInoperative = SwizzleInstanceMethod(
                calls, cls, "setInoperative:", reinterpret_cast<void *>(HookCellularSetInoperative));
            st.origCellularSetSelected = SwizzleInstanceMethod(
                calls, cls, "setSelected:", reinterpret_cast<void *>(HookCellularSetSelected));
            st.origCellularButtonTapped = SwizzleInstanceMethod(
                calls, cls, "buttonTapped:forEvent:", reinterpret_cast<void *>(HookCellularButtonTapped));
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCC", "Hooked CCUICellularDataModuleViewController");
            st.cellularInstalled = true;
            installedAny = true;
        }
    }
    if (!st.displayInstalled) {
        if (void *cls = calls.getClass("CCUIDisplayModuleViewController")) {
            SwizzleInstanceMethod(calls, cls, "_backlightLevel", reinterpret_cast<void *>(HookDisplayBacklightLevel));
            st.origDisplaySetBacklight = SwizzleInstanceMethod(
                calls, cls, "_setBacklightLevel:", reinterpret_cast<void *>(HookDisplaySetBacklightLevel));
            st.origDisplaySliderDidChange = SwizzleInstanceMethod(
                calls, cls, "_sliderValueDidChange:", reinterpret_cast<void *>(HookDisplaySliderValueDidChange));
            st.displayInstalled = true;
            installedAny = true;
        }
    }
    if (!st.volumeDsInstalled) {
        if (void *cls = calls.getClass("MPVolumeControllerSystemDataSource")) {
            SwizzleInstanceMethod(calls, cls, "isVolumeControlAvailable", reinterpret_cast<void *>(HookReturnTrue));
            SwizzleInstanceMethod(calls, cls, "volumeControlCapabilities", reinterpret_cast<void *>(HookVolumeCapabilities));
            SwizzleInstanceMethod(calls, cls, "volume", reinterpret_cast<void *>(HookVolumeDsGetVolume));
            SwizzleInstanceMethod(calls, cls, "setVolume:", reinterpret_cast<void *>(HookVolumeDsSetVolume));
            SwizzleInstanceMethod(
                calls, cls, "setVolume:withNotificationDelay:", reinterpret_cast<void *>(HookVolumeDsSetVolumeDelay));
            SwizzleInstanceMethod(calls, cls, "_setup", reinterpret_cast<void *>(HookVolumeDsNoop));
            SwizzleInstanceMethod(calls, cls, "_reload", reinterpret_cast<void *>(HookVolumeDsNoop));
            SwizzleInstanceMethod(calls, cls, "reload", reinterpret_cast<void *>(HookVolumeDsNoop));
            SwizzleInstanceMethod(calls, cls, "initializeVolume", reinterpret_cast<void *>(HookVolumeDsNoop));
            SwizzleInstanceMethod(calls, cls, "_tearDown", reinterpret_cast<void *>(HookVolumeDsNoop));
            SwizzleInstanceMethod(calls, cls, "isMuted", reinterpret_cast<void *>(HookVolumeDsReturnFalse));
            SwizzleInstanceMethod(calls, cls, "_supportsNativeMute", reinterpret_cast<void *>(HookVolumeDsReturnFalse));
            st.volumeDsInstalled = true;
            installedAny = true;
        }
    }
    if (!st.volumeRouteDsInstalled) {
        if (void *cls = calls.getClass("MPVolumeControllerRouteDataSource")) {
            SwizzleInstanceMethod(calls, cls, "isVolumeControlAvailable", reinterpret_cast<void *>(HookReturnTrue));
            SwizzleInstanceMethod(calls, cls, "volumeControlCapabilities", reinterpret_cast<void *>(HookVolumeCapabilities));
            SwizzleInstanceMethod(calls, cls, "volume", reinterpret_cast<void *>(HookVolumeDsGetVolume));
            SwizzleInstanceMethod(calls, cls, "setVolume:", reinterpret_cast<void *>(HookVolumeDsSetVolume));
            SwizzleInstanceMethod(
                calls, cls, "setVolume:withNotificationDelay:", reinterpret_cast<void *>(HookVolumeDsSetVolumeDelay));
            SwizzleInstanceMethod(calls, cls, "_initializeVolume", reinterpret_cast<void *>(HookVolumeDsNoop));
            SwizzleInstanceMethod(calls, cls, "initializeVolume", reinterpret_cast<void *>(HookVolumeDsNoop));
            SwizzleInstanceMethod(calls, cls, "reload", reinterpret_cast<void *>(HookVolumeDsNoop));
            SwizzleInstanceMethod(calls, cls, "isMuted", reinterpret_cast<void *>(HookVolumeDsReturnFalse));
            SwizzleInstanceMethod(calls, cls, "_supportsNativeMute", reinterpret_cast<void *>(HookVolumeDsReturnFalse));
            st.volumeRouteDsInstalled = true;
            installedAny = true;
        }
    }
    if (!st.volumeCtrlInstalled) {
        if (void *cls = calls.getClass("MPVolumeController")) {
            SwizzleInstanceMethod(calls, cls, "isVolumeControlAvailable", reinterpret_cast<void *>(HookReturnTrue));
            SwizzleInstanceMethod(calls, cls, "volumeControlCapabilities", reinterpret_cast<void *>(HookVolumeCapabilities));
            SwizzleInstanceMethod(calls, cls, "volumeValue", reinterpret_cast<void *>(HookVolumeDsGetVolume));
            SwizzleInstanceMethod(calls, cls, "setVolumeValue:", reinterpret_cast<void *>(HookVolumeDsSetVolume));
            st.volumeCtrlInstalled = true;
            installedAny = true;
        }
    }
    if (!st.mruVolumeCtrlInstalled) {
        if (void *cls = calls.getClass("MRUVolumeController")) {
            SwizzleInstanceMethod(calls, cls, "isVolumeControlAvailable", reinterpret_cast<void *>(HookReturnTrue));
            SwizzleInstanceMethod(calls, cls, "volumeControlCapabilities", reinterpret_cast<void *>(HookVolumeCapabilities));
            SwizzleInstanceMethod(calls, cls, "volumeValue", reinterpret_cast<void *>(HookVolumeDsGetVolume));
            SwizzleInstanceMethod(calls, cls, "setVolumeValue:", reinterpret_cast<void *>(HookVolumeDsSetVolume));
            st.mruVolumeCtrlInstalled = true;
            installedAny = true;
        }
    }
    if (!st.mruVolumeVcInstalled) {
        if (void *cls = calls.getClass("MRUVolumeViewController")) {
            st.origMruSliderDidChange = SwizzleInstanceMethod(
                calls, cls, "sliderValueDidChange:", reinterpret_cast<void *>(HookMruSliderValueDidChange));
            st.mruVolumeVcInstalled = true;
            installedAny = true;
        }
    }
    if (!st.avSysCtrlInstalled) {
        if (void *cls = calls.getClass("AVSystemController")) {
            SwizzleInstanceMethod(calls, cls, "getVolume:forCategory:", reinterpret_cast<void *>(HookAvSysCtrlGetVolume));
            SwizzleInstanceMethod(calls, cls, "setVolumeTo:forCategory:", reinterpret_cast<void *>(HookAvSysCtrlSetVolume));
            st.avSysCtrlInstalled = true;
            installedAny = true;
        }
    }
    if (!st.bundleHookInstalled) {
        if (void *cls = calls.getClass("NSBundle")) {
            st.origBundleLoad = SwizzleInstanceMethod(
                calls, cls, "load", reinterpret_cast<void *>(HookBundleLoad));
            st.origBundleLoadError = SwizzleInstanceMethod(
                calls, cls, "loadAndReturnError:", reinterpret_cast<void *>(HookBundleLoadError));
            st.bundleHookInstalled = true;
            installedAny = true;
        }
    }
    return installedAny;
}

} // namespace hm::probe::kits
#endif
