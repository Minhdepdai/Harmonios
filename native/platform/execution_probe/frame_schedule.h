#pragma once

#include <cstdint>

struct HmFrameSchedule;
struct HmFrameScheduleStats {
    uint64_t countdownCuts;
    uint32_t idleDirtyStreak;
};

extern "C" {
HmFrameSchedule *hm_frame_schedule_create();
void hm_frame_schedule_destroy(HmFrameSchedule *);
void hm_frame_schedule_arm_touch(const HmFrameSchedule *);
void hm_frame_schedule_arm_settle(const HmFrameSchedule *);
uint32_t hm_frame_schedule_remaining(const HmFrameSchedule *);
// -1 means inactive. Zero still schedules the last update.
int32_t hm_frame_schedule_advance_update(const HmFrameSchedule *);
void hm_frame_schedule_request(const HmFrameSchedule *);
bool hm_frame_schedule_presentation_bootstrap(const HmFrameSchedule *, uint32_t bootstrapFrames);
bool hm_frame_schedule_skip_walk(const HmFrameSchedule *, bool postInput,
    bool geometryPending, bool hasPainted);
bool hm_frame_schedule_after_walk(const HmFrameSchedule *, bool postInput, bool hadDirty,
    uint64_t timerDeliveries, uint32_t cutStreak, bool idleSkipAllowed);
void hm_frame_schedule_record_walk(const HmFrameSchedule *, bool hadDirty);
HmFrameScheduleStats hm_frame_schedule_stats(const HmFrameSchedule *);
}
