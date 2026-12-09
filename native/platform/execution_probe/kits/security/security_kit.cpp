#include "security_kit.h"
#include "../common/kit_common.h"

#include <atomic>
#include <cstdint>
#include <cstring>
#include <sys/mman.h>
#include <unistd.h>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

PerGuestState<bool> gInstalled;
std::atomic<unsigned> gEvalLogs {0};

struct MachHeader64 {
    uint32_t magic;
    uint32_t cputype;
    uint32_t cpusubtype;
    uint32_t filetype;
    uint32_t ncmds;
    uint32_t sizeofcmds;
    uint32_t flags;
    uint32_t reserved;
};

struct LoadCommand {
    uint32_t cmd;
    uint32_t cmdsize;
};

struct SegmentCommand64 {
    uint32_t cmd;
    uint32_t cmdsize;
    char segname[16];
    uint64_t vmaddr;
    uint64_t vmsize;
    uint64_t fileoff;
    uint64_t filesize;
    uint32_t maxprot;
    uint32_t initprot;
    uint32_t nsects;
    uint32_t flags;
};

struct Section64 {
    char sectname[16];
    char segname[16];
    uint64_t addr;
    uint64_t size;
    uint32_t offset;
    uint32_t align;
    uint32_t reloff;
    uint32_t nreloc;
    uint32_t flags;
    uint32_t reserved1;
    uint32_t reserved2;
    uint32_t reserved3;
};

// Apple Security.framework:
//   errSecSuccess = 0
//   kSecTrustResultUnspecified = 4 (trusted by system policy)
int32_t HookSecTrustGetTrustResult(void *trust, uint32_t *outResult)
{
    GuestX18Guard guard;
    if (outResult) *outResult = 4; // kSecTrustResultUnspecified
    if (gEvalLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSecurity",
            "SecTrustGetTrustResult trust=%{public}p -> kSecTrustResultUnspecified", trust);
    }
    return 0; // errSecSuccess
}

int32_t HookSecTrustEvaluate(void *trust, uint32_t *outResult)
{
    GuestX18Guard guard;
    if (outResult) *outResult = 4; // kSecTrustResultUnspecified
    if (gEvalLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSecurity",
            "SecTrustEvaluate trust=%{public}p -> kSecTrustResultUnspecified", trust);
    }
    return 0; // errSecSuccess
}

bool HookSecTrustEvaluateWithError(void *trust, void **outError)
{
    GuestX18Guard guard;
    if (outError) *outError = nullptr;
    if (gEvalLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSecurity",
            "SecTrustEvaluateWithError trust=%{public}p -> true", trust);
    }
    return true;
}

int PatchGotInImage(const MachHeader64 *hdr, intptr_t slide,
                    uint64_t targetGetResult, uint64_t targetEvaluate, uint64_t targetEvaluateWithErr)
{
    if (!hdr || hdr->magic != 0xfeedfacfU) return 0;
    int patched = 0;
    const size_t pageSize = static_cast<size_t>(sysconf(_SC_PAGESIZE));
    const uint8_t *cursor = reinterpret_cast<const uint8_t *>(hdr) + sizeof(MachHeader64);
    for (uint32_t i = 0; i < hdr->ncmds; ++i) {
        const auto *lc = reinterpret_cast<const LoadCommand *>(cursor);
        if (lc->cmd == 0x19 /* LC_SEGMENT_64 */) {
            const auto *seg = reinterpret_cast<const SegmentCommand64 *>(cursor);
            if (std::strncmp(seg->segname, "__DATA", 6) == 0 ||
                std::strncmp(seg->segname, "__AUTH", 6) == 0) {
                const auto *sects = reinterpret_cast<const Section64 *>(cursor + sizeof(SegmentCommand64));
                for (uint32_t s = 0; s < seg->nsects; ++s) {
                    const auto &sec = sects[s];
                    if (std::strncmp(sec.sectname, "__got", 5) != 0 &&
                        std::strncmp(sec.sectname, "__la_symbol_ptr", 15) != 0 &&
                        std::strncmp(sec.sectname, "__auth_got", 10) != 0) {
                        continue;
                    }
                    auto *slots = reinterpret_cast<uint64_t *>(static_cast<uintptr_t>(sec.addr) + slide);
                    const size_t count = sec.size / sizeof(uint64_t);
                    for (size_t k = 0; k < count; ++k) {
                        const uint64_t stripped = hm_pac_strip_instruction(slots[k]);
                        void *replacement = nullptr;
                        if (targetGetResult && stripped == targetGetResult) {
                            replacement = reinterpret_cast<void *>(&HookSecTrustGetTrustResult);
                        } else if (targetEvaluate && stripped == targetEvaluate) {
                            replacement = reinterpret_cast<void *>(&HookSecTrustEvaluate);
                        } else if (targetEvaluateWithErr && stripped == targetEvaluateWithErr) {
                            replacement = reinterpret_cast<void *>(&HookSecTrustEvaluateWithError);
                        }
                        if (!replacement) continue;
                        const uintptr_t pageAddr = reinterpret_cast<uintptr_t>(&slots[k]) & ~(pageSize - 1);
                        mprotect(reinterpret_cast<void *>(pageAddr), pageSize, PROT_READ | PROT_WRITE);
                        slots[k] = reinterpret_cast<uint64_t>(replacement);
                        ++patched;
                    }
                }
            }
        }
        cursor += lc->cmdsize;
    }
    return patched;
}

} // namespace

