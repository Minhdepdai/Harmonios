#ifndef HM_LITE_FFI_H
#define HM_LITE_FFI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Status codes returned by HarmoniosLite C-ABI functions. */
#define HM_LITE_OK                0
#define HM_LITE_ERR_INVALID_ARG  -1
#define HM_LITE_ERR_NOT_INIT     -2
#define HM_LITE_ERR_IO           -3
#define HM_LITE_ERR_NOT_FOUND    -4
#define HM_LITE_ERR_BUF_TOO_SMALL -5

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

/**
 * Initializes the global standalone HarmoniosLite session once per iOS app process.
 * MUST be called AFTER eager Vulkan device prewarm to avoid VA reservation collisions.
 *
 * @param config      Pointer to HmLiteSessionConfig.
 * @param out_handle  Output session handle (non-zero on success).
 * @return HM_LITE_OK (0) on success, or a negative HM_LITE_ERR_* code.
 */
int32_t hm_lite_init_session(const HmLiteSessionConfig* config, uint64_t* out_handle);

/**
 * Simplified two-argument session initializer for standalone tests/tools.
 *
 * @param bundle_id  NUL-terminated iOS bundle identifier (e.g. "com.example.app").
 * @param data_root  NUL-terminated writable guest-data root path.
 * @return HM_LITE_OK (0) on success, or a negative HM_LITE_ERR_* code.
 */
int32_t hm_lite_init_session_simple(const char* bundle_id, const char* data_root);

/**
 * Attaches an OHNativeWindow (from XComponent surfaceId) to an active session.
 */
int32_t hm_lite_attach_surface(
    uint64_t handle,
    void* native_window,
    const char* surface_id,
    uint32_t width,
    uint32_t height,
    float dpr,
    float ppi
);

/**
 * Forwards a touch event (already scaled to render surface coordinates) to the guest.
 */
int32_t hm_lite_send_touch(
    uint64_t handle,
    int32_t action,
    int32_t pointer_id,
    float x,
    float y,
    int64_t timestamp_ns
);

typedef struct HmLiteTouchEvent {
    int32_t kind;
    int32_t pointer_id;
    double x;
    double y;
    uint64_t timestamp_ns;
} HmLiteTouchEvent;

/**
 * Pops the next coalesced touch event from the runtime TouchQueue.
 * Returns 1 if an event was written, 0 if empty, or negative HM_LITE_ERR_*.
 */
int32_t hm_lite_pop_touch(uint64_t handle, HmLiteTouchEvent* out_event);

/**
 * Populates live FPS / memory metrics from the Rust runtime.
 */
int32_t hm_lite_get_hud_stats(HmLiteHudStats* out_stats);

/**
 * Triggers safe clean-page reclaim (MADV_DONTNEED) when the host Ability enters background.
 *
 * @return Number of 16 KiB pages reclaimed >= 0, or a negative HM_LITE_ERR_* code.
 */
int32_t hm_lite_on_background(uint64_t handle);

/**
 * Parses and maps an ARM64 Mach-O guest executable into the session's LiteDataPager.
 */
int32_t hm_lite_load_guest_image(
    uint64_t handle,
    const char* binary_path,
    uint64_t* out_entry_vm,
    uint64_t* out_mapped_span
);

/**
 * Opens a split dyld_shared_cache and registers its mappings in LiteDataPager.
 */
int32_t hm_lite_load_shared_cache(
    uint64_t handle,
    const char* cache_path,
    uint64_t* out_dyld_entry
);

/**
 * Handles a guest SIGSEGV/SIGBUS page fault via LiteDataPager.
 * Returns HM_LITE_OK (0) if handled, or HM_LITE_ERR_NOT_FOUND (-4).
 */
int32_t hm_lite_handle_page_fault(uint64_t fault_addr);

typedef struct HmLiteMachoSegment {
    uint64_t vm_address;
    uint64_t vm_size;
    uint64_t file_offset;
    uint64_t file_size;
    uint32_t protection;
    uint32_t _pad;
} HmLiteMachoSegment;

/**
 * Routes a Darwin BSD/Mach syscall trapped via brk #0x80 through the active session.
 */
int64_t hm_lite_dispatch_session_syscall(uint32_t sysno, const uint64_t* args, size_t argc);

/**
 * Parses Mach-O, strips PAC, patches svc #0x80 -> brk #0x80, and resolves fixups.
 */
int32_t hm_lite_prepare_macho_image(
    uint64_t handle,
    const char* binary_path,
    int64_t slide,
    void** out_prepared,
    uint64_t* out_entry_vm,
    uint64_t* out_header_vm,
    size_t* out_seg_count
);

