#pragma once
#include "internal.h"

namespace hm::probe {
void EnsureRenderServerPort(const HmCacheImage *, HmProcess *);
extern "C" uint32_t hm_process_port_rights(HmProcess *, uint32_t);
} // namespace hm::probe