void ResetSecurityKit()
{
    gInstalled.eraseCurrent();
    gEvalLogs.store(0, std::memory_order_relaxed);
}

bool InstallSecurityKit(GuestSceneCalls &)
{
    if (gInstalled.current()) return false;
    using DlsymFn = void *(*)(void *, const char *);
    using ImageCountFn = uint32_t (*)();
    using ImageHeaderFn = const MachHeader64 *(*)(uint32_t);
    using ImageSlideFn = intptr_t (*)(uint32_t);
    using ImageNameFn = const char *(*)(uint32_t);

    const auto dlsymFn = reinterpret_cast<DlsymFn>(GuestObjcRuntimeSymbol("_dlsym"));
    if (!dlsymFn) return false;
    void *const rtldDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
    const auto imgCountFn = reinterpret_cast<ImageCountFn>(
        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "_dyld_image_count"))));
    const auto imgHdrFn = reinterpret_cast<ImageHeaderFn>(
        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "_dyld_get_image_header"))));
    const auto imgSlideFn = reinterpret_cast<ImageSlideFn>(
        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "_dyld_get_image_vmaddr_slide"))));
    const auto imgNameFn = reinterpret_cast<ImageNameFn>(
        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "_dyld_get_image_name"))));
    if (!imgCountFn || !imgHdrFn || !imgSlideFn || !imgNameFn) return false;

    const uint64_t targetGetResult = hm_pac_strip_instruction(
        reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "SecTrustGetTrustResult")));
    const uint64_t targetEvaluate = hm_pac_strip_instruction(
        reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "SecTrustEvaluate")));
    const uint64_t targetEvaluateWithErr = hm_pac_strip_instruction(
        reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "SecTrustEvaluateWithError")));
    if (!targetGetResult && !targetEvaluate && !targetEvaluateWithErr) return false;

    const uint32_t count = imgCountFn();
    int totalPatched = 0;
    for (uint32_t i = 0; i < count; ++i) {
        const char *name = imgNameFn(i);
        if (!name || std::strstr(name, ".app/") == nullptr) continue;
        const int n = PatchGotInImage(imgHdrFn(i), imgSlideFn(i),
            targetGetResult, targetEvaluate, targetEvaluateWithErr);
        if (n > 0) {
            totalPatched += n;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSecurity",
                "Patched %{public}d SecTrust GOT entries in %{public}s", n, name);
        }
    }
    gInstalled.current() = true;
    return totalPatched > 0;
}

} // namespace hm::probe::kits
#else
namespace hm::probe::kits {
void ResetSecurityKit() {}
bool InstallSecurityKit(GuestSceneCalls &) { return false; }
} // namespace hm::probe::kits
#endif
