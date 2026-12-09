#pragma once

#include "../common/kit_common.h"

namespace hm::probe::kits {

void ResetAudioKit();
int InstallAudioKit(GuestSceneCalls &calls);
void PumpAudioUnits();

} // namespace hm::probe::kits
