#include "internal.h"

namespace hm::probe {
void AuditXpcServiceNames(const HmDarwinTrap &frame, bool dispatched)
{
    if (frame.number != -47 || !(frame.arguments[1] & 1)) return;
    const auto *request = inspectingUiSnapshot ? uiSnapshot.machSendRequest : machSendRequest;
    const auto size = inspectingUiSnapshot ? uiSnapshot.machSendRequestSize : machSendRequestSize;
    auto word = [&](size_t offset) {
        uint32_t value = 0;
        if (offset <= size && size - offset >= sizeof(value))
            std::memcpy(&value, request + offset, sizeof(value));
        return value;
    };
    size_t payload = 24;
    for (; payload + 12 <= size; payload += 4)
        if (word(payload) == 0x40585043 && word(payload + 4) == 5 &&
                word(payload + 8) == 0xf000) break;
    if (payload + 12 > size) return;
    if (memmem(request, size, "rbs_selector", 12)) {
        static unsigned selectorMessages = 0;
        if (selectorMessages++ < 4) {
            char encoded[1025] {};
            constexpr char digits[] = "0123456789abcdef";
            const auto bytes = std::min<size_t>(size, 512);
            for (size_t index = 0; index < bytes; ++index) {
                encoded[index * 2] = digits[request[index] >> 4];
                encoded[index * 2 + 1] = digits[request[index] & 15];
            }
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                "RBS selector wire destination=0x%{public}x result=0x%{public}llx dispatched=%{public}d size=%{public}zu hex=%{public}s",
                uint32_t(frame.arguments[3]), (unsigned long long)frame.result[0], dispatched, size, encoded);
        }
    }
    for (size_t offset = payload + 20; offset + 16 <= size; offset += 4) {
        if (std::memcmp(request + offset, "name\0\0\0\0", 8) || word(offset + 8) != 0x9000) continue;
        const auto length = word(offset + 12);
        if (length < 5 || length > 256 || length > size - offset - 16) continue;
        const auto *name = request + offset + 16;
        if (std::memcmp(name, "com.", 4) || name[length - 1]) continue;
        bool valid = true;
        for (size_t i = 0; i + 1 < length; ++i) {
            const auto c = name[i];
            if (!((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                    (c >= '0' && c <= '9') || c == '.' || c == '-' || c == '_')) valid = false;
        }
        if (!valid) continue;
        size_t slot = 0;
        for (; slot < xpcServiceNameCount; ++slot) {
            const auto &entry = xpcServiceNames[slot];
            if (entry.inspector == inspectingUiSnapshot && entry.destination == uint32_t(frame.arguments[3]) &&
                    entry.dispatched == dispatched && entry.result == frame.result[0] &&
                    !std::strcmp(entry.name, reinterpret_cast<const char *>(name))) break;
        }
        if (slot == xpcServiceNameCount) {
            if (slot == std::size(xpcServiceNames)) { ++xpcServiceNameDropped; continue; }
            ++xpcServiceNameCount;
            auto &entry = xpcServiceNames[slot];
            std::memcpy(entry.name, name, length);
            entry.fullSize = size;
            entry.capturedSize = size < sizeof(entry.request) ? size : sizeof(entry.request);
            std::memcpy(entry.request, request, entry.capturedSize);
            if (frame.arguments[1] & (1ULL << 32))
                hm_guest_copy_in(activeGuest, frame.arguments[0], entry.vectors, sizeof(entry.vectors));
            entry.destination = uint32_t(frame.arguments[3]);
            std::copy(std::begin(frame.arguments), std::end(frame.arguments), entry.arguments);
            entry.result = frame.result[0];
            entry.inspector = inspectingUiSnapshot;
            entry.dispatched = dispatched;
        }
        ++xpcServiceNames[slot].calls;
        if (!std::strcmp(reinterpret_cast<const char *>(name), "com.apple.runningboard")) {
            static unsigned runningBoardMessages = 0;
            if (runningBoardMessages++ < 2) {
                char encoded[513] {};
                constexpr char digits[] = "0123456789abcdef";
                const auto bytes = std::min<size_t>(size, 256);
                for (size_t index = 0; index < bytes; ++index) {
                    encoded[index * 2] = digits[request[index] >> 4];
                    encoded[index * 2 + 1] = digits[request[index] & 15];
                }
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                    "RBS service message destination=0x%{public}x result=0x%{public}llx dispatched=%{public}d size=%{public}zu hex=%{public}s",
                    uint32_t(frame.arguments[3]), (unsigned long long)frame.result[0], dispatched,
                    size, encoded);
            }
        }
    }
}
void AuditKeventChanges(const HmDarwinTrap &frame)
{
    if (!activeGuest || frame.arguments[2] > 64) return;
    for (size_t i = 0; i < frame.arguments[2]; ++i) {
        if (keventCallCount == std::size(keventCalls)) { ++keventCallDropped; continue; }
        KeventCallAudit record;
        record.workloop = frame.number == 375 ? frame.arguments[0] : 0;
        record.syscallFlags = frame.arguments[7];
        record.scene = inspectingUiSnapshot;
        if (!hm_guest_copy_in(activeGuest, frame.arguments[1] + i * 72,
                reinterpret_cast<uint8_t *>(record.words), sizeof(record.words)))
            keventCalls[keventCallCount++] = record;
    }
}

