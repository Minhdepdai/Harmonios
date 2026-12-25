#pragma once

#include <cstdint>

namespace hm::probe {
struct GuestSceneCalls;
}

namespace hm::probe::kits {

void EnsureAvCodecKitLoaded();
void ResetAvCodecKit();
bool InstallAvCodecKit(GuestSceneCalls &calls);
bool IsHardwareVideoDecodeSupported(uint32_t fourcc);
bool IsAudioDecodeSupported(uint32_t fourcc);

} // namespace hm::probe::kits
