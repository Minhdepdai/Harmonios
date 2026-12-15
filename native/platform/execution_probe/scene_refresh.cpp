// Minimal VPM scene observer for Harmonios.
// With `CA_DISABLE_COMPUTE_BLUR=1`, `CA_DISABLE_BACKDROP_COMPUTE=1`, `RB_DISABLE_GPU=1`,
// and `metal2vulkan` in-place attachment reads, Core Animation renders native iOS blur,
// Liquid Glass, widgets, and SwiftUI apps directly on Vulkan without hijacking layers.

#include "internal.h"
#include "scene.h"

namespace hm::probe {

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
void InstallVpmGlassAndCornerObserver() {}
#endif

void StopPresentWorker(GuestSessionState &) {}
bool GuestSceneCalls::RefreshEstablishedWindow() { return false; }
bool PrepareGuestImageLayer(GuestSceneCalls &, void *) { return false; }
bool RememberPreparedGuestImage(GuestSceneCalls &, void *, void *) { return false; }

} // namespace hm::probe
