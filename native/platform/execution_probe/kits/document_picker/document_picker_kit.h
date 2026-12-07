#pragma once

#include "../common/kit_common.h"

namespace hm::probe::kits {

void ResetDocumentPickerKit();
bool InstallDocumentPickerKit(GuestSceneCalls &calls);
void DispatchDocumentPickerEvents(GuestSceneCalls &calls);

} // namespace hm::probe::kits

extern "C" {
size_t hm_docpicker_poll_request(uint64_t handle, char *outJson, size_t capacity);
bool hm_docpicker_post_result(uint64_t handle, uint64_t requestId, bool cancelled, const char *pathsJson);
}
