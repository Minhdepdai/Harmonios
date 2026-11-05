#include "network_probe.h"

#include <algorithm>
#include <cerrno>
#include <chrono>
#include <cstring>
#include <fcntl.h>
#include <arpa/inet.h>
#include <netinet/in.h>
#include <poll.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <unistd.h>

#if defined(__OHOS__)
#include <hilog/log.h>
#else
#include <cstdio>
#endif

namespace {
#ifndef MSG_NOSIGNAL
constexpr int MSG_NOSIGNAL = 0;
#endif

void NetworkLog(const char *stage, int error, size_t count, const std::string &detail)
{
#if defined(__OHOS__)
    OH_LOG_Print(LOG_APP, error ? LOG_ERROR : LOG_INFO, 0x484d, "HarmoniosNet",
        "stage=%{public}s host_errno=%{public}d count=%{public}zu %{public}s",
        stage, error, count, detail.c_str());
#else
    std::fprintf(stderr, "HarmoniosNet stage=%s host_errno=%d count=%zu %s\n",
        stage, error, count, detail.c_str());
#endif
}

struct DescriptorGuard {
    int descriptor = -1;
    ~DescriptorGuard()
    {
        if (descriptor >= 0) close(descriptor);
    }
};

HmNetworkProbeResult Failure(HmNetworkProbeResult result, const char *stage,
    int error, const std::string &detail)
{
    result.success = false;
    result.stage = stage;
    result.error = error;
    result.detail = detail;
    NetworkLog(stage, error, result.sent + result.received, detail);
    return result;
}

HmNetworkProbeResult HostFailure(HmNetworkProbeResult result, const char *stage, int error)
{
    // Capture errno at the call site; strerror must not be able to change the
    // value before it is recorded in the probe result.
    return Failure(result, stage, error, std::strerror(error));
}

int RemainingMilliseconds(const std::chrono::steady_clock::time_point &deadline)
{
    const auto remaining = std::chrono::duration_cast<std::chrono::milliseconds>(
        deadline - std::chrono::steady_clock::now()).count();
    return static_cast<int>(std::clamp<int64_t>(remaining, 0, 5000));
}
}

