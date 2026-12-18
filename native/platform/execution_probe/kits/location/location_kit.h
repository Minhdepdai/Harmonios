#pragma once

#include "../common/kit_common.h"

namespace hm::probe::kits {

void ResetLocationKit();
bool InstallLocationKit(GuestSceneCalls &calls);

} // namespace hm::probe::kits

extern "C" {
void hm_ios_simulator_set_host_location(
    double latitude,
    double longitude,
    double altitude,
    double accuracy,
    double speed,
    double course,
    int64_t timestampMs,
    const char *city,
    const char *state,
    const char *country,
    const char *countryCode,
    const char *subLocality,
    const char *street,
    const char *postalCode);
}
