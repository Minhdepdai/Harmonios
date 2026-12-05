#pragma once

#include <cstddef>
#include <cstdint>
#include <string>
#include <vector>

#ifdef __cplusplus
extern "C" {
#endif

// Source category of a presented frame.
typedef enum {
    HM_FRAME_SOURCE_UNKNOWN = 0,
    HM_FRAME_SOURCE_TEST_PIXELS = 1,
    HM_FRAME_SOURCE_APPLE_TRANSACTION = 2,
    HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT = 3
} HmFrameSource;

#ifdef __cplusplus
}
#endif

struct HmFrameDiagnosticRecord {
    uint64_t sequenceNumber;
    HmFrameSource source;
    uint32_t width;
    uint32_t height;
    uint32_t sourceStride;
    uint32_t bufferStride;
    uint32_t pixelFormat;
    uint64_t contentHash;
    uint64_t timestampNs;
    uint64_t nonBlackPixels;
    uint64_t nonTransparentPixels;
    uint64_t redPixels;
    uint64_t bluePixels;
    uint64_t guestSessionId = 0;
    bool presented = true, replayed = false;
    // False means pixel fields were not measured for this frame.
    bool pixelMetricsSampled = true;
};

struct HmFrameProgress {
    uint64_t validCount = 0;
    uint64_t firstSequence = 0, secondSequence = 0, latestSequence = 0;
    uint64_t firstHash = 0, secondHash = 0, latestHash = 0;
    bool contentUpdated = false;
    bool redToBlue = false;
    // Nonzero checkpoints older than retained history are not evidence of a
    // complete interval. Lifetime/session summaries keep the original frames.
    bool historyComplete = true;
};

/// One presented frame of the frame timeline.
struct HmFrameTimelineEntry {
    uint64_t sequenceNumber;
    uint64_t guestSessionId;
    uint64_t timestampNs;
    bool presented;
    bool replayed;
};

#ifdef __cplusplus
extern "C" {
#endif

// Records a newly presented frame into the diagnostic ring buffer.
void hm_frame_diagnostics_record(HmFrameSource source, uint32_t width,
    uint32_t height, uint32_t source_stride, uint32_t buffer_stride,
    uint32_t pixel_format, const uint8_t *pixels, size_t size);

// Resets all frame diagnostic records (e.g. at cold start or test boundary).
void hm_frame_diagnostics_reset(void);

// Returns the total number of frames recorded since process start or last reset.
uint64_t hm_frame_diagnostics_total_count(void);
size_t hm_frame_diagnostics_retained_valid_count(void);

// Computes 64-bit FNV-1a hash of a byte buffer.
uint64_t hm_frame_fnv1a_64(const uint8_t *data, size_t size);

#ifdef __cplusplus
}
#endif

#ifdef __cplusplus
// Returns the last N frame records (up to max_count).
std::vector<HmFrameDiagnosticRecord> hm_frame_diagnostics_snapshot(size_t max_count = 32);

// Summarizes only sampled visible frames produced by the original Apple pipeline.
// Transparent frames, test pixels and repeated identical commits do not prove
// an application first frame or a content update.
HmFrameProgress hm_frame_diagnostics_progress_since(uint64_t starting_sequence);

// Formats the records as JSON string.
std::string hm_frame_diagnostics_to_json(size_t max_count = 32);
#endif

// Managed-session views must never count another guest's visible frames.
HmFrameProgress hm_frame_diagnostics_progress_for_session(uint64_t session_id, uint64_t starting_sequence = 0);
std::string hm_frame_diagnostics_for_session(uint64_t session_id, size_t max_count = 32);

// Copies the presented-frame timeline of one session. The timeline keeps
// every presented frame, including the ones whose pixel metrics were not
// sampled, so the frame rate of a transition can be measured.
size_t hm_frame_diagnostics_timeline(uint64_t session_id, HmFrameTimelineEntry *out, size_t capacity);

// Background renders are retained separately from proof of visible submission.
void hm_frame_diagnostics_record_visibility(HmFrameSource source,uint32_t width,uint32_t height,
    uint32_t source_stride,uint32_t buffer_stride,uint32_t pixel_format,
    const uint8_t *pixels,size_t size,bool presented,bool replayed);

// Records a zero-copy GPU swapchain presentation without CPU pixel readback.
void hm_frame_diagnostics_record_gpu_present(HmFrameSource source, uint32_t width, uint32_t height,
    uint32_t stride, uint32_t pixel_format);
