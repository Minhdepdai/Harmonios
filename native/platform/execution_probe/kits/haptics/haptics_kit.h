#pragma once

#include "../common/kit_common.h"

namespace hm::probe::kits {

void ResetHapticsKit();
bool InstallHapticsKit(GuestSceneCalls &calls);

} // namespace hm::probe::kits

#if defined(__ANDROID__)
extern "C" int32_t hm_haptics_poll_duration_ms();
#endif
