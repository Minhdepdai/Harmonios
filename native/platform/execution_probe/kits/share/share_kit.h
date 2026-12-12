#pragma once

#include "../common/kit_common.h"

namespace hm::probe::kits {

void ResetShareKit();
bool InstallShareKit(GuestSceneCalls &calls);
void DispatchShareEvents(GuestSceneCalls &calls);

} // namespace hm::probe::kits

extern "C" {
size_t hm_share_poll_request(uint64_t handle, char *outJson, size_t capacity);
bool hm_share_post_result(uint64_t handle, uint64_t requestId, bool completed);
bool hm_share_post_open_url(uint64_t handle, const char *url);
bool hm_share_poll_outbound_url(uint64_t handle, char *outUrl, size_t urlCap, char *outBundleId, size_t bidCap);
}
