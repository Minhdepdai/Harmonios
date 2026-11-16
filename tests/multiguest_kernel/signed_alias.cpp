#include "signed_probe_mapping.h"
#include <unistd.h>
#include <sstream>
static SignedProbeView aliases[2];
std::string RunSignedAliasProbe() {
    const auto error = MapSignedProbe("libhm_guest_alias_fixture.so", "hm_alias_counter_add", aliases);
    if (!error.empty()) return error;
    using Add = uint64_t (*)(uint64_t);
    auto original = reinterpret_cast<Add>(aliases[0].originalEntry);
    auto a = reinterpret_cast<Add>(aliases[0].entry);
    auto b = reinterpret_cast<Add>(aliases[1].entry);
    const auto old = original(0);
    const auto a1 = a(10), b1 = b(100), a2 = a(1), b2 = b(2), unchanged = original(0);
    const bool passed = a1 == 17 && b1 == 107 && a2 == 18 && b2 == 109 && old == unchanged;
    std::ostringstream result;
    result << "{\"passed\":" << (passed ? "true" : "false")
        << ",\"sameSignedFile\":true,\"privateDataIndependent\":" << (passed ? "true" : "false")
        << ",\"pageBytes\":" << sysconf(_SC_PAGESIZE) << ",\"spanBytes\":" << aliases[0].size
        << ",\"functionOffset\":" << (reinterpret_cast<uintptr_t>(aliases[0].entry) - reinterpret_cast<uintptr_t>(aliases[0].base)) << ",\"aliasBases\":["
        << reinterpret_cast<uintptr_t>(aliases[0].base) << ',' << reinterpret_cast<uintptr_t>(aliases[1].base)
        << "],\"counterA\":" << a2 << ",\"counterB\":" << b2
        << ",\"appleCacheValidated\":false,\"physicalSharingMeasured\":false}";
    return result.str();
}
