#pragma once

#include "../common/kit_common.h"

namespace hm::probe::kits {

void ResetNotificationsKit();
bool InstallNotificationsKit(GuestSceneCalls &calls);

} // namespace hm::probe::kits
