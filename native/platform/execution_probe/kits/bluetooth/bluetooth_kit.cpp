#include "bluetooth_kit.h"
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
#include "hm_log.h"

extern "C" {
uint32_t hm_iokit_get_bluetooth_state();
bool hm_iokit_get_bt_user_enabled();
void hm_iokit_set_bt_user_enabled(bool enabled);
}

namespace hm::probe::kits {
namespace {

struct BluetoothKitState {
    bool cbInstalled = false;
    bool cbCtrlInstalled = false;
    bool btMgrInstalled = false;
    bool btModInstalled = false;
    void *origBtButtonTapped = nullptr;
    void *origBtSetEnabled = nullptr;
    void *origBtSetSelected = nullptr;
    void *origBtSetInoperative = nullptr;
};

PerGuestState<BluetoothKitState> gBtState;

bool HookBtReturnTrue(void *, void *) { return true; }

void PostBtNotificationUtf8(const char *name, void *sender) {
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

int64_t HookCBState(void *, void *) {
    GuestX18Guard guard;
    const uint32_t st = hm_iokit_get_bluetooth_state();
    // CBManagerState: 0=Unknown..5=PoweredOn; fall back to 4 (PoweredOff) if uninitialized.
    return (st >= 1 && st <= 5) ? static_cast<int64_t>(st) : 4;
}

bool HookBtMgrEnabled(void *, void *) {
    GuestX18Guard guard;
    return hm_iokit_get_bt_user_enabled();
}

bool HookBtMgrSetEnabled(void *self, void *, bool enabled) {
    GuestX18Guard guard;
    hm_iokit_set_bt_user_enabled(enabled);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCC", "Bluetooth toggle -> %{public}d", enabled ? 1 : 0);
    PostBtNotificationUtf8("BluetoothPowerChangedNotification", self);
    PostBtNotificationUtf8("BluetoothAvailabilityChangedNotification", self);
    return true;
}

void HookCBCtrlSetPowerState(void *, void *, int64_t state, void *completion) {
    GuestX18Guard guard;
    const bool on = (state == 5);
    hm_iokit_set_bt_user_enabled(on);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCC", "CBController setPowerState -> %{public}lld (on=%{public}d)",
        static_cast<long long>(state), on ? 1 : 0);
    PostBtNotificationUtf8("BluetoothPowerChangedNotification", nullptr);
    if (completion) InvokeBlockVoidPtr(completion, nullptr);
}

void HookBtModSetEnabled(void *self, void *cmd, bool) {
    GuestX18Guard guard;
    if (void *orig = gBtState.current().origBtSetEnabled) {
        using OrigFn = void (*)(void *, void *, bool);
        reinterpret_cast<OrigFn>(orig)(self, cmd, true);
    }
}

void HookBtModSetSelected(void *self, void *cmd, bool) {
    GuestX18Guard guard;
    if (void *orig = gBtState.current().origBtSetSelected) {
        using OrigFn = void (*)(void *, void *, bool);
        reinterpret_cast<OrigFn>(orig)(self, cmd, hm_iokit_get_bt_user_enabled());
    }
}

void HookBtModSetInoperative(void *self, void *cmd, bool) {
    GuestX18Guard guard;
    if (void *orig = gBtState.current().origBtSetInoperative) {
        using OrigFn = void (*)(void *, void *, bool);
        reinterpret_cast<OrigFn>(orig)(self, cmd, false);
    }
}

bool HookBtModSelected(void *, void *) {
    GuestX18Guard guard;
    return hm_iokit_get_bt_user_enabled();
}

void HookBtModButtonTapped(void *self, void *cmd, void *button, void *event) {
    GuestX18Guard guard;
    const bool next = !hm_iokit_get_bt_user_enabled();
    hm_iokit_set_bt_user_enabled(next);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCC", "Bluetooth button -> %{public}d", next ? 1 : 0);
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
    PostBtNotificationUtf8("BluetoothPowerChangedNotification", nullptr);
    void *orig = gBtState.current().origBtButtonTapped;
    if (orig) {
        using OrigFn = void (*)(void *, void *, void *, void *);
        reinterpret_cast<OrigFn>(orig)(self, cmd, button, event);
    }
}

} // namespace

void ResetBluetoothKit() { gBtState.eraseCurrent(); }

bool InstallBluetoothKit(GuestSceneCalls &calls)
{
    auto &st = gBtState.current();
    bool installedAny = false;
    if (!st.cbInstalled) {
        if (void *cls = calls.getClass("CBCentralManager")) {
            SwizzleInstanceMethod(calls, cls, "state", reinterpret_cast<void *>(HookCBState));
            SwizzleInstanceMethod(calls, cls, "stopScan", reinterpret_cast<void *>(HookNoopVoid));
            st.cbInstalled = true;
            installedAny = true;
        }
    }
    if (!st.cbCtrlInstalled) {
        if (void *cls = calls.getClass("CBController")) {
            SwizzleInstanceMethod(calls, cls, "bluetoothState", reinterpret_cast<void *>(HookCBState));
            SwizzleInstanceMethod(calls, cls, "setPowerState:completion:", reinterpret_cast<void *>(HookCBCtrlSetPowerState));
            st.cbCtrlInstalled = true;
            installedAny = true;
        }
    }
    if (!st.btMgrInstalled) {
        if (void *cls = calls.getClass("BluetoothManager")) {
            SwizzleInstanceMethod(calls, cls, "available", reinterpret_cast<void *>(HookBtReturnTrue));
            SwizzleInstanceMethod(calls, cls, "enabled", reinterpret_cast<void *>(HookBtMgrEnabled));
            SwizzleInstanceMethod(calls, cls, "powered", reinterpret_cast<void *>(HookBtMgrEnabled));
            SwizzleInstanceMethod(calls, cls, "setEnabled:", reinterpret_cast<void *>(HookBtMgrSetEnabled));
            SwizzleInstanceMethod(calls, cls, "setPowered:", reinterpret_cast<void *>(HookBtMgrSetEnabled));
            st.btMgrInstalled = true;
            installedAny = true;
        }
    }
    if (!st.btModInstalled) {
        if (void *cls = calls.getClass("CCUIBluetoothModuleViewController")) {
            SwizzleInstanceMethod(calls, cls, "isEnabled", reinterpret_cast<void *>(HookBtReturnTrue));
            SwizzleInstanceMethod(calls, cls, "isInoperative", reinterpret_cast<void *>(HookReturnFalse));
            SwizzleInstanceMethod(calls, cls, "isSelected", reinterpret_cast<void *>(HookBtModSelected));
            st.origBtSetEnabled = SwizzleInstanceMethod(
                calls, cls, "setEnabled:", reinterpret_cast<void *>(HookBtModSetEnabled));
            st.origBtSetInoperative = SwizzleInstanceMethod(
                calls, cls, "setInoperative:", reinterpret_cast<void *>(HookBtModSetInoperative));
            st.origBtSetSelected = SwizzleInstanceMethod(
                calls, cls, "setSelected:", reinterpret_cast<void *>(HookBtModSetSelected));
            st.origBtButtonTapped = SwizzleInstanceMethod(
                calls, cls, "buttonTapped:forEvent:", reinterpret_cast<void *>(HookBtModButtonTapped));
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCC", "Hooked CCUIBluetoothModuleViewController");
            st.btModInstalled = true;
            installedAny = true;
        }
    }
    return installedAny;
}

} // namespace hm::probe::kits
#endif
