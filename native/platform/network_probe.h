#pragma once

#include <cstddef>
#include <string>

struct HmNetworkProbeResult {
    bool success = false;
    std::string stage = "not-started";
    int error = 0; // Raw host errno; zero means no libc errno was available.
    size_t sent = 0;
    size_t received = 0;
    std::string detail;
};

// Runs a real numeric-IPv4 TCP echo exchange on the caller's thread. The N-API
// adapter invokes this only from async work, never from the ArkUI main thread.
HmNetworkProbeResult hm_run_network_probe(const std::string &address,
    uint32_t port, const std::string &payload);
