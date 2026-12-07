#pragma once

#include "../common/kit_common.h"

namespace hm::probe::kits {

void ResetAudioKit();
int InstallAudioKit(GuestSceneCalls &calls);

} // namespace hm::probe::kits
