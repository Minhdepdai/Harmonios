#include "target_image.h"

#include <hilog/log.h>
#include <atomic>

namespace {
std::atomic<const HmTargetDescriptor *> boundTarget {nullptr};
thread_local const HmTargetDescriptor *scopedTarget = nullptr;
static_assert(decltype(boundTarget)::is_always_lock_free, "Target reads in traps must be lock-free");
}

bool hm_target_descriptor_valid(const HmTargetDescriptor *descriptor)
{
    if (!descriptor || descriptor->abiVersion != HM_TARGET_DESCRIPTOR_ABI_VERSION ||
        descriptor->structSize < offsetof(HmTargetDescriptor, embeddedDylibs) || !descriptor->image || !descriptor->span ||
        descriptor->span > (1ULL << 36) || descriptor->entryOffset >= descriptor->span ||
        !descriptor->segments || !descriptor->segmentCount || descriptor->segmentCount > 16384) return false;
    const auto *segments=static_cast<const HmTargetSegment *>(descriptor->segments);
    uint64_t end=0; bool executableEntry=false;
    for (size_t i=0;i<descriptor->segmentCount;++i) {
        const auto &s=segments[i];
        if (!s.size || s.offset<end || s.offset>=descriptor->span || s.size>descriptor->span-s.offset ||
            s.offset%0x4000 || s.size%0x4000 || s.protection&~7ULL || (s.protection&6)==6) return false;
        end=s.offset+s.size;
        if ((s.protection&4) && descriptor->entryOffset>=s.offset && descriptor->entryOffset-s.offset<s.size) executableEntry=true;
    }
    return executableEntry;
}
HmTargetScope::HmTargetScope(const HmTargetDescriptor *descriptor) noexcept : previous_(scopedTarget)
{
    scopedTarget=descriptor;
}
HmTargetScope::~HmTargetScope() { scopedTarget=previous_; }

extern "C" __attribute__((visibility("default")))
int hm_runtime_bind_target_v1(const HmTargetDescriptor *descriptor)
{
    if (!hm_target_descriptor_valid(descriptor)) {
        return -1;
    }
    const HmTargetDescriptor *expected=nullptr;
    if (!boundTarget.compare_exchange_strong(expected,descriptor,std::memory_order_acq_rel) && expected!=descriptor) {
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosLoad",
            "A different AOT target is already bound in this process");
        return -2;
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosLoad",
        "Bound AOT descriptor=%{public}p image=%{public}p span=%{public}llu entry=%{public}llu word=0x%{public}x",
        descriptor, descriptor->image, static_cast<unsigned long long>(descriptor->span),
        static_cast<unsigned long long>(descriptor->entryOffset), descriptor->entryOriginalWord);
    return 0;
}

const HmTargetDescriptor *hm_target_descriptor()
{
    return scopedTarget ? scopedTarget : boundTarget.load(std::memory_order_acquire);
}
