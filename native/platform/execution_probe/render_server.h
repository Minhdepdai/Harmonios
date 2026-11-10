#pragma once
#include "internal.h"

namespace hm::probe {
void *CreateCurrentProcessIdentity();
void *CreateCurrentProcessHandle();
void LogRbsProcessIdentity();
void LogBoardServicesAssertion(const uint64_t *registers);
void EnsureRenderServerPort(const HmCacheImage *, HmProcess *);
bool InstallInitialDisplayConnectionObserver(const HmCacheImage *);
void PostInitialDisplayConnections(const HmCacheImage *);
extern "C" uint32_t hm_process_port_rights(HmProcess *, uint32_t);
extern uint64_t g_rsBootstrapSlot;
extern uint64_t g_rsTaskPortSlot;
extern uint64_t g_rsEarlyByte;
extern uint64_t g_rsEarlyGlobal;
extern uint64_t g_rs3544;
extern uint64_t g_rsBssFlag;
extern uint64_t g_rsLookUpFn;
extern uint64_t g_libxpcPage;
extern uint64_t g_libxpcInnerSend;
} // namespace hm::probe
