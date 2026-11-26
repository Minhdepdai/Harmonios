#include "frame_diagnostics.h"
#include "../platform/execution_probe/session_state.h"

#include <chrono>
#include <array>
#include <deque>
#include <iomanip>
#include <mutex>
#include <sstream>

namespace {
std::mutex diagnosticsMutex;
std::deque<HmFrameDiagnosticRecord> recentRecords;
// Bound detailed history separately from constant-size lifetime evidence.
std::deque<HmFrameDiagnosticRecord> validFrameHistory;
uint64_t totalFrameCount = 0;
constexpr size_t MAX_RING_BUFFER = 64;
constexpr size_t MAX_VALID_HISTORY = 4096;
struct ProgressState {
    HmFrameProgress progress;
    uint64_t sampleAttempts = 0, recordedCount = 0;
    bool seenRed = false;
    uint32_t redWidth = 0, redHeight = 0;
    uint64_t discardedThrough = 0;
    void Add(const HmFrameDiagnosticRecord &frame) {
        const auto solid = [&](uint64_t color) {
            return frame.nonTransparentPixels * 2 >= uint64_t(frame.width) * frame.height &&
                color * 100 >= frame.nonTransparentPixels * 95;
        };
        if(solid(frame.redPixels)) {
            seenRed=true;redWidth=frame.width;redHeight=frame.height;
        } else if(seenRed&&frame.width==redWidth&&frame.height==redHeight&&solid(frame.bluePixels)) {
            progress.redToBlue=true;
        }
        if(!progress.validCount) {
            progress.firstSequence=frame.sequenceNumber;progress.firstHash=frame.contentHash;
        } else {
            if(progress.validCount==1) {progress.secondSequence=frame.sequenceNumber;progress.secondHash=frame.contentHash;}
            if(frame.contentHash!=progress.latestHash)progress.contentUpdated=true;
        }
        ++progress.validCount;progress.latestSequence=frame.sequenceNumber;progress.latestHash=frame.contentHash;
    }
};
ProgressState lifetimeProgress;
struct SessionProgress {bool occupied=false;uint64_t id=0;ProgressState state;};
// The runtime admits two managed guests plus legacy probes. Keep a hard bound
// even if another diagnostic caller supplies arbitrary logical identities.
std::array<SessionProgress,64> sessionProgress;
bool sessionProgressSaturated=false;
ProgressState *FindSessionProgress(uint64_t id,bool create=false) {
    for(auto &entry:sessionProgress)if(entry.occupied&&entry.id==id)return &entry.state;
    if(create) {
        for(auto &entry:sessionProgress)if(!entry.occupied) {entry.occupied=true;entry.id=id;return &entry.state;}
        sessionProgressSaturated=true;
    }
    return nullptr;
}

const char *SourceToString(HmFrameSource source)
{
    switch (source) {
    case HM_FRAME_SOURCE_TEST_PIXELS:
        return "test-pixels";
    case HM_FRAME_SOURCE_APPLE_TRANSACTION:
        return "apple-transaction";
    case HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT:
        return "guest-layer-snapshot";
    default:
        return "unknown";
    }
}
}

extern "C" uint64_t hm_frame_fnv1a_64(const uint8_t *data, size_t size)
{
    constexpr uint64_t FNV_OFFSET_BASIS = 14695981039346656037ULL;
    constexpr uint64_t FNV_PRIME = 1099511628211ULL;

    uint64_t hash = FNV_OFFSET_BASIS;
    if (!data) return hash;
    for (size_t i = 0; i < size; ++i) {
        hash ^= static_cast<uint64_t>(data[i]);
        hash *= FNV_PRIME;
    }
    return hash;
}

