#pragma once

namespace hm::probe {

struct GuestSceneCalls;

void PrewarmJsvmHostRuntime();
void EnsureJsvmBridgeInstalled(GuestSceneCalls &calls);

} // namespace hm::probe
