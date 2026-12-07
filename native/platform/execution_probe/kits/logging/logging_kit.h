#pragma once

#include "../common/kit_common.h"

namespace hm::probe::kits {

void ResetLoggingKit();
bool InstallLoggingKit(GuestSceneCalls &calls);

} // namespace hm::probe::kits
