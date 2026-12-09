#pragma once
#include "../common/kit_common.h"
#include <cstdint>

namespace hm::probe::kits {
void ResetOpenGLESKit();
bool InstallOpenGLESKit(GuestSceneCalls &calls);
bool IsOpenGLESActive();
bool IsOpenGLESDirectPresenting();
}

extern "C" {
bool hm_gles_attach_surface(uint64_t handle, const char *surfaceId, uint32_t width, uint32_t height);
bool hm_gles_attach_native_window(uint64_t handle, void *nativeWindow, uint32_t width, uint32_t height);
void hm_gles_detach_surface(uint64_t handle);
}
