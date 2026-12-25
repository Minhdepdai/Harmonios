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

// In-app browser / OAuth sheet bridge (SFSafariViewController, ASWebAuthenticationSession)
size_t hm_websheet_poll_request(uint64_t handle, char *outJson, size_t capacity);
bool hm_websheet_post_result(uint64_t handle, uint64_t requestId, bool cancelled, const char *callbackUrl);

// HarmonyOS runtime permission bridge (camera, microphone, photos, location, bluetooth)
uint64_t hm_permission_request(uint64_t handle, const char *permissionKey);
size_t hm_permission_poll(uint64_t handle, char *outJson, size_t capacity);
bool hm_permission_post_result(uint64_t handle, uint64_t requestId, bool granted, int32_t status);
int32_t hm_permission_get_cached_status(uint64_t handle, const char *permissionKey);

// HarmonyOS system pasteboard <-> UIPasteboard bridge
bool hm_pasteboard_set_text(const char *text, bool fromHost);
size_t hm_pasteboard_get_text(char *outBuf, size_t capacity, uint64_t *outGuestSeq);
}