extern "C" void hm_guest_console(const void *, uint32_t fd, const uint8_t *bytes, size_t size)
{
    auto *output = inspectingUiSnapshot ? uiSnapshot.console : guestConsole;
    const size_t capacity = inspectingUiSnapshot ? sizeof(uiSnapshot.console) : sizeof(guestConsole);
    auto &used = inspectingUiSnapshot ? uiSnapshot.consoleSize : guestConsoleSize;
    if (!bytes || !size) return;
    if (memmem(bytes, size, "containerViewDrawRect", 21) != nullptr) {
        g_swiftUIRedLayerReady.store(true, std::memory_order_release);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Observed containerViewDrawRect in console! SwiftUI layout complete! Arming immediate scene snapshot!");
    }
    static unsigned coreAnimationMirrors = 0;
    if ((memmem(bytes, size, "CoreAnimation", 13) != nullptr ||
            memmem(bytes, size, "CASGetDisplays", 13) != nullptr) && coreAnimationMirrors++ < 16) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "%{public}.*s", static_cast<int>(size), reinterpret_cast<const char *>(bytes));
    }
    // Keep the complete existing recent-console capture below. Mirroring every
    // write into HiLog can produce tens of thousands of entries per second,
    // exhaust its process quota, and obscure the scene diagnostics themselves.
    // A bounded structured probe channel survives the startup-console cap.
    // This is diagnostic transport only; it does not schedule or render views.
    constexpr char probePrefix[] = "[HarmoniosProbe] ";
    if (size <= 2048 && size >= sizeof(probePrefix) - 1 &&
            !std::memcmp(bytes, probePrefix, sizeof(probePrefix) - 1) &&
            probeConsoleMirrors.fetch_add(1, std::memory_order_relaxed) < 128) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosProbe",
            "%{public}.*s", static_cast<int>(size), reinterpret_cast<const char *>(bytes));
    }
    const auto mirror = guestConsoleMirrors.fetch_add(1, std::memory_order_relaxed);
    if (mirror < 256) {
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosGuest",
            "guest %{public}s: %{public}.*s", fd == 2 ? "stderr" : "stdout",
            static_cast<int>(size), reinterpret_cast<const char *>(bytes));
    } else if (mirror == 256) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosGuest",
            "Console mirror limit reached; recent bytes remain in the final report");
    }
    const char prefix[] = "[guest stderr] ";
    const size_t prefixSize = fd == 2 ? sizeof(prefix) - 1 : 0;
    const size_t keep = std::min(size, capacity - 1 - prefixSize);
    const size_t needed = prefixSize + keep;
    // Keep the recent console tail: early logging-plist misses must not
    // crowd out a later UIKit exception or abort reason. Storage stays fixed.
    if (used + needed > capacity - 1) {
        const size_t drop = used + needed - (capacity - 1);
        std::memmove(output, output + drop, used - drop);
        used -= drop;
    }
    if (prefixSize) {
        std::memcpy(output + used, prefix, prefixSize);
        used += prefixSize;
    }
    for (size_t i = size - keep; i < size; ++i) {
        const char ch = static_cast<char>(bytes[i]);
        output[used++] = ch >= 32 || ch == '\n' || ch == '\t' ? ch : '?';
    }
    output[used] = 0;
}
void RecordTrap(uintptr_t pc, uintptr_t caller, const HmDarwinTrap &frame, bool dispatched,
    uint64_t indirect)
{
    const auto base = guestBegin ? guestBegin : g_guestBegin;
    static unsigned mainScreenAudits = 0;
    if (base && activeGuest &&
        (caller == base + 0x43e8e70ULL || caller == base + 0x4872d70ULL) &&
        mainScreenAudits++ < 8) {
        uint64_t display = 0;
        hm_guest_copy_in(activeGuest, base + 0x67025308ULL,
            reinterpret_cast<uint8_t *>(&display), sizeof(display));
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Main-screen audit: caller=cache+0x%{public}llx CADisplay.mainDisplay=0x%{public}llx",
            (unsigned long long)(caller - base), (unsigned long long)display);
    }
    if (base && caller == base + 0x44123d0ULL) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "CASGetDisplays mach call: number=%{public}lld a1=0x%{public}llx a2=0x%{public}llx a3=0x%{public}llx a4=0x%{public}llx",
            (long long)frame.number, (unsigned long long)frame.arguments[1],
            (unsigned long long)frame.arguments[2], (unsigned long long)frame.arguments[3],
            (unsigned long long)frame.arguments[4]);
    }
    // Keep both traces independent, including the ring cursor and budget.
    auto *records = inspectingUiSnapshot ? uiSnapshot.trace : trapTrace;
    const size_t capacity = inspectingUiSnapshot ? std::size(uiSnapshot.trace) : trapTraceCapacity;
    auto &count = inspectingUiSnapshot ? uiSnapshot.traceCount : trapTraceCount;
    auto &next = inspectingUiSnapshot ? uiSnapshot.traceNext : trapTraceNext;
    const size_t slot = count < capacity ? count++ : next;
    records[slot] = {static_cast<uint64_t>(trapCount + 1), frame.number, pc, caller, {},
        indirect, {frame.result[0], frame.result[1]}, dispatched};
    std::copy(std::begin(frame.arguments), std::end(frame.arguments), std::begin(records[slot].arguments));
    if (count == capacity) next = (slot + 1) % capacity;
}

} // namespace hm::probe
