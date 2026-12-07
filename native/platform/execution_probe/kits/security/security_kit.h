#pragma once

#include "../../scene.h"

namespace hm::probe::kits {

void ResetSecurityKit();
bool InstallSecurityKit(GuestSceneCalls &calls);

} // namespace hm::probe::kits
