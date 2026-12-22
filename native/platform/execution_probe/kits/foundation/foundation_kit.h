#pragma once

#include "../common/kit_common.h"

namespace hm::probe::kits {

void ResetFoundationKit();
int InstallFoundationKit(GuestSceneCalls &calls);
bool InstallAppTrackingKit(GuestSceneCalls &calls);
bool InstallTelephonyKit(GuestSceneCalls &calls);
bool DispatchFoundationEvents(GuestSceneCalls &calls);

} // namespace hm::probe::kits
