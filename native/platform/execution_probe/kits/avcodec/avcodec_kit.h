#pragma once

#include <cstdint>

namespace hm::probe::kits {

void EnsureAvCodecKitLoaded();
bool IsHardwareVideoDecodeSupported(uint32_t fourcc);
bool IsAudioDecodeSupported(uint32_t fourcc);

} // namespace hm::probe::kits
