#include "frame_diagnostics.h"
#include "../platform/execution_probe/session_state.h"

#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <iomanip>
#include <sstream>

namespace {
struct RustFrameProgress {
    uint64_t validCount, firstSequence, secondSequence, latestSequence;
    uint64_t firstHash, secondHash, latestHash;
    bool contentUpdated, redToBlue, historyComplete;
};
extern "C" uint64_t hm_rust_frame_fnv1a(const uint8_t *, size_t);
extern "C" void hm_rust_frame_record(HmFrameDiagnosticRecord, const uint8_t *, size_t, uint32_t, uint64_t);
extern "C" void hm_rust_frame_record_gpu_present(HmFrameDiagnosticRecord, uint64_t);
extern "C" RustFrameProgress hm_rust_frame_progress(uint64_t, bool, uint64_t);
extern "C" size_t hm_rust_frame_snapshot(uint64_t, bool, size_t, HmFrameDiagnosticRecord *);

int DiagnosticsMode() {
    static const int mode = [] {
        if (const char *flag = getenv("HM_FRAME_DIAGNOSTICS"))
            return flag[0] == '1' ? 1 : (flag[0] == '2' ? 2 : 0);
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-frame-diag", "r");
        if (!file) return 0;
        int value = 0;
        const bool read = std::fscanf(file, "%d", &value) == 1;
        std::fclose(file);
        return read && (value == 1 || value == 2) ? value : 0;
    }();
    return mode;
}

const char *SourceToString(HmFrameSource source) {
    switch (source) {
    case HM_FRAME_SOURCE_TEST_PIXELS: return "test-pixels";
    case HM_FRAME_SOURCE_APPLE_TRANSACTION: return "apple-transaction";
    case HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT: return "guest-layer-snapshot";
    default: return "unknown";
    }
}

HmFrameProgress Progress(RustFrameProgress value) {
    return {value.validCount, value.firstSequence, value.secondSequence, value.latestSequence,
        value.firstHash, value.secondHash, value.latestHash, value.contentUpdated,
        value.redToBlue, value.historyComplete};
}

std::string FrameJson(const std::vector<HmFrameDiagnosticRecord> &snapshot, uint64_t total) {
    std::ostringstream ss;
    ss << "{\"totalFrames\":" << total << ",\"recentFrames\":[";
    for (size_t i = 0; i < snapshot.size(); ++i) {
        const auto &rec = snapshot[i];
        if (i) ss << ",";
        ss << "{\"sequenceNumber\":" << rec.sequenceNumber
           << ",\"guestSessionId\":" << rec.guestSessionId
           << ",\"presented\":" << (rec.presented ? "true" : "false")
           << ",\"replayed\":" << (rec.replayed ? "true" : "false")
           << ",\"pixelMetricsSampled\":" << (rec.pixelMetricsSampled ? "true" : "false")
           << ",\"source\":\"" << SourceToString(rec.source) << "\""
           << ",\"width\":" << rec.width << ",\"height\":" << rec.height
           << ",\"sourceStride\":" << rec.sourceStride << ",\"bufferStride\":" << rec.bufferStride
           << ",\"pixelFormat\":" << rec.pixelFormat << ",\"contentHash\":\"0x" << std::hex
           << std::setfill('0') << std::setw(16) << rec.contentHash << std::dec << "\""
           << ",\"timestampNs\":" << rec.timestampNs << ",\"nonBlackPixels\":" << rec.nonBlackPixels
           << ",\"nonTransparentPixels\":" << rec.nonTransparentPixels
           << ",\"redPixels\":" << rec.redPixels << ",\"bluePixels\":" << rec.bluePixels << "}";
    }
    return ss.str() + "]}";
}
}

extern "C" uint64_t hm_frame_fnv1a_64(const uint8_t *data, size_t size) {
    return hm_rust_frame_fnv1a(data, size);
}