extern "C" void hm_frame_diagnostics_record(HmFrameSource source,uint32_t width,uint32_t height,
    uint32_t source_stride,uint32_t buffer_stride,uint32_t pixel_format,const uint8_t *pixels,size_t size)
{
    hm_frame_diagnostics_record_visibility(source,width,height,source_stride,buffer_stride,pixel_format,pixels,size,true,false);
}
void hm_frame_diagnostics_record_visibility(HmFrameSource source,uint32_t width,uint32_t height,
    uint32_t source_stride,uint32_t buffer_stride,uint32_t pixel_format,const uint8_t *pixels,size_t size,
    bool presented,bool replayed)
{
    const uint64_t sessionId = hm::probe::CurrentSession().logicalPid;
    const uint64_t visibleBytes = uint64_t(width) * 4;
    const bool completePixels = pixels && width && height && visibleBytes <= source_stride &&
        uint64_t(height - 1) * source_stride <= size &&
        visibleBytes <= size - uint64_t(height - 1) * source_stride;
    // The full pass hashes 14.5MB byte by byte with FNV (two dependent ops
    // per byte) and classes every pixel, on the present path. That is 30-60ms
    // per sampled frame for a diagnostic nobody reads in steady state. Only
    // run it when explicitly asked.
    static const bool measurePixels = [] {
        const char *flag = getenv("HM_FRAME_DIAGNOSTICS");
        if (flag) return flag[0] == '1';
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-frame-diag", "r");
        if (!file) return false;
        int value = 0; const bool on = std::fscanf(file, "%d", &value) == 1 && value == 1;
        std::fclose(file); return on;
    }();
    bool fullPass = false;
    if (completePixels) {
        // Reserve independently per session; don't serialize the expensive
        // pixel scan with other sessions or with diagnostics consumers.
        // Small frames are cheap and always fully measured. Large frames get
        // the first two and then every fourth subsequent attempt.
        std::lock_guard<std::mutex> lock(diagnosticsMutex);
        auto *entry = FindSessionProgress(sessionId, true);
        if (!entry) fullPass = true; // Fail closed on bounded-table saturation.
        else {
            const auto attempt = ++entry->sampleAttempts;
            fullPass = uint64_t(width) * height <= 16384 || attempt <= 2 || ((attempt - 1) & 3) == 0;
        }
    }
    constexpr uint64_t fnvOffset = 14695981039346656037ULL;
    constexpr uint64_t fnvPrime = 1099511628211ULL;
    uint64_t hash = fullPass ? fnvOffset : 0;
    uint64_t nonBlack = 0, nonTransparent = 0, red = 0, blue = 0;
    if (fullPass) {
        for (uint32_t y = 0; y < height; ++y) {
            const auto row = uint64_t(y) * source_stride;
            // The FNV chain is two dependent operations per byte over the
            // whole frame: the dominant cost of this diagnostic, and nothing
            // reads contentHash in steady state. Keep the cheap pixel class
            // counts (they drive validFrameCount) and hash only on demand.
            if (measurePixels) {
                for (uint64_t byte = 0; byte < visibleBytes; ++byte) {
                    hash ^= static_cast<uint64_t>(pixels[row + byte]);
                    hash *= fnvPrime;
                }
            }
            for (uint32_t x = 0; x < width; ++x) {
                const auto *p = pixels + row + uint64_t(x) * 4;
                if (p[3]) ++nonTransparent;
                if (p[3] && (p[0] || p[1] || p[2])) ++nonBlack;
                if (p[3] >= 128) {
                    if (p[2] >= 192 && p[1] <= 100 && p[0] <= 100) ++red;
                    if (p[0] >= 192 && p[1] <= 63 && p[2] <= 63) ++blue;
                }
            }
        }
    }
    const auto now = std::chrono::steady_clock::now().time_since_epoch();
    const uint64_t timestampNs = static_cast<uint64_t>(
        std::chrono::duration_cast<std::chrono::nanoseconds>(now).count());

    std::lock_guard<std::mutex> lock(diagnosticsMutex);
    ++totalFrameCount;
    auto *sessionSummary = FindSessionProgress(sessionId, true);
    if (sessionSummary) ++sessionSummary->recordedCount;
    HmFrameDiagnosticRecord record {
        totalFrameCount,
        source,
        width,
        height,
        source_stride,
        buffer_stride,
        pixel_format,
        hash,
        timestampNs,
        nonBlack,
        nonTransparent,
        red,
        blue
    };

    record.guestSessionId=sessionId;
    record.presented=presented;record.replayed=replayed;
    record.pixelMetricsSampled=fullPass;
    recentRecords.push_back(record);
    while (recentRecords.size() > MAX_RING_BUFFER) {
        recentRecords.pop_front();
    }
    if (presented && fullPass && width && height && nonBlack && nonTransparent &&
        (source == HM_FRAME_SOURCE_APPLE_TRANSACTION || source == HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT)) {
        validFrameHistory.push_back(record);
        lifetimeProgress.Add(record);
        if(sessionSummary)sessionSummary->Add(record);
        while(validFrameHistory.size()>MAX_VALID_HISTORY) {
            const auto &removed=validFrameHistory.front();
            lifetimeProgress.discardedThrough=removed.sequenceNumber;
            if(auto *session=FindSessionProgress(removed.guestSessionId))session->discardedThrough=removed.sequenceNumber;
            validFrameHistory.pop_front();
        }
    }
}

extern "C" void hm_frame_diagnostics_reset(void)
{
    std::lock_guard<std::mutex> lock(diagnosticsMutex);
    recentRecords.clear();
    validFrameHistory.clear();
    lifetimeProgress={};sessionProgress={};sessionProgressSaturated=false;
    totalFrameCount = 0;
}

