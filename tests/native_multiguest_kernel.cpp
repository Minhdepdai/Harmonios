// Integration gate for two logical Darwin processes in one host PID.
// This exercises the real Rust syscall adapter + native TCP backend. It does
// not execute Mach-O/Apple code and is not full application acceptance.
#include "harmonios.h"
#include "guest_network.h"
#include "guest_files.h"
#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstring>
#include <iostream>
#include <mutex>
#include <string>
#include <sstream>
#include <thread>
#include <vector>
#include <arpa/inet.h>
#include <poll.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <unistd.h>

using Clock = std::chrono::steady_clock;
static void require(bool ok, const std::string &message) {
    if (!ok) { std::cerr << message << '\n'; std::exit(1); }
}
extern "C" void hm_guest_console(const void *, uint32_t, const uint8_t *, size_t) {}
#ifndef HM_CACHE_MEMORY_PROBE
extern "C" uint32_t hm_guest_copy_out(const void *, uint64_t, const uint8_t *, size_t) { return 14; }
#endif

struct Memory { std::array<uint8_t, 8192> bytes {}; };
static uint32_t copyIn(const void *context, uint64_t address, uint8_t *out, size_t size) {
    auto &memory = *static_cast<const Memory *>(context);
    if (address > memory.bytes.size() || size > memory.bytes.size() - address) return 14;
    std::memcpy(out, memory.bytes.data() + address, size); return 0;
}
static uint32_t copyOut(const void *context, uint64_t address, const uint8_t *in, size_t size) {
    auto &memory = *const_cast<Memory *>(static_cast<const Memory *>(context));
    if (address > memory.bytes.size() || size > memory.bytes.size() - address) return 14;
    std::memcpy(memory.bytes.data() + address, in, size); return 0;
}
static uint32_t denyOpen(const void *, int32_t, const uint8_t *, size_t, uint32_t, uint32_t, int32_t *) { return 78; }
static uint32_t now(const void *, uint32_t, uint64_t *out) {
    *out = std::chrono::duration_cast<std::chrono::nanoseconds>(Clock::now().time_since_epoch()).count();
    return 0;
}
static uint32_t socketCreate(const void *context, uint32_t family, uint32_t type,
                             uint32_t protocol, int32_t *fd) {
    auto error = hm_guest_net_socket_create(context, family, type, protocol, fd);
    if (!error) {
        timeval timeout {3, 0};
        require(setsockopt(*fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, sizeof(timeout)) == 0, "receive timeout");
        require(setsockopt(*fd, SOL_SOCKET, SO_SNDTIMEO, &timeout, sizeof(timeout)) == 0, "send timeout");
    }
    return error;
}
static uint64_t trap(HmProcess *process, int64_t number, std::initializer_list<uint64_t> args = {}) {
    HmDarwinTrap frame {}; frame.number = number;
    std::copy(args.begin(), args.end(), frame.arguments);
    require(hm_darwin_dispatch(process, &frame) == 0, "unhandled syscall " + std::to_string(number));
    require(!(frame.nzcv & (1ULL << 29)), "Darwin errno=" + std::to_string(frame.result[0]) + " syscall=" + std::to_string(number));
    return frame.result[0];
}

template<class T> static T readAt(const Memory &memory, size_t at) {
    T value; std::memcpy(&value, memory.bytes.data() + at, sizeof(value)); return value;
}
template<class T> static void writeAt(Memory &memory, size_t at, T value) {
    std::memcpy(memory.bytes.data() + at, &value, sizeof(value));
}
struct Metrics {
    std::array<std::atomic<uint64_t>, 4> exchanges {}, ticks {};
    std::atomic<uint64_t> guestFd {0}, queueFd {0};
};
struct Shared {
    std::atomic<int> phase {-1};
    std::atomic<bool> finish {false};
    std::mutex mutex;
    std::condition_variable ready;
    unsigned started = 0;
    std::array<Metrics, 2> metrics;
};

