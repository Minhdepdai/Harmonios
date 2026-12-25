#pragma once

#include "../common/kit_common.h"

namespace hm::probe::kits {

void ResetPhotosKit();
bool InstallPhotosKit(GuestSceneCalls &calls);
bool DispatchPhotosEvents(GuestSceneCalls &calls);

} // namespace hm::probe::kits

extern "C" {
size_t hm_photopicker_poll_request(uint64_t handle, char *outJson, size_t capacity);
bool hm_photopicker_post_result(uint64_t handle, uint64_t requestId, bool cancelled, const char *pathsJson);
size_t hm_photos_poll_save_request(uint64_t handle, char *outJson, size_t capacity);
bool hm_photos_post_save_result(uint64_t handle, uint64_t requestId, bool success, const char *assetUri, const char *errorMsg);
}