extern "C" uint64_t hm_frame_diagnostics_total_count(void)
{
    std::lock_guard<std::mutex> lock(diagnosticsMutex);
    return totalFrameCount;
}
extern "C" size_t hm_frame_diagnostics_retained_valid_count(void) {
    std::lock_guard<std::mutex> lock(diagnosticsMutex);
    return validFrameHistory.size();
}

std::vector<HmFrameDiagnosticRecord> hm_frame_diagnostics_snapshot(size_t max_count)
{
    std::lock_guard<std::mutex> lock(diagnosticsMutex);
    std::vector<HmFrameDiagnosticRecord> result;
    if (recentRecords.empty() || max_count == 0) return result;

    const size_t start = recentRecords.size() > max_count ?
        recentRecords.size() - max_count : 0;
    result.assign(recentRecords.begin() + start, recentRecords.end());
    return result;
}

static HmFrameProgress FrameProgress(uint64_t starting_sequence, uint64_t session_id, bool filter)
{
    std::lock_guard<std::mutex> lock(diagnosticsMutex);
    const auto *summary=filter?FindSessionProgress(session_id):&lifetimeProgress;
    if(summary&&summary->progress.validCount&&starting_sequence<summary->progress.firstSequence)
        return summary->progress;
    const auto discarded=summary?summary->discardedThrough:lifetimeProgress.discardedThrough;
    if(starting_sequence<discarded||(filter&&!summary&&sessionProgressSaturated&&starting_sequence==0)) {
        HmFrameProgress incomplete;incomplete.historyComplete=false;return incomplete;
    }
    ProgressState selected;
    for(const auto &frame:validFrameHistory)
        if(frame.sequenceNumber>starting_sequence&&(!filter||frame.guestSessionId==session_id))selected.Add(frame);
    return selected.progress;
}

HmFrameProgress hm_frame_diagnostics_progress_since(uint64_t starting_sequence) {
    return FrameProgress(starting_sequence,0,false);
}
HmFrameProgress hm_frame_diagnostics_progress_for_session(uint64_t session_id,uint64_t starting_sequence) {
    return FrameProgress(starting_sequence,session_id,true);
}
static std::string FrameJson(const std::vector<HmFrameDiagnosticRecord> &snapshot,uint64_t total)
{

    std::ostringstream ss;
    ss << "{\"totalFrames\":" << total << ",\"recentFrames\":[";
    for (size_t i = 0; i < snapshot.size(); ++i) {
        const auto &rec = snapshot[i];
        if (i > 0) ss << ",";
        ss << "{"
           << "\"sequenceNumber\":" << rec.sequenceNumber << ","
           << "\"guestSessionId\":" << rec.guestSessionId << ","
           << "\"presented\":" << (rec.presented?"true":"false") << ","
           << "\"replayed\":" << (rec.replayed?"true":"false") << ","
           << "\"pixelMetricsSampled\":" << (rec.pixelMetricsSampled?"true":"false") << ","
           << "\"source\":\"" << SourceToString(rec.source) << "\","
           << "\"width\":" << rec.width << ","
           << "\"height\":" << rec.height << ","
           << "\"sourceStride\":" << rec.sourceStride << ","
           << "\"bufferStride\":" << rec.bufferStride << ","
           << "\"pixelFormat\":" << rec.pixelFormat << ","
           << "\"contentHash\":\"0x" << std::hex << std::setfill('0') << std::setw(16) << rec.contentHash << std::dec << "\","
           << "\"timestampNs\":" << rec.timestampNs << ","
           << "\"nonBlackPixels\":" << rec.nonBlackPixels << ","
           << "\"nonTransparentPixels\":" << rec.nonTransparentPixels << ","
           << "\"redPixels\":" << rec.redPixels << ","
           << "\"bluePixels\":" << rec.bluePixels
           << "}";
    }
    ss << "]}";
    return ss.str();
}

std::string hm_frame_diagnostics_to_json(size_t max_count) {
    return FrameJson(hm_frame_diagnostics_snapshot(max_count),hm_frame_diagnostics_total_count());
}
std::string hm_frame_diagnostics_for_session(uint64_t session_id,size_t max_count) {
    std::vector<HmFrameDiagnosticRecord> selected;
    uint64_t total=0;
    {
        std::lock_guard<std::mutex> lock(diagnosticsMutex);
        for(const auto &record:recentRecords)if(record.guestSessionId==session_id)selected.push_back(record);
        if(const auto *summary=FindSessionProgress(session_id))total=summary->recordedCount;
    }
    if(selected.size()>max_count)selected.erase(selected.begin(),selected.end()-max_count);
    return FrameJson(selected,total);
}
