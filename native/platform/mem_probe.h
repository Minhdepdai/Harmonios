#pragma once

#include <string>

namespace hm {

// Run the on-device HarmonyOS Native Memory Probe inside the Harmonios app
// process. Writes a full structured report to `reportPath` and logs all key
// results via hilog (tag: HarmoniosMemProbe).
// Returns true if all integrity and syscall checks passed.
bool RunNativeMemoryProbe(const std::string &workDir,
                          const std::string &reportPath,
                          size_t regionMb = 64);

} // namespace hm
