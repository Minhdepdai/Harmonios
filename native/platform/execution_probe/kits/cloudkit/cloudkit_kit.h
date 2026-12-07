#pragma once

#include "../common/kit_common.h"

namespace hm::probe::kits {

void ResetCloudKitAndCoreData();
int InstallCloudKitAndCoreData(GuestSceneCalls &calls);

} // namespace hm::probe::kits
