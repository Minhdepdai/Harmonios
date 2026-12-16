#include "kit_bridges.h"
#include "session_state.h"

#include "kits/audio/audio_kit.h"
#include "kits/avcodec/avcodec_kit.h"
#include "kits/bluetooth/bluetooth_kit.h"
#include "kits/control_center/control_center_kit.h"
#include "kits/cloudkit/cloudkit_kit.h"
#include "kits/document_picker/document_picker_kit.h"
#include "kits/drag/drag_kit.h"
#include "kits/foundation/foundation_kit.h"
#include "kits/haptics/haptics_kit.h"
#include "kits/iconservices/iconservices_kit.h"
#include "kits/localauth/localauth_kit.h"
#include "kits/location/location_kit.h"
#include "kits/logging/logging_kit.h"
#include "kits/motion/motion_kit.h"
#include "kits/network/dns_kit.h"
#include "kits/network/urlsession_kit.h"
#include "kits/notifications/notifications_kit.h"
#include "kits/opengles/opengles_kit.h"
#include "kits/photos/photos_kit.h"
#include "kits/security/security_kit.h"
#include "kits/share/share_kit.h"
#include "kits/storekit/storekit_kit.h"

#include <mutex>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe {
namespace {

std::mutex gKitCoordinatorMutex;

} // namespace

void CleanupSessionKitBridges()
{
    std::lock_guard<std::mutex> lock(gKitCoordinatorMutex);
    kits::ResetHapticsKit();
    kits::ResetIconServicesKit();
    kits::ResetAudioKit();
    kits::ResetNotificationsKit();
    kits::ResetLocationKit();
    kits::ResetMotionKit();
    kits::ResetCloudKitAndCoreData();
    kits::ResetPhotosKit();
    kits::ResetLocalAuthKit();
    kits::ResetStoreKit();
    kits::ResetBluetoothKit();
    kits::ResetControlCenterKit();
    kits::ResetFoundationKit();
    kits::ResetOpenGLESKit();
    kits::ResetLoggingKit();
    kits::ResetDocumentPickerKit();
    kits::ResetDragKit();
    kits::ResetShareKit();
    kits::ResetDnsKit();
    kits::ResetUrlSessionKit();
    kits::ResetSecurityKit();
}

void EnsureKitBridgesInstalled(GuestSceneCalls &calls)
{
    if (!hm_guest_pac_is_stripped()) return;
    std::lock_guard<std::mutex> lock(gKitCoordinatorMutex);

    kits::EnsureAvCodecKitLoaded();

    int installedNow = 0;
    installedNow += kits::InstallFoundationKit(calls);
    installedNow += kits::InstallHapticsKit(calls) ? 1 : 0;
    installedNow += kits::InstallIconServicesKit(calls) ? 1 : 0;
    installedNow += kits::InstallAudioKit(calls);
    installedNow += kits::InstallNotificationsKit(calls) ? 1 : 0;
    installedNow += kits::InstallLocationKit(calls) ? 1 : 0;
    installedNow += kits::InstallMotionKit(calls) ? 1 : 0;
    installedNow += kits::InstallCloudKitAndCoreData(calls);
    installedNow += kits::InstallPhotosKit(calls) ? 1 : 0;
    installedNow += kits::InstallLocalAuthKit(calls) ? 1 : 0;
    installedNow += kits::InstallStoreKit(calls) ? 1 : 0;
    installedNow += kits::InstallBluetoothKit(calls) ? 1 : 0;
    installedNow += kits::InstallControlCenterKit(calls) ? 1 : 0;
    installedNow += kits::InstallOpenGLESKit(calls) ? 1 : 0;
    installedNow += kits::InstallLoggingKit(calls) ? 1 : 0;
    installedNow += kits::InstallDocumentPickerKit(calls) ? 1 : 0;
    installedNow += kits::InstallDragKit(calls) ? 1 : 0;
    installedNow += kits::InstallShareKit(calls) ? 1 : 0;
    installedNow += kits::InstallDnsKit(calls) ? 1 : 0;
    installedNow += kits::InstallUrlSessionKit(calls) ? 1 : 0;
    installedNow += kits::InstallSecurityKit(calls) ? 1 : 0;

    if (installedNow > 0) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosKits",
            "Installed %{public}d modular Kit bridges", installedNow);
    }
}

void EnsureHeadlessWidgetKitBridgesInstalled(GuestSceneCalls &calls)
{
    if (!hm_guest_pac_is_stripped()) return;
    std::lock_guard<std::mutex> lock(gKitCoordinatorMutex);

    int installedNow = 0;
    installedNow += kits::InstallFoundationKit(calls);
    installedNow += kits::InstallLocationKit(calls) ? 1 : 0;
    installedNow += kits::InstallCloudKitAndCoreData(calls);
    installedNow += kits::InstallLoggingKit(calls) ? 1 : 0;
    installedNow += kits::InstallDnsKit(calls) ? 1 : 0;
    installedNow += kits::InstallUrlSessionKit(calls) ? 1 : 0;
    installedNow += kits::InstallSecurityKit(calls) ? 1 : 0;

    if (installedNow > 0) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosKits",
            "Installed %{public}d headless WidgetKit .appex bridges", installedNow);
    }
}

} // namespace hm::probe
#else
namespace hm::probe {
void EnsureKitBridgesInstalled(GuestSceneCalls &) {}
void EnsureHeadlessWidgetKitBridgesInstalled(GuestSceneCalls &) {}
void CleanupSessionKitBridges() {}
} // namespace hm::probe
#endif
