#pragma once

#include "../common/kit_common.h"

namespace hm::probe::kits {

void ResetLocationKit();
bool InstallLocationKit(GuestSceneCalls &calls);

} // namespace hm::probe::kits