extern "C" void hm_frame_diagnostics_record(HmFrameSource source, uint32_t width, uint32_t height,
    uint32_t source_stride, uint32_t buffer_stride, uint32_t pixel_format, const uint8_t *pixels, size_t size) {
    hm_frame_diagnostics_record_visibility(source, width, height, source_stride, buffer_stride,
        pixel_format, pixels, size, true, false);
}

void hm_frame_diagnostics_record_visibility(HmFrameSource source, uint32_t width, uint32_t height,
    uint32_t source_stride, uint32_t buffer_stride, uint32_t pixel_format, const uint8_t *pixels,
    size_t size, bool presented, bool replayed) {
    HmFrameDiagnosticRecord record {
        0, source, width, height, source_stride, buffer_stride, pixel_format,
        0, 0, 0, 0, 0, 0, hm::probe::CurrentSession().logicalPid,
        presented, replayed, true,
    };
    const auto now = std::chrono::steady_clock::now().time_since_epoch();
    const auto timestamp = std::chrono::duration_cast<std::chrono::nanoseconds>(now).count();
    hm_rust_frame_record(record, pixels, size, DiagnosticsMode(), timestamp);
}

void hm_frame_diagnostics_record_gpu_present(HmFrameSource source, uint32_t width, uint32_t height,
    uint32_t stride, uint32_t pixel_format) {
    HmFrameDiagnosticRecord record {
        0, source, width, height, stride, stride, pixel_format,
        0, 0, 0, 0, 0, 0, hm::probe::CurrentSession().logicalPid,
        true, false, true,
    };
    const auto now = std::chrono::steady_clock::now().time_since_epoch();
    const auto timestamp = std::chrono::duration_cast<std::chrono::nanoseconds>(now).count();
    hm_rust_frame_record_gpu_present(record, timestamp);
}

extern "C" void hm_rust_frame_reset(void);
extern "C" uint64_t hm_rust_frame_total(void);
extern "C" size_t hm_rust_frame_valid_count(void);
extern "C" uint64_t hm_rust_frame_session_total(uint64_t);

extern "C" void hm_frame_diagnostics_reset(void) { hm_rust_frame_reset(); }
extern "C" uint64_t hm_frame_diagnostics_total_count(void) { return hm_rust_frame_total(); }
extern "C" size_t hm_frame_diagnostics_retained_valid_count(void) { return hm_rust_frame_valid_count(); }

std::vector<HmFrameDiagnosticRecord> hm_frame_diagnostics_snapshot(size_t max_count) {
    std::vector<HmFrameDiagnosticRecord> result(max_count);
    result.resize(hm_rust_frame_snapshot(0, false, max_count, result.data()));
    return result;
}

HmFrameProgress hm_frame_diagnostics_progress_since(uint64_t starting_sequence) {
    const auto value = hm_rust_frame_progress(0, false, starting_sequence);
    return Progress(value);
}

HmFrameProgress hm_frame_diagnostics_progress_for_session(uint64_t session_id, uint64_t starting_sequence) {
    return Progress(hm_rust_frame_progress(session_id, true, starting_sequence));
}

std::string hm_frame_diagnostics_to_json(size_t max_count) {
    return FrameJson(hm_frame_diagnostics_snapshot(max_count), hm_frame_diagnostics_total_count());
}

std::string hm_frame_diagnostics_for_session(uint64_t session_id, size_t max_count) {
    std::vector<HmFrameDiagnosticRecord> result(max_count);
    result.resize(hm_rust_frame_snapshot(session_id, true, max_count, result.data()));
    return FrameJson(result, hm_rust_frame_session_total(session_id));
}

extern "C" size_t hm_rust_frame_timeline(uint64_t session_id, bool filter_session,
    size_t capacity, HmFrameTimelineEntry *out);

size_t hm_frame_diagnostics_timeline(uint64_t session_id,
    HmFrameTimelineEntry *out, size_t capacity) {
    if (!out || !capacity) return 0;
    return hm_rust_frame_timeline(session_id, true, capacity, out);
}
