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
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosLoad",
            "A different AOT target is already bound in this process");
        return -2;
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