static void guest(unsigned id, uint16_t port, Shared &shared) {
    Memory memory;
    HmProcess *process = hm_process_create(100 + id, 1, 200 + id);
    require(process, "create logical process");
    hm_process_set_vm_protect(process, nullptr, &memory);
    hm_process_set_memory(process, copyIn, copyOut, 0);
    hm_process_set_clock(process, now);
    hm_process_set_files(process, denyOpen, hm_guest_close, hm_guest_duplicate);
    hm_process_set_network(process, socketCreate, hm_guest_net_connect, hm_guest_net_send,
        hm_guest_net_receive, hm_guest_net_shutdown, hm_guest_net_fcntl);
    hm_process_set_network_readiness(process, hm_guest_net_socket_error, hm_guest_net_poll);
    require(hm_process_attach_thread(process, 200 + id, 0x700000 + id * 0x1000) != 0, "attach logical guest thread");
    require(trap(process, 20) == 100 + id, "guest PID identity");
    const auto fd = trap(process, 97, {2, 1, 0});
    shared.metrics[id].guestFd.store(fd);
    memory.bytes[0x100] = 16; memory.bytes[0x101] = 2;
    memory.bytes[0x102] = port >> 8; memory.bytes[0x103] = port & 255;
    memory.bytes[0x104] = 127; memory.bytes[0x107] = 1;
    trap(process, 98, {fd, 0x100, 16});
    const auto queue = trap(process, 362);
    shared.metrics[id].queueFd.store(queue);
    // Identical virtual address, timer ident, and queue name across processes.
    // Different udata values must return to the correct logical process.
    writeAt<uint64_t>(memory, 0x200, 42);
    writeAt<int16_t>(memory, 0x208, -7); // EVFILT_TIMER
    writeAt<uint16_t>(memory, 0x20a, 1); // EV_ADD
    writeAt<int64_t>(memory, 0x210, 5); // milliseconds
    writeAt<uint64_t>(memory, 0x218, 0xa000 + id);
    trap(process, 363, {queue, 0x200, 1, 0, 0, 0, 0});
    { std::lock_guard<std::mutex> lock(shared.mutex); ++shared.started; }
    shared.ready.notify_one();
    uint64_t sequence = 0, lastClock = 0;
    for (;;) {
        const int phase = shared.phase.load();
        if (shared.finish.load() || (id == 0 && phase == 3)) break;
        if (phase < 0) { std::this_thread::yield(); continue; }
        require(hm_process_tsd_base(process) == 0x700000 + id * 0x1000, "cross-guest TLS owner");
        const auto time = trap(process, -3);
        require(time >= lastClock, "guest monotonic clock moved backwards"); lastClock = time;
        writeAt<uint64_t>(memory, 0x800, 0xabc000 + id);
        writeAt<uint64_t>(memory, 0x808, ++sequence);
        writeAt<uint64_t>(memory, 0x810, ~sequence);
        size_t sent = 0, received = 0;
        while (sent < 24) {
            const auto count = trap(process, 4, {fd, 0x800 + sent, 24 - sent});
            require(count > 0 && count <= 24 - sent, "write progress"); sent += count;
        }
        while (received < 24) {
            const auto count = trap(process, 3, {fd, 0x900 + received, 24 - received});
            require(count > 0 && count <= 24 - received, "read progress"); received += count;
        }
        require(std::memcmp(memory.bytes.data() + 0x800, memory.bytes.data() + 0x900, 24) == 0,
            "cross-guest TCP payload or memory contamination");
        shared.metrics[id].exchanges[phase].fetch_add(1);
        const auto events = trap(process, 363, {queue, 0, 0, 0x300, 1, 0x400});
        if (events) {
            require(events == 1 && readAt<uint64_t>(memory, 0x300) == 42 &&
                readAt<int16_t>(memory, 0x308) == -7 && readAt<uint64_t>(memory, 0x318) == 0xa000 + id,
                "cross-guest timer event");
            shared.metrics[id].ticks[phase].fetch_add(readAt<int64_t>(memory, 0x310));
        }
        std::this_thread::sleep_for(std::chrono::milliseconds(2));
    }
    hm_process_stop_threads(process);
    trap(process, 6, {queue}); trap(process, 6, {fd});
    hm_process_detach_thread(process);
    hm_process_destroy(process);
}

