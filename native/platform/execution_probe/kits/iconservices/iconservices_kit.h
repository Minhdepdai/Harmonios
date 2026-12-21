#pragma once

#include "../common/kit_common.h"

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {

bool InstallIconServicesKit(GuestSceneCalls &calls);
bool InstallStaticIconCompositor(GuestSceneCalls &calls);
void ResetIconServicesKit();

} // namespace hm::probe::kits
#else
namespace hm::probe::kits {
inline bool InstallIconServicesKit(GuestSceneCalls &) { return false; }
inline bool InstallStaticIconCompositor(GuestSceneCalls &) { return false; }
inline void ResetIconServicesKit() {}
} // namespace hm::probe::kits
#endif
