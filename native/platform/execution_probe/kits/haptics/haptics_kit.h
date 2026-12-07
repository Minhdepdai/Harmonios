#pragma once

#include "../common/kit_common.h"

namespace hm::probe::kits {

void ResetHapticsKit();
bool InstallHapticsKit(GuestSceneCalls &calls);

} // namespace hm::probe::kits