int32_t hm_lite_prepared_macho_segment(
    const void* prepared,
    size_t index,
    HmLiteMachoSegment* out_seg,
    const uint8_t** out_bytes_ptr,
    size_t* out_bytes_len
);

void hm_lite_free_prepared_macho(void* prepared);

/**
 * Registers live ARM64 objc_msgSend asm thunks into the session's SymbolResolver.
 */
void hm_lite_register_objc_thunks(
    uint64_t msg_send,
    uint64_t msg_send_super,
    uint64_t msg_send_super2,
    uint64_t msg_send_stret
);

/**
 * Looks up an in-process Mach/bootstrap service port by name.
 *
 * @param service_name  NUL-terminated Mach service name (e.g. "com.apple.cfprefsd.daemon").
 * @return Non-zero Mach port handle on success, or 0 if unavailable.
 */
uint32_t hm_lite_bootstrap_lookup(const char* service_name);

/**
 * Stores a string preference value under (domain, key).
 *
 * @return HM_LITE_OK (0) on success, or a negative HM_LITE_ERR_* code.
 */
int32_t hm_lite_prefs_set(const char* domain, const char* key, const char* value);

/**
 * Reads a string preference value for (domain, key) into out_buf (NUL-terminated).
 *
 * @return Number of bytes written (excluding NUL) >= 0 on success,
 *         or a negative HM_LITE_ERR_* code.
 */
int32_t hm_lite_prefs_get(
    const char* domain,
    const char* key,
    char* out_buf,
    size_t out_buf_len
);

/**
 * Stores a keychain secret under (account, service).
 *
 * @return HM_LITE_OK (0) on success, or a negative HM_LITE_ERR_* code.
 */
int32_t hm_lite_keychain_set(const char* account, const char* service, const char* secret);

/**
 * Retrieves a keychain secret for (account, service) into out_buf (NUL-terminated).
 *
 * @return Number of bytes written (excluding NUL) >= 0 on success,
 *         or a negative HM_LITE_ERR_* code.
 */
int32_t hm_lite_keychain_get(
    const char* account,
    const char* service,
    char* out_buf,
    size_t out_buf_len
);

/**
 * Clamps a requested compute workgroup (tx, ty, tz) to the active GPU's
 * hardware limits (e.g., Maleoon max 512 invocations).
 */
void hm_lite_gpu_clamp_workgroup(
    uint32_t tx,
    uint32_t ty,
    uint32_t tz,
    uint32_t* out_x,
    uint32_t* out_y,
    uint32_t* out_z
);

/**
 * Returns true if the active GPU supports lazily allocated (memoryless) render targets.
 */
bool hm_lite_gpu_supports_memoryless(void);

/**
 * Direct C-ABI Darwin BSD/Mach syscall dispatch target for static GOT/stub patching.
 *
 * @param router  Opaque pointer to a DarwinSyscallRouter instance.
 * @param sysno   Darwin BSD syscall number or Mach trap identifier.
 * @param args    Pointer to `argc` 64-bit syscall arguments (may be NULL if argc == 0).
 * @param argc    Number of 64-bit arguments in `args`.
 * @return Non-negative syscall result on success, or negative Darwin errno on failure.
 */
int64_t hm_lite_dispatch_syscall(
    void* router,
    uint32_t sysno,
    const uint64_t* args,
    size_t argc
);

/**
 * Direct C-ABI os_unfair_lock wait target for static GOT/stub patching.
 *
 * @param addr        Pointer to the 32-bit lock word.
 * @param expected    Expected lock-word value before blocking.
 * @param timeout_us  Timeout in microseconds (0 = wait indefinitely).
 * @return Remaining waiters >= 0 on success, or negative Darwin errno on failure.
 */
int32_t hm_lite_unfair_lock_wait(const uint32_t* addr, uint32_t expected, uint32_t timeout_us);

/**
 * Direct C-ABI os_unfair_lock wake target for static GOT/stub patching.
 *
 * @param addr      Pointer to the 32-bit lock word.
 * @param wake_all  If true, wake all waiting threads; otherwise wake one waiter.
 * @return Number of woken threads >= 0 on success, or negative Darwin errno on failure.
 */
int32_t hm_lite_unfair_lock_wake(const uint32_t* addr, bool wake_all);

/**
 * Pre-faults up to `count` configured dyld_shared_cache hot page clusters in a
 * single batched pass at launch.
 *
 * @param count  Maximum number of HotClusterEntry items to pre-fault.
 * @return Total number of 16 KiB pages newly faulted.
 */
size_t hm_lite_prefault_hot_clusters(size_t count);

#ifdef __cplusplus
}
#endif

#endif /* HM_LITE_FFI_H */
