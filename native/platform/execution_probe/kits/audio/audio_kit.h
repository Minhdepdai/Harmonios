#pragma once

#include "../common/kit_common.h"

namespace hm::probe::kits {

void ResetAudioKit();
int InstallAudioKit(GuestSceneCalls &calls);
void PumpAudioUnits();
void SetAudioOutputPaused(bool paused);

} // namespace hm::probe::kits
