#include "logging_kit.h"

#include <atomic>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <string>
#include <sys/mman.h>
#include <unistd.h>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
extern "C" void hm_logd_record_c(
    uint32_t pid,
    uint8_t os_log_type,
    const char *process,
    const char *subsystem,
    const char *message);

namespace hm::probe::kits {
namespace {

PerGuestState<bool> gInstalled;
std::atomic<unsigned> gLogCount {0};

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

bool SafeReadCString(uint64_t addr, char *out, size_t cap)
{
    if (!addr || !out || cap < 2) return false;
    out[0] = '\0';
    const auto *guest = activeGuest ? activeGuest : CurrentSession().g_activeGuest;
    if (!guest) return false;
    size_t i = 0;
    for (; i + 1 < cap; ++i) {
        uint8_t b = 0;
        if (hm_guest_copy_in(guest, addr + i, &b, 1) != 0) return i > 0;
        if (b == 0) break;
        out[i] = (b >= 32 && b < 127) || b == '\n' || b == '\t' ? static_cast<char>(b) : '?';
    }
    out[i] = '\0';
    return i > 0;
}

void HookOsLogErrorImpl(void *, void *, uint8_t type, const char *format, uint8_t *buf, uint32_t size)
{
    GuestX18Guard guard;
    if (gLogCount.fetch_add(1, std::memory_order_relaxed) >= 2000) return;
    char fmtBuf[256] {};
    SafeReadCString(reinterpret_cast<uint64_t>(format), fmtBuf, sizeof(fmtBuf));
    std::string decoded;
    if (buf && size >= 2) {
        const uint8_t count = buf[1];
        uint32_t off = 2;
        for (uint8_t i = 0; i < count && off + 2 <= size; ++i) {
            const uint8_t flags = buf[off];
            const uint8_t itemSize = buf[off + 1];
            off += 2;
            if (off + itemSize > size) break;
            // os_log string pointer item: type bits (flags >> 4) == 2 (string) or size == 8 readable C string
            if (itemSize == 8) {
                uint64_t val = 0;
                std::memcpy(&val, buf + off, 8);
                char strBuf[512] {};
                if (((flags >> 4) == 2 || (flags >> 4) == 0) && val > 0x100000ULL &&
                    SafeReadCString(val, strBuf, sizeof(strBuf))) {
                    if (!decoded.empty()) decoded += " | ";
                    decoded += strBuf;
                } else if ((flags >> 4) == 4 && val > 0x100000ULL) {
                    GuestSceneCalls calls;
                    void *obj = reinterpret_cast<void *>(val);
                    std::string s = GuestStringToUtf8(calls, obj);
                    if (s.empty()) {
                        void *desc = calls.callObject(obj, "description");
                        if (desc) s = GuestStringToUtf8(calls, desc);
                    }
                    if (!decoded.empty()) decoded += " | ";
                    if (!s.empty()) {
                        decoded += s;
                    } else {
                        char numBuf[32];
                        std::snprintf(numBuf, sizeof(numBuf), "0x%llx", (unsigned long long)val);
                        decoded += numBuf;
                    }
                } else {
                    char numBuf[32];
                    std::snprintf(numBuf, sizeof(numBuf), "0x%llx", (unsigned long long)val);
                    if (!decoded.empty()) decoded += " | ";
                    decoded += numBuf;
                }
            } else if (itemSize == 4) {
                uint32_t val = 0;
                std::memcpy(&val, buf + off, 4);
                char numBuf[32];
                std::snprintf(numBuf, sizeof(numBuf), "%u", val);
                if (!decoded.empty()) decoded += " | ";
                decoded += numBuf;
            }
            off += itemSize;
        }
    }
    OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosOsLog",
        "os_log_error(type=%{public}u): fmt=\"%{public}s\" args=\"%{public}s\"",
        unsigned(type), fmtBuf, decoded.c_str());
    std::string combined = fmtBuf;
    if (!decoded.empty()) {
        combined += " | ";
        combined += decoded;
    }
    const uint32_t gpid = static_cast<uint32_t>(CurrentSession().logicalPid);
    const char *gproc = CurrentSession().customArgv.empty() ? "" : CurrentSession().customArgv[0].c_str();
    hm_logd_record_c(gpid, type, gproc, "os_log", combined.c_str());
}

// On Darwin arm64 ABI, variadic args are passed on the stack at [sp + 0], which
// corresponds to the 9th parameter (after x0..x7) under OHOS arm64 AAPCS64.
void HookSyslog(int priority, const char *format,
                uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t,
                uint64_t darwinArg0)
{
    GuestX18Guard guard;
    if (gLogCount.fetch_add(1, std::memory_order_relaxed) >= 2000) return;
    char fmtBuf[256] {};
    SafeReadCString(reinterpret_cast<uint64_t>(format), fmtBuf, sizeof(fmtBuf));
    char argBuf[512] {};
    if (std::strstr(fmtBuf, "%s") != nullptr && darwinArg0 > 0x100000ULL) {
        SafeReadCString(darwinArg0, argBuf, sizeof(argBuf));
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosOsLog",
        "syslog(pri=%{public}d): fmt=\"%{public}s\" arg0=\"%{public}s\"",
        priority, fmtBuf, argBuf);
    std::string combined = fmtBuf;
    if (argBuf[0]) {
        combined += " | ";
        combined += argBuf;
    }
    const uint8_t osType = (priority & 7) <= 2 ? 0x11 : ((priority & 7) == 3 ? 0x10 : 0x00);
    const uint32_t gpid = static_cast<uint32_t>(CurrentSession().logicalPid);
    const char *gproc = CurrentSession().customArgv.empty() ? "" : CurrentSession().customArgv[0].c_str();
    hm_logd_record_c(gpid, osType, gproc, "syslog", combined.c_str());
}

void HookNSLog(void *nsFmt, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t)
{
    GuestX18Guard guard;
    if (gLogCount.fetch_add(1, std::memory_order_relaxed) >= 2000) return;
    if (!nsFmt) return;
    GuestSceneCalls calls;
    std::string text = GuestStringToUtf8(calls, nsFmt);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosOsLog", "NSLog: %{public}s", text.c_str());
    const uint32_t gpid = static_cast<uint32_t>(CurrentSession().logicalPid);
    const char *gproc = CurrentSession().customArgv.empty() ? "" : CurrentSession().customArgv[0].c_str();
    hm_logd_record_c(gpid, 0x00, gproc, "NSLog", text.c_str());
}

bool HookOsLogTypeEnabled(void *, uint8_t type)
{
    // OS_LOG_TYPE_DEFAULT=0, INFO=1, DEBUG=2, ERROR=16, FAULT=17.
    return type == 0 || type == 16 || type == 17;
}

int PatchGotInImage(const MachHeader64 *hdr, intptr_t slide,
                    uint64_t targetOsLogErr, uint64_t targetOsLogImpl, uint64_t targetOsLogEnabled,
                    uint64_t targetSyslog, uint64_t targetNSLog)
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
                        if (targetOsLogErr && stripped == targetOsLogErr) {
                            replacement = reinterpret_cast<void *>(&HookOsLogErrorImpl);
                        } else if (targetOsLogImpl && stripped == targetOsLogImpl) {
                            replacement = reinterpret_cast<void *>(&HookOsLogErrorImpl);
                        } else if (targetOsLogEnabled && stripped == targetOsLogEnabled) {
                            replacement = reinterpret_cast<void *>(&HookOsLogTypeEnabled);
                        } else if (targetSyslog && stripped == targetSyslog) {
                            replacement = reinterpret_cast<void *>(&HookSyslog);
                        } else if (targetNSLog && stripped == targetNSLog) {
                            replacement = reinterpret_cast<void *>(&HookNSLog);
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

PerGuestState<void *> gOrigPresentVC;
PerGuestState<void *> gOrigWkLoadReq;
PerGuestState<void *> gOrigWkLoadFile;
PerGuestState<void *> gOrigWkLoadHtml;
PerGuestState<void *> gOrigOpenUrl;

void HookPresentViewController(void *self, void *sel, void *vc, bool animated, void *completion)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    const char *vcCls = vc ? calls.getClassName(calls.getObjectClass(vc)) : "nil";
    const char *selfCls = self ? calls.getClassName(calls.getObjectClass(self)) : "nil";
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosOsLog",
        "UIViewController.presentViewController: self=%{public}s vc=%{public}s animated=%{public}d",
        selfCls ? selfCls : "?", vcCls ? vcCls : "?", animated ? 1 : 0);
    if (void *orig = gOrigPresentVC.current()) {
        using Fn = void (*)(void *, void *, void *, bool, void *);
        SyncCurrentGuestX18();
        reinterpret_cast<Fn>(orig)(self, sel, vc, animated, completion);
    }
}

