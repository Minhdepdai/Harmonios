#include "target_image.h"

#include <hilog/log.h>

namespace {
const HmTargetDescriptor *boundTarget = nullptr;
}

extern "C" __attribute__((visibility("default")))
int hm_runtime_bind_target_v1(const HmTargetDescriptor *descriptor)
{
    if (!descriptor || descriptor->abiVersion != HM_TARGET_DESCRIPTOR_ABI_VERSION ||
        descriptor->structSize < sizeof(HmTargetDescriptor) || !descriptor->image || !descriptor->span) {
        return -1;
    }
    if (boundTarget && boundTarget != descriptor) {
        // Sequential multi-guest flow: the previous guest is suspended in the
        // background when the next one binds. One live binding per process is
        // still enforced, but the new descriptor replaces the old instead of
        // failing; the launcher/loader never runs two guests at once. A true
        // concurrent registry (per-session descriptors) is future work.
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosLoad",
            "Replacing previously bound AOT target %{public}p with %{public}p",
            boundTarget, descriptor);
    }
    boundTarget = descriptor;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosLoad",
        "Bound AOT descriptor=%{public}p image=%{public}p span=%{public}llu entry=%{public}llu word=0x%{public}x",
        descriptor, descriptor->image, static_cast<unsigned long long>(descriptor->span),
        static_cast<unsigned long long>(descriptor->entryOffset), descriptor->entryOriginalWord);
    return 0;
}

const HmTargetDescriptor *hm_target_descriptor()
{
    return boundTarget;
}
