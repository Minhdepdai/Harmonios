#include "bluetooth_kit.h"
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
extern "C" uint32_t hm_iokit_get_bluetooth_state();
namespace hm::probe::kits {
namespace {
PerGuestState<bool> gInstalled;
int64_t HookCBState(void *, void *) {
    GuestX18Guard guard;
    const uint32_t st = hm_iokit_get_bluetooth_state();
    // CBManagerState: 0=Unknown..5=PoweredOn; fall back to 4 (PoweredOff) if uninitialized.
    return (st >= 1 && st <= 5) ? static_cast<int64_t>(st) : 4;
}
}
void ResetBluetoothKit() { gInstalled.eraseCurrent(); }
bool InstallBluetoothKit(GuestSceneCalls &calls)
{
    if (gInstalled.current()) return false;
    void *cls = calls.getClass("CBCentralManager");
    if (!cls) return false;
    SwizzleInstanceMethod(calls, cls, "state", reinterpret_cast<void *>(HookCBState));
    SwizzleInstanceMethod(calls, cls, "stopScan", reinterpret_cast<void *>(HookNoopVoid));
    gInstalled.current() = true;
    return true;
}
}
#endif
