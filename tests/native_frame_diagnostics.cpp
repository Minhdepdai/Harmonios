#include "frame_diagnostics.h"
#include "../native/platform/execution_probe/session_state.h"

#include <cassert>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <iostream>
#include <thread>
#include <vector>

extern "C" void hm_hw_log_str(const char *) {}

int main()
{
    // Mode 2 keeps every presented frame for precise interaction timing.
    const int configured = setenv("HM_FRAME_DIAGNOSTICS", "2", 1);
    assert(configured == 0);

    // Test 1: Reset and verify initial state
    hm_frame_diagnostics_reset();
    assert(hm_frame_diagnostics_total_count() == 0);
    assert(hm_frame_diagnostics_snapshot().empty());

    // Test 2: FNV-1a hash correctness and determinism
    const uint8_t sample1[] = {0x01, 0x02, 0x03, 0x04};
    const uint8_t sample2[] = {0x01, 0x02, 0x03, 0x04};
    const uint8_t sample3[] = {0x01, 0x02, 0x03, 0x05};
    uint64_t hash1 = hm_frame_fnv1a_64(sample1, sizeof(sample1));
    uint64_t hash2 = hm_frame_fnv1a_64(sample2, sizeof(sample2));
    uint64_t hash3 = hm_frame_fnv1a_64(sample3, sizeof(sample3));
    assert(hash1 != 0);
    assert(hash1 == hash2);
    assert(hash1 != hash3);

    // Test 3: Record test pixels
    hm_frame_diagnostics_record(HM_FRAME_SOURCE_TEST_PIXELS, 1, 1, 4, 8, 12, sample1, sizeof(sample1));
    assert(hm_frame_diagnostics_total_count() == 1);
    auto snapshot = hm_frame_diagnostics_snapshot(10);
    assert(snapshot.size() == 1);
    assert(snapshot[0].sequenceNumber == 1);
    assert(snapshot[0].source == HM_FRAME_SOURCE_TEST_PIXELS);
    assert(snapshot[0].width == 1);
    assert(snapshot[0].height == 1);
    assert(snapshot[0].sourceStride == 4);
    assert(snapshot[0].bufferStride == 8);
    assert(snapshot[0].pixelFormat == 12);
    assert(snapshot[0].contentHash == hash1);

    // Test 4: Record Apple transaction frame
    hm_frame_diagnostics_record(HM_FRAME_SOURCE_APPLE_TRANSACTION, 1, 1, 4, 8, 12, sample3, sizeof(sample3));
    assert(hm_frame_diagnostics_total_count() == 2);
    snapshot = hm_frame_diagnostics_snapshot(10);
    assert(snapshot.size() == 2);
    assert(snapshot[1].sequenceNumber == 2);
    assert(snapshot[1].source == HM_FRAME_SOURCE_APPLE_TRANSACTION);
    assert(snapshot[1].width == 1);
    assert(snapshot[1].height == 1);
    assert(snapshot[1].contentHash == hash3);

    // Test 5: JSON serialization
    std::string json = hm_frame_diagnostics_to_json();
    assert(json.find("\"totalFrames\":2") != std::string::npos);
    assert(json.find("\"source\":\"test-pixels\"") != std::string::npos);
    assert(json.find("\"source\":\"apple-transaction\"") != std::string::npos);
    assert(json.find("\"width\":1") != std::string::npos);

    // Test 6: Reset clears records
    hm_frame_diagnostics_reset();
    assert(hm_frame_diagnostics_total_count() == 0);
    assert(hm_frame_diagnostics_snapshot().empty());

    // Transparent and padded data must not turn an empty guest layer into
    // evidence of visible App content.
    const uint8_t padded[] = {
        0, 0, 0, 255, 255, 255, 255, 0, 255, 255, 255, 255,
        1, 2, 3, 255, 0, 0, 0, 0, 255, 255, 255, 255
    };
    hm_frame_diagnostics_record(HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT, 2, 2, 12, 12,
        20, padded, sizeof(padded));
    snapshot = hm_frame_diagnostics_snapshot();
    assert(snapshot[0].nonBlackPixels == 1);
    assert(snapshot[0].nonTransparentPixels == 2);
    assert(hm_frame_diagnostics_to_json().find("guest-layer-snapshot") != std::string::npos);
    uint8_t differentPadding[sizeof(padded)];
    std::memcpy(differentPadding, padded, sizeof(padded));
    for (int index : {8, 9, 10, 11, 20, 21, 22, 23}) differentPadding[index] = 0xa5;
    hm_frame_diagnostics_record(HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT, 2, 2, 12, 12,
        20, differentPadding, sizeof(differentPadding));
    snapshot = hm_frame_diagnostics_snapshot();
    assert(snapshot[0].contentHash == snapshot[1].contentHash);
    auto identicalVisibleProgress = hm_frame_diagnostics_progress_since(0);
    assert(identicalVisibleProgress.validCount == 2);
    assert(!identicalVisibleProgress.contentUpdated);
    hm_frame_diagnostics_reset();

    // Lifecycle progress requires visible Apple-owned pixels. Test pixels,
    // transparent submissions and repeated identical frames are not enough.
    const uint8_t red[] = {0, 0, 255, 255, 0, 0, 255, 255};
    const uint8_t blue[] = {255, 0, 0, 255, 255, 0, 0, 255};
    const uint8_t transparent[] = {0, 0, 0, 0, 0, 0, 0, 0};
    hm_frame_diagnostics_record(HM_FRAME_SOURCE_TEST_PIXELS, 2, 1, 8, 8, 20, red, sizeof(red));
    hm_frame_diagnostics_record(HM_FRAME_SOURCE_APPLE_TRANSACTION, 2, 1, 8, 8, 20,
        transparent, sizeof(transparent));
    auto progress = hm_frame_diagnostics_progress_since(0);
    assert(progress.validCount == 0);
    assert(!progress.contentUpdated);
    hm_frame_diagnostics_record(HM_FRAME_SOURCE_APPLE_TRANSACTION, 2, 1, 8, 8, 20, red, sizeof(red));
    progress = hm_frame_diagnostics_progress_since(0);
    assert(progress.validCount == 1);
    assert(progress.firstSequence == 3 && progress.latestSequence == 3);
    assert(!progress.contentUpdated);
    assert(!progress.redToBlue);
    hm_frame_diagnostics_record(HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT, 2, 1, 8, 8, 20, red, sizeof(red));
    progress = hm_frame_diagnostics_progress_since(0);
    assert(progress.validCount == 2);
    assert(progress.secondSequence == 4);
    assert(progress.firstHash == progress.secondHash);
    assert(!progress.contentUpdated);
    hm_frame_diagnostics_record(HM_FRAME_SOURCE_APPLE_TRANSACTION, 2, 1, 8, 8, 20, blue, sizeof(blue));
    progress = hm_frame_diagnostics_progress_since(0);
    assert(progress.validCount == 3);
    assert(progress.firstSequence == 3 && progress.latestSequence == 5);
    assert(progress.firstHash != progress.latestHash);
    assert(progress.contentUpdated);
    assert(progress.redToBlue);
    snapshot = hm_frame_diagnostics_snapshot();
    assert(snapshot[2].redPixels == 2 && snapshot[2].bluePixels == 0);
    assert(snapshot[4].redPixels == 0 && snapshot[4].bluePixels == 2);
    progress = hm_frame_diagnostics_progress_since(4);
    assert(progress.validCount == 1);
    assert(!progress.contentUpdated);
    assert(!progress.redToBlue);
    for (int index = 0; index < 40; ++index) {
        hm_frame_diagnostics_record(HM_FRAME_SOURCE_APPLE_TRANSACTION, 2, 1, 8, 8, 20,
            blue, sizeof(blue));
    }
    progress = hm_frame_diagnostics_progress_since(0);
    assert(progress.validCount == 43);
    assert(progress.firstSequence == 3 && progress.secondSequence == 4);
    assert(progress.redToBlue);
    assert(hm_frame_diagnostics_snapshot().size() == 32);
    hm_frame_diagnostics_reset();

    // A few colored pixels in an otherwise transparent frame are not the
    // minimal probe's full-page red-to-blue transition.
    uint8_t sparseRed[16] {};
    uint8_t sparseBlue[16] {};
    sparseRed[2] = sparseRed[3] = 255;
    sparseBlue[0] = sparseBlue[3] = 255;
    hm_frame_diagnostics_record(HM_FRAME_SOURCE_APPLE_TRANSACTION, 4, 1, 16, 16, 20,
        sparseRed, sizeof(sparseRed));
    hm_frame_diagnostics_record(HM_FRAME_SOURCE_APPLE_TRANSACTION, 4, 1, 16, 16, 20,
        sparseBlue, sizeof(sparseBlue));
    progress = hm_frame_diagnostics_progress_since(0);
    assert(progress.validCount == 2);
    assert(progress.contentUpdated);
    assert(!progress.redToBlue);
    hm_frame_diagnostics_reset();

    // Two real session scopes, including identical content: provenance must
    // use session identity, not infer the producer from color/hash.
    hm_frame_diagnostics_reset();
    hm::probe::GuestSessionState a,b;a.logicalPid=1000;b.logicalPid=1001;
    hm_frame_schedule_arm_touch(a.frameSchedule);
    assert(hm_frame_schedule_advance_update(a.frameSchedule) == 179);
    assert(hm_frame_schedule_advance_update(b.frameSchedule) == -1);
    assert(hm_frame_schedule_after_walk(a.frameSchedule, false, false, 0, 1, true));
    const auto scheduleA = hm_frame_schedule_stats(a.frameSchedule);
    const auto scheduleB = hm_frame_schedule_stats(b.frameSchedule);
    assert(scheduleA.countdownCuts == 1 && scheduleA.idleDirtyStreak == 1);
    assert(scheduleB.countdownCuts == 0 && scheduleB.idleDirtyStreak == 0);
    const uint8_t opaque[] = {0,0,255,255};
    {hm::probe::GuestSessionScope scope(a);hm_frame_diagnostics_record(HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT,1,1,4,4,20,opaque,4);}
    {hm::probe::GuestSessionScope scope(b);hm_frame_diagnostics_record(HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT,1,1,4,4,20,opaque,4);}
    assert(hm_frame_diagnostics_progress_for_session(1000).validCount==1);
    assert(hm_frame_diagnostics_progress_for_session(1001).validCount==1);
    assert(hm_frame_diagnostics_progress_for_session(1000).firstSequence==1);
    assert(hm_frame_diagnostics_progress_for_session(1001).firstSequence==2);
    assert(hm_frame_diagnostics_progress_for_session(1002).validCount==0);
    const auto onlyA=hm_frame_diagnostics_for_session(1000);
    assert(onlyA.find("\"guestSessionId\":1000")!=std::string::npos);
    assert(onlyA.find("\"guestSessionId\":1001")==std::string::npos);
    const uint8_t changed[] = {255,0,0,255};
    {hm::probe::GuestSessionScope scope(a);hm_frame_diagnostics_record_visibility(HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT,1,1,4,4,20,changed,4,false,false);}
    assert(hm_frame_diagnostics_progress_for_session(1000).validCount==1);
    assert(!hm_frame_diagnostics_progress_for_session(1000).contentUpdated);
    assert(hm_frame_diagnostics_for_session(1000).find("\"presented\":false")!=std::string::npos);
    {hm::probe::GuestSessionScope scope(a);hm_frame_diagnostics_record_visibility(HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT,1,1,4,4,20,changed,4,true,true);}
    assert(hm_frame_diagnostics_progress_for_session(1000).validCount==2);
    assert(hm_frame_diagnostics_progress_for_session(1000).redToBlue);
    assert(hm_frame_diagnostics_for_session(1000).find("\"replayed\":true")!=std::string::npos);
    // Long-running B must neither grow retained metadata without bound nor
    // erase A's original frame and later content transition.
    hm_frame_diagnostics_reset();
    {hm::probe::GuestSessionScope scope(a);hm_frame_diagnostics_record(HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT,1,1,4,4,20,opaque,4);}
    {
        hm::probe::GuestSessionScope scope(b);
        for (int index = 0; index < 5000; ++index)
            hm_frame_diagnostics_record(HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT,1,1,4,4,20,changed,4);
    }
    {hm::probe::GuestSessionScope scope(a);hm_frame_diagnostics_record(HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT,1,1,4,4,20,changed,4);}
    assert(hm_frame_diagnostics_retained_valid_count() == 4096);
    assert(hm_frame_diagnostics_snapshot(10000).size() == 64);
    progress = hm_frame_diagnostics_progress_since(0);
    assert(progress.historyComplete && progress.validCount == 5002);
    assert(progress.firstSequence == 1 && progress.secondSequence == 2);
    auto progressA = hm_frame_diagnostics_progress_for_session(1000);
    assert(progressA.historyComplete && progressA.validCount == 2);
    assert(progressA.firstSequence == 1 && progressA.latestSequence == 5002);
    assert(progressA.redToBlue && progressA.contentUpdated);
    assert(hm_frame_diagnostics_progress_for_session(1001).validCount == 5000);
    assert(hm_frame_diagnostics_for_session(1001).find("\"totalFrames\":5000") != std::string::npos);
    progress = hm_frame_diagnostics_progress_since(10);
    assert(!progress.historyComplete && progress.validCount == 0);
    progress = hm_frame_diagnostics_progress_since(5001);
    assert(progress.historyComplete && progress.validCount == 1);
    assert(!progress.contentUpdated && !progress.redToBlue);
    // Only A's first frame was discarded. B's evictions do not invalidate
    // A's interval starting immediately after that first frame.
    progressA = hm_frame_diagnostics_progress_for_session(1000, 1);
    assert(progressA.historyComplete && progressA.validCount == 1);
    assert(progressA.firstSequence == 5002 && !progressA.redToBlue);
    hm_frame_diagnostics_reset();
    assert(hm_frame_diagnostics_retained_valid_count() == 0);
    assert(hm_frame_diagnostics_progress_since(0).validCount == 0);
    assert(hm_frame_diagnostics_progress_for_session(1000).validCount == 0);
    // Large concurrent submissions may be sampled, but a skipped frame must
    // never borrow another session's hash, colors, or visibility evidence.
    constexpr uint32_t side = 130, stride = side * 4;
    std::vector<uint8_t> bigRed(side * stride), bigBlue(side * stride);
    for (size_t i = 0; i < bigRed.size(); i += 4) {
        bigRed[i+2] = bigRed[i+3] = 255;
        bigBlue[i] = bigBlue[i+3] = 255;
    }
    auto submit = [&](hm::probe::GuestSessionState &session, const std::vector<uint8_t> &pixels) {
        hm::probe::GuestSessionScope scope(session);
        for (int i = 0; i < 24; ++i)
            hm_frame_diagnostics_record(HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT, side, side, stride, stride, 20, pixels.data(), pixels.size());
    };
    std::thread ta(submit, std::ref(a), std::cref(bigRed));
    std::thread tb(submit, std::ref(b), std::cref(bigBlue));
    ta.join(); tb.join();
    snapshot = hm_frame_diagnostics_snapshot(64);
    assert(snapshot.size() == 48);
    int sampledA=0, sampledB=0, unsampled=0;
    for (const auto &record : snapshot) {
        if (!record.pixelMetricsSampled) {
            ++unsampled;
            assert(record.contentHash == 0 && record.nonBlackPixels == 0 &&
                record.nonTransparentPixels == 0 && record.redPixels == 0 && record.bluePixels == 0);
        } else if (record.guestSessionId == 1000) {
            ++sampledA; assert(record.redPixels == side*side && record.bluePixels == 0);
        } else {
            assert(record.guestSessionId == 1001);
            ++sampledB; assert(record.bluePixels == side*side && record.redPixels == 0);
        }
    }
    assert(sampledA == 24 && sampledB == 24 && unsampled == 0);
    assert(hm_frame_diagnostics_progress_for_session(1000).validCount == 24);
    assert(hm_frame_diagnostics_progress_for_session(1001).validCount == 24);
    assert(hm_frame_diagnostics_for_session(1000).find("\"totalFrames\":24") != std::string::npos);
    const auto report = hm_frame_diagnostics_to_json(64);
    assert(report.find("\"pixelMetricsSampled\":true") != std::string::npos);
    hm_frame_diagnostics_reset();
    { hm::probe::GuestSessionScope scope(a);
      hm_frame_diagnostics_record(HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT, side, side, stride, stride, 20, bigRed.data(), bigRed.size() - 1); }
    assert(!hm_frame_diagnostics_snapshot()[0].pixelMetricsSampled);
    assert(hm_frame_diagnostics_progress_for_session(1000).validCount == 0);
    hm_frame_diagnostics_reset();
    { hm::probe::GuestSessionScope scope(a);
      hm_frame_diagnostics_record(HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT, side, side, stride, stride, 20, bigRed.data(), bigRed.size()); }
    assert(hm_frame_diagnostics_snapshot()[0].pixelMetricsSampled);
    hm_frame_diagnostics_reset();
    std::cout << "Frame diagnostics: recording, provenance, hashing, JSON and bounded history passed\n";
    return 0;
}
