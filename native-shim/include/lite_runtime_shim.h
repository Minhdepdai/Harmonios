#ifndef HARMONIOS_LITE_RUNTIME_SHIM_H
#define HARMONIOS_LITE_RUNTIME_SHIM_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
#include <vector>
extern "C" {
#endif

// ---------------------------------------------------------------------------
// Rust Core FFI Contract (liblite_runtime.a)
// ---------------------------------------------------------------------------

typedef struct HmLiteSessionConfig {
    const char* bundle_id;
    const char* app_root;
    const char* shared_cache_path;
    const char* ios_root_path;
    float render_scale;
    uint32_t width;
    uint32_t height;
    float dpr;
    float ppi;
} HmLiteSessionConfig;

typedef struct HmLiteHudStats {
    float fps;
    uint32_t rss_mb;
    uint32_t mem_avail_mb;
    uint32_t swap_used_mb;
    uint32_t procs;
} HmLiteHudStats;

// Touch action constants matching ArkUI TouchType mapping
enum HmLiteTouchAction {
    HM_TOUCH_DOWN = 0,
    HM_TOUCH_UP = 1,
    HM_TOUCH_MOVE = 2,
    HM_TOUCH_CANCEL = 3,
};

// Initializes a standalone iOS app session in the single-process runtime.
// MUST be called AFTER eager Vulkan device prewarm to avoid VA reservation collisions.
int32_t hm_lite_init_session(const HmLiteSessionConfig* config, uint64_t* out_handle);

// Attaches an OHNativeWindow (from XComponent surfaceId) to an active session.
int32_t hm_lite_attach_surface(
    uint64_t handle,
    void* native_window,
    const char* surface_id,
    uint32_t width,
    uint32_t height,
    float dpr,
    float ppi);

// Forwards a touch event (already scaled to render surface coordinates) to the guest.
int32_t hm_lite_send_touch(
    uint64_t handle,
    int32_t action,
    int32_t pointer_id,
    float x,
    float y,
    int64_t timestamp_ns);

// Populates live FPS / memory metrics from the Rust runtime.
int32_t hm_lite_get_hud_stats(HmLiteHudStats* out_stats);

// Handles a SIGSEGV/SIGBUS guest page fault via LiteDataPager (0 = handled).
int32_t hm_lite_handle_page_fault(uint64_t fault_addr);

// Parses and maps an ARM64 Mach-O guest executable into LiteDataPager.
int32_t hm_lite_load_guest_image(
    uint64_t handle,
    const char* binary_path,
    uint64_t* out_entry_vm,
    uint64_t* out_mapped_span);

// Installs SIGSEGV/SIGBUS fault handler and launches guest entry on a dedicated QoS thread.
int32_t hm_lite_install_fault_handler(void);
int32_t hm_lite_exec_guest_thread(uint64_t handle, const char* binary_path);

// Registers native ARM64 ObjC dispatch thunks into LiteSession's SymbolResolver.
void hm_lite_register_objc_thunks(
    uint64_t msg_send,
    uint64_t msg_send_super,
    uint64_t msg_send_super2,
    uint64_t msg_send_stret);

// Native ARM64 asm dispatch thunks (objc_msg_send.S).
void* hm_lite_objc_msgSend(void* obj, const char* sel, ...);
void* hm_lite_objc_msgSendSuper(void* super_info, const char* sel, ...);
void* hm_lite_objc_msgSendSuper2(void* super_info, const char* sel, ...);
void* hm_lite_objc_msgSend_stret(void* obj, const char* sel, ...);

#ifdef __cplusplus
}  // extern "C"

namespace harmonios_lite {

// Kirin 9000S CPU topology (4 little [0..3], 8 perf [4..11] including 2 prime [10..11])
struct CpuTopology {
    std::vector<int> little;
    std::vector<int> perf;
    std::vector<int> prime;
    int total_cpus = 0;
    bool is_kirin_9000s = false;
};

enum class ThreadRole : int {
    Render = 0,
    Ui = 1,
    VSync = 2,
    Reclaim = 3,
};

// Detects Kirin 9000S core clusters (cached once per process).
const CpuTopology& detect_kirin9000s_topology();

// Calls OH_QoS_SetThreadQoS(qos_level) dynamically via libqos.so.
bool set_oh_qos_level(int qos_level);

// Applies OH_QoS_SetThreadQoS(5) + perf affinity for Render/UI/VSync,
// or OH_QoS_SetThreadQoS(0) + littleSet affinity for background Reclaim.
bool apply_thread_qos(ThreadRole role);

// Pins current thread to littleSet at QoS(0) and drops clean pages via MADV_DONTNEED.
// Returns the byte count advised, or 0 on failure.
size_t reclaim_clean_pages(void* addr, size_t len);

// Eagerly initializes a Vulkan instance + physical/logical device BEFORE guest VA
// reservation so Maleoon/Mali driver mappings settle outside the guest VA arena.
bool prewarm_vulkan_device_before_guest_va();

}  // namespace harmonios_lite
#endif

#endif  // HARMONIOS_LITE_RUNTIME_SHIM_H
