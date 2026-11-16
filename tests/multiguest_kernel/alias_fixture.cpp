#include <cstdint>
// File-backed initialized private data; the function uses PC-relative access.
// No host calls, TLS, constructors, PAC or Apple runtime are exercised here.
static uint64_t counter = 7;
extern "C" __attribute__((visibility("default"))) uint64_t hm_alias_counter_add(uint64_t amount) {
    counter += amount;
    return counter;
}
