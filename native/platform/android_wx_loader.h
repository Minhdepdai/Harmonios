#pragma once
#include "signed_guest_view.h"
#include "target_descriptor.h"
#include <string>

#if defined(__ANDROID__)
const HmTargetDescriptor *hm_android_load_wx_target_elf(const char *elfPath, std::string &errorOut);
bool hm_android_lookup_wx_target(const void *imageAnchor, HmSignedGuestView &viewOut);
#endif