void *HookWkLoadRequest(void *self, void *sel, void *req)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    std::string urlStr;
    if (req) {
        void *urlObj = calls.callObject(req, "URL");
        void *absStr = urlObj ? calls.callObject(urlObj, "absoluteString") : nullptr;
        if (absStr) urlStr = GuestStringToUtf8(calls, absStr);
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosOsLog",
        "WKWebView.loadRequest: url=%{public}s", urlStr.c_str());
    if (void *orig = gOrigWkLoadReq.current()) {
        using Fn = void *(*)(void *, void *, void *);
        SyncCurrentGuestX18();
        return reinterpret_cast<Fn>(orig)(self, sel, req);
    }
    return nullptr;
}

void *HookWkLoadFileURL(void *self, void *sel, void *urlObj, void *readUrl)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    std::string urlStr;
    if (urlObj) {
        void *absStr = calls.callObject(urlObj, "absoluteString");
        if (absStr) urlStr = GuestStringToUtf8(calls, absStr);
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosOsLog",
        "WKWebView.loadFileURL: url=%{public}s", urlStr.c_str());
    if (void *orig = gOrigWkLoadFile.current()) {
        using Fn = void *(*)(void *, void *, void *, void *);
        SyncCurrentGuestX18();
        return reinterpret_cast<Fn>(orig)(self, sel, urlObj, readUrl);
    }
    return nullptr;
}