std::string RunMultiGuestKernelProbe() {
    std::ostringstream report;
    int listener = socket(AF_INET, SOCK_STREAM, 0);
    require(listener >= 0, "listener socket");
    sockaddr_in address {}; address.sin_family = AF_INET; address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    require(bind(listener, reinterpret_cast<sockaddr *>(&address), sizeof(address)) == 0 && listen(listener, 2) == 0, "listener bind/listen");
    socklen_t size = sizeof(address);
    require(getsockname(listener, reinterpret_cast<sockaddr *>(&address), &size) == 0, "listener port");
    std::array<uint64_t, 2> serverBytes {};
    std::thread server([&] {
        std::vector<std::thread> clients;
        for (unsigned id = 0; id < 2; ++id) {
            pollfd pending {listener, POLLIN, 0};
            require(poll(&pending, 1, 5000) == 1, "accept deadline");
            int peer = accept(listener, nullptr, nullptr); require(peer >= 0, "accept");
            clients.emplace_back([&, id, peer] {
                uint8_t bytes[97];
                while (true) {
                    auto n = recv(peer, bytes, sizeof(bytes), 0);
                    require(n >= 0, "server receive"); if (!n) break;
                    serverBytes[id] += n;
                    size_t offset = 0;
                    while (offset < static_cast<size_t>(n)) {
                        auto count = send(peer, bytes + offset, n - offset, 0);
                        require(count > 0, "server echo"); offset += count;
                    }
                }
                close(peer);
            });
        }
        for (auto &client : clients) client.join();
    });
    Shared shared;
    std::thread a(guest, 0, ntohs(address.sin_port), std::ref(shared));
    std::thread b(guest, 1, ntohs(address.sin_port), std::ref(shared));
    { std::unique_lock<std::mutex> lock(shared.mutex);
      require(shared.ready.wait_for(lock, std::chrono::seconds(5), [&] { return shared.started == 2; }), "guest startup deadline"); }
    // Foreground selection is a supervisor label, not a simulated ArkUI test.
    for (int phase = 0; phase < 4; ++phase) {
        shared.phase.store(phase);
        std::this_thread::sleep_for(std::chrono::milliseconds(250));
    }
    shared.finish.store(true); a.join(); b.join(); server.join(); close(listener);
    require(shared.metrics[0].guestFd == 3 && shared.metrics[1].guestFd == 3, "independent FD 3 namespaces");
    require(shared.metrics[0].queueFd == shared.metrics[1].queueFd, "independent kqueue names");
    uint64_t totalBytes = 0;
    report << "{\"hostPid\":" << getpid() << ",\"layer\":\"darwin-kernel-and-native-network\",\"fullGuestAcceptance\":false,\"phases\":[";
    for (int phase = 0; phase < 4; ++phase) {
        if (phase) report << ',';
        report << "{\"phase\":" << phase << ",\"guests\":[";
        for (unsigned id = 0; id < 2; ++id) {
            const auto exchanges = shared.metrics[id].exchanges[phase].load();
            const auto ticks = shared.metrics[id].ticks[phase].load();
            if (phase < 3 || id == 1) require(exchanges >= 10 && ticks >= 10, "guest stopped progressing in phase " + std::to_string(phase));
            totalBytes += exchanges * 24;
            if (id) report << ',';
            report << "{\"guest\":" << id << ",\"exchanges\":" << exchanges << ",\"timerTicks\":" << ticks << '}';
        }
        report << "]}";
    }
    require(serverBytes[0] + serverBytes[1] == totalBytes, "independent server byte count");
    report << "],\"serverBytes\":" << totalBytes << ",\"passed\":true}";
    return report.str();
}

#ifndef HM_MULTIGUEST_NAPI
int main() { std::cout << RunMultiGuestKernelProbe() << std::endl; }
#endif
