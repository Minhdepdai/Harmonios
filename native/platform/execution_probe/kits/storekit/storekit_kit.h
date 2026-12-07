#pragma once
#include "../common/kit_common.h"
namespace hm::probe::kits {
void ResetStoreKit();
bool InstallStoreKit(GuestSceneCalls &calls);
}