void *HookWkLoadHTML(void *self, void *sel, void *htmlObj, void *baseUrl)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    std::string html = htmlObj ? GuestStringToUtf8(calls, htmlObj) : "";
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosOsLog",
        "WKWebView.loadHTMLString: len=%{public}zu", html.size());
    if (void *orig = gOrigWkLoadHtml.current()) {
        using Fn = void *(*)(void *, void *, void *, void *);
        SyncCurrentGuestX18();
        return reinterpret_cast<Fn>(orig)(self, sel, htmlObj, baseUrl);
    }
    return nullptr;
}

void HookAppOpenURL(void *self, void *sel, void *urlObj, void *opts, void *completion)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    std::string urlStr;
    if (urlObj) {
        void *absStr = calls.callObject(urlObj, "absoluteString");
        if (absStr) urlStr = GuestStringToUtf8(calls, absStr);
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosOsLog",
        "UIApplication.openURL: url=%{public}s", urlStr.c_str());
    if (void *orig = gOrigOpenUrl.current()) {
        using Fn = void (*)(void *, void *, void *, void *, void *);
        SyncCurrentGuestX18();
        reinterpret_cast<Fn>(orig)(self, sel, urlObj, opts, completion);
    }
}

} // namespace

void ResetLoggingKit()
{
    gInstalled.eraseCurrent();
    gOrigPresentVC.eraseCurrent();
    gOrigWkLoadReq.eraseCurrent();
    gOrigWkLoadFile.eraseCurrent();
    gOrigWkLoadHtml.eraseCurrent();
    gOrigOpenUrl.eraseCurrent();
    gLogCount.store(0, std::memory_order_relaxed);
}

bool InstallLoggingKit(GuestSceneCalls &calls)
{
    if (gInstalled.current()) return false;
    auto swizzleTrace = [&](const char *clsName, const char *selName, void *hook, PerGuestState<void *> &origOut) {
        void *cls = calls.getClass(clsName);
        if (!cls) return;
        void *orig = SwizzleInstanceMethod(calls, cls, selName, hook);
        if (orig && !origOut.current()) {
            origOut.current() = orig;
        }
    };
    swizzleTrace("UIViewController", "presentViewController:animated:completion:",
        reinterpret_cast<void *>(&HookPresentViewController), gOrigPresentVC);
    swizzleTrace("WKWebView", "loadRequest:",
        reinterpret_cast<void *>(&HookWkLoadRequest), gOrigWkLoadReq);
    swizzleTrace("WKWebView", "loadFileURL:allowingReadAccessToURL:",
        reinterpret_cast<void *>(&HookWkLoadFileURL), gOrigWkLoadFile);
    swizzleTrace("WKWebView", "loadHTMLString:baseURL:",
        reinterpret_cast<void *>(&HookWkLoadHTML), gOrigWkLoadHtml);
    swizzleTrace("UIApplication", "openURL:options:completionHandler:",
        reinterpret_cast<void *>(&HookAppOpenURL), gOrigOpenUrl);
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

    const uint64_t targetOsLogErr = hm_pac_strip_instruction(
        reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "_os_log_error_impl")));
    const uint64_t targetOsLogImpl = hm_pac_strip_instruction(
        reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "_os_log_impl")));
    const uint64_t targetOsLogEnabled = hm_pac_strip_instruction(
        reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "os_log_type_enabled")));
    const uint64_t targetSyslog = hm_pac_strip_instruction(
        reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "syslog")));
    const uint64_t targetNSLog = hm_pac_strip_instruction(
        reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "NSLog")));

    const uint32_t count = imgCountFn();
    int totalPatched = 0;
    for (uint32_t i = 0; i < count; ++i) {
        const char *name = imgNameFn(i);
        if (!name) continue;
        // Patch app executable and embedded Frameworks (e.g. Flutter.framework) without touching dyld shared cache.
        if (std::strstr(name, ".app/") == nullptr) {
            continue;
        }
        const int n = PatchGotInImage(imgHdrFn(i), imgSlideFn(i),
            targetOsLogErr, targetOsLogImpl, targetOsLogEnabled,
            targetSyslog, targetNSLog);
        if (n > 0) {
            totalPatched += n;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosOsLog",
                "Patched %{public}d log GOT entries in %{public}s", n, name);
        }
    }
    gInstalled.current() = true;
    return totalPatched > 0;
}

} // namespace hm::probe::kits
#endif
