#pragma once

#include "../common/kit_common.h"
#include <cstddef>
#include <cstdint>

namespace hm::probe::kits {

void ResetUrlSessionKit();
bool InstallUrlSessionKit(GuestSceneCalls &calls);
bool DispatchUrlSessionEvents(GuestSceneCalls &calls);

} // namespace hm::probe::kits

extern "C" {
size_t hm_urlsession_poll_requests(uint64_t handle, char *outJson, size_t capacity);
bool hm_urlsession_post_response(
    uint64_t handle,
    uint64_t requestId,
    int32_t statusCode,
    const char *headersJson,
    const uint8_t *body,
    size_t bodyLen,
    int32_t errorCode,
    const char *errorMsg);
}
