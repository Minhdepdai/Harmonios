#include "bluetooth_kit.h"
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {
PerGuestState<bool> gInstalled;
int64_t HookCBStateUnsupported(void *, void *) { GuestX18Guard guard; return 2; }
}
void ResetBluetoothKit() { gInstalled.eraseCurrent(); }
bool InstallBluetoothKit(GuestSceneCalls &calls)
{
    if (gInstalled.current()) return false;
    void *cls = calls.getClass("CBCentralManager");
    if (!cls) return false;
    SwizzleInstanceMethod(calls, cls, "state", reinterpret_cast<void *>(HookCBStateUnsupported));
    SwizzleInstanceMethod(calls, cls, "stopScan", reinterpret_cast<void *>(HookNoopVoid));
    gInstalled.current() = true;
    return true;
}
}
#endif
