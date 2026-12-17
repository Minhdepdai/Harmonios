#pragma once
#include <atomic>
#include <cstdint>
#include <string>
#include "../graphics/harmony_surface.h"
struct HmTargetDescriptor;
struct HmGuestSurfaceOptions {
    std::string id;
    std::string dataRoot;
    void *nativeWindow=nullptr;
    uint32_t width=0,height=0;
    double pixelRatio=1,top=0,left=0,bottom=0,right=0;
    bool visible=true;
    int32_t interfaceStyle=0;
    bool hostedInSimulator=false;
};
// Closed owners remain resident until teardown of guest callbacks/resources is
// audited. Reopening a closed owner is rejected rather than reusing its state.
uint64_t hm_guest_registry_start(const HmTargetDescriptor *,const std::string &executable,
    const std::string &sysroot,std::string &error,const HmGuestSurfaceOptions *surface=nullptr);
/// Dynamically dlopen an installed guest's AOT target library (`libhm_target_<moduleName>.so`),
/// resolve `hm_target_descriptor_v1`, and start or reuse its virtual process session
/// inside the unified Simulator Mode single-XComponent display.
uint64_t hm_guest_registry_start_by_target_so(const std::string &targetSoName,
    const std::string &executable,const std::string &sysroot,std::string &error,
    const HmGuestSurfaceOptions *surface=nullptr);
/// Start a headless virtual Darwin process (e.g. druid, chronod, pkd, lsd,
/// runningboardd, or a WidgetKit .appex) on its own isolated thread without
/// attaching an OHNativeWindow.
uint64_t hm_guest_registry_start_headless(const HmTargetDescriptor *,const std::string &executable,
    const std::string &sysroot,const std::string &dataRoot,std::string &error);
bool hm_guest_registry_stop(uint64_t handle);
bool hm_guest_registry_touch(uint64_t handle,int32_t type,double x,double y,int32_t pointerId=0);
bool hm_guest_registry_text_focus(uint64_t handle);
bool hm_guest_registry_text_input(uint64_t handle,int32_t operation,const std::string &text,int32_t count);
std::string hm_guest_registry_poll_webviews(uint64_t handle);
bool hm_guest_registry_webview_event(uint64_t handle, const std::string &type, uint32_t webViewId,
    uint32_t evalId, const std::string &arg1, const std::string &arg2, const std::string &arg3, uint32_t flags);
std::string hm_guest_registry_state(uint64_t handle, bool sampleRoot = false);

std::string hm_guest_registry_frames(uint64_t handle);

HmRenderSurfaceResult hm_guest_registry_attach_surface(uint64_t,const HmGuestSurfaceOptions &);
HmRenderSurfaceResult hm_guest_registry_set_visible(uint64_t,bool);
size_t hm_guest_registry_running_count();
bool hm_guest_registry_detach_surface(uint64_t, bool preserveSession=false);
bool hm_guest_registry_surface_attached(uint64_t);
bool hm_guest_registry_present_iosurface_gpu(uint64_t handle, uint32_t swapId, uint32_t surfaceId, bool directScanout);
bool hm_guest_registry_present_iosurface_gpu_ex(
    uint64_t handle, uint32_t swapId, uint32_t surfaceId,
    const uint32_t *overlaySurfaceIds, size_t overlayCount, bool directScanout);
bool hm_guest_registry_present_bgra(
    uint64_t handle, const uint8_t *pixels, size_t len,
    uint32_t width, uint32_t height, uint32_t bytesPerRow);
uint64_t hm_guest_registry_create_projected_window(const HmGuestSurfaceOptions &surface);
bool hm_guest_registry_destroy_projected_window(uint64_t handle);
bool hm_guest_registry_set_interface_style(uint64_t, int32_t);
void hm_guest_registry_safe_area(uint64_t,double,double,double,double);

// Liquid Glass opt-out switch (host Settings tab, default OFF). When false
// the guest render path strips glass/backdrop filters from the layer tree
// so QuartzCore never builds the multi-pass effect chain.
extern std::atomic<bool> hm_liquidGlassEnabled;