HmNetworkProbeResult hm_run_network_probe(const std::string &address,
    uint32_t port, const std::string &payload)
{
    HmNetworkProbeResult result;
    if (port == 0 || port > 65535) {
        return Failure(result, "address", 0, "port must be in 1...65535");
    }
    in_addr parsed {};
    const int parsedStatus = inet_pton(AF_INET, address.c_str(), &parsed);
    if (parsedStatus != 1) {
        return Failure(result, "address", parsedStatus < 0 ? errno : 0,
            "expected a numeric IPv4 address");
    }
    NetworkLog("address", 0, 0, address + ":" + std::to_string(port));

    DescriptorGuard guard;
    guard.descriptor = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (guard.descriptor < 0) {
        return HostFailure(result, "socket", errno);
    }
    NetworkLog("socket", 0, 0, "fd=" + std::to_string(guard.descriptor));
#if !defined(MSG_NOSIGNAL) && defined(SO_NOSIGPIPE)
    const int noSignal = 1;
    if (setsockopt(guard.descriptor, SOL_SOCKET, SO_NOSIGPIPE,
        &noSignal, sizeof(noSignal)) != 0) {
        return HostFailure(result, "socket", errno);
    }
#endif

    const int originalFlags = fcntl(guard.descriptor, F_GETFL);
    if (originalFlags < 0 || fcntl(guard.descriptor, F_SETFL,
        originalFlags | O_NONBLOCK) < 0) {
        return HostFailure(result, "connect", errno);
    }
    sockaddr_in destination {};
    destination.sin_family = AF_INET;
    destination.sin_port = htons(static_cast<uint16_t>(port));
    destination.sin_addr = parsed;

    int connected = 0;
    do {
        connected = connect(guard.descriptor,
            reinterpret_cast<const sockaddr *>(&destination), sizeof(destination));
    } while (connected != 0 && errno == EINTR);
    // A nonblocking connect interrupted after establishment can report EISCONN
    // when the probe retries it. Treat that real host state as connected.
    if (connected != 0 && errno == EISCONN) connected = 0;
    if (connected != 0 && errno != EINPROGRESS && errno != EALREADY) {
        return HostFailure(result, "connect", errno);
    }
    if (connected != 0) {
        const auto deadline = std::chrono::steady_clock::now() + std::chrono::seconds(5);
        for (;;) {
            pollfd waiting {guard.descriptor, POLLOUT, 0};
            const int polled = poll(&waiting, 1, RemainingMilliseconds(deadline));
            if (polled > 0) break;
            if (polled == 0) {
                return Failure(result, "connect", ETIMEDOUT, "connect timed out after 5 seconds");
            }
            if (errno != EINTR) return HostFailure(result, "connect", errno);
            if (RemainingMilliseconds(deadline) == 0) {
                return Failure(result, "connect", ETIMEDOUT, "connect timed out after EINTR retries");
            }
        }
        int socketError = 0;
        socklen_t errorSize = sizeof(socketError);
        if (getsockopt(guard.descriptor, SOL_SOCKET, SO_ERROR,
            &socketError, &errorSize) != 0) {
            return HostFailure(result, "connect", errno);
        }
        if (socketError != 0) {
            return HostFailure(result, "connect", socketError);
        }
    }
    if (fcntl(guard.descriptor, F_SETFL, originalFlags) < 0) {
        return HostFailure(result, "connect", errno);
    }
    const timeval timeout {5, 0};
    if (setsockopt(guard.descriptor, SOL_SOCKET, SO_SNDTIMEO,
        &timeout, sizeof(timeout)) != 0 ||
        setsockopt(guard.descriptor, SOL_SOCKET, SO_RCVTIMEO,
        &timeout, sizeof(timeout)) != 0) {
        return HostFailure(result, "connect", errno);
    }
    NetworkLog("connect", 0, 0, "connected with 5-second I/O timeouts");

    while (result.sent < payload.size()) {
        const ssize_t count = send(guard.descriptor, payload.data() + result.sent,
            payload.size() - result.sent, MSG_NOSIGNAL);
        if (count < 0) {
            if (errno == EINTR) continue;
            return HostFailure(result, "send", errno);
        }
        if (count == 0) {
            return Failure(result, "send", 0, "send returned zero before the payload was complete");
        }
        result.sent += static_cast<size_t>(count);
        NetworkLog("send", 0, result.sent, "partial-send progress");
    }
    NetworkLog("send", 0, result.sent, "payload fully sent");

    while (result.received < payload.size()) {
        // A small receive window deliberately exercises partial echo reads.
        uint8_t buffer[7];
        const size_t remaining = payload.size() - result.received;
        const ssize_t count = recv(guard.descriptor, buffer,
            std::min(remaining, sizeof(buffer)), 0);
        if (count < 0) {
            if (errno == EINTR) continue;
            return HostFailure(result, "receive", errno);
        }
        if (count == 0) {
            return Failure(result, "receive", 0, "unexpected EOF before the complete echo arrived");
        }
        if (std::memcmp(buffer, payload.data() + result.received,
            static_cast<size_t>(count)) != 0) {
            return Failure(result, "receive", 0, "echo payload mismatch");
        }
        result.received += static_cast<size_t>(count);
        NetworkLog("receive", 0, result.received, "partial-receive progress");
    }
    NetworkLog("receive", 0, result.received, "echo payload matched");

    const int descriptor = guard.descriptor;
    guard.descriptor = -1;
    if (close(descriptor) != 0) {
        return HostFailure(result, "close", errno);
    }
    NetworkLog("close", 0, 0, "descriptor closed");
    result.success = true;
    result.stage = "passed";
    result.error = 0;
    result.detail = "TCP echo payload matched";
    NetworkLog("passed", 0, result.received, result.detail);
    return result;
}
