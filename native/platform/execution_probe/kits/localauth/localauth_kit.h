#pragma once
#include "../common/kit_common.h"
namespace hm::probe::kits {
void ResetLocalAuthKit();
bool InstallLocalAuthKit(GuestSceneCalls &calls);
}
