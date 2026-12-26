#include "guest_registry.h"
#include "harmonios.h"
#include "../graphics/ca_renderer_state.h"
#include "guest_session_owner.h"
#include "target_image.h"
#include "entry_prologue.h"
#include "execution_probe.h"
#include "execution_probe/process_profile.h"
#include "execution_probe/kits/opengles/opengles_kit.h"
namespace hm::probe::kits { void SetAudioOutputPaused(bool paused); }
#include "../graphics/frame_diagnostics.h"
#include "../graphics/harmony_surface_state.h"
#include "../graphics/ca_context_registry.h"
#include "vpm_daemons.h"
#include "vpm_simulator.h"
#include <atomic>

extern unsigned hm_net_socket_call_count();
extern unsigned hm_net_connect_call_count();

// Rust export (darwin.rs): rewrites the guest bundle's Info.plist with
// UIDesignRequiresCompatibility per the Liquid Glass switch so UIKit and
// SwiftUI select the pre-iOS 26 design before dyld launches the app.
extern "C" int hm_guest_patch_design_compatibility(const char *executable, bool glass_enabled);

// Default ON: iOS 26/27 Liquid Glass uses high-FPS hardware CALayer glass proxies
// so apps get authentic Liquid Glass appearance at 60 FPS unless disabled in Settings.
std::atomic<bool> hm_liquidGlassEnabled{true};
#include <algorithm>
#include <utility>
#include <vector>
#include <cerrno>
#include <iterator>
#include <cstring>
#include <dlfcn.h>
#include "hm_log.h"
#include <fstream>
#include <map>
#include <mutex>
#include <sstream>
#include <thread>
#include <chrono>
#include <sys/stat.h>
#include <unistd.h>
extern "C" bool hm_process_post_scene_event(const HmProcess *);
extern "C" void hm_vpm_register_process(uint32_t pid, uint32_t ppid, uint32_t uid, uint32_t gid, const char *executable);
extern "C" uint64_t hm_metal_objc_device_create();
namespace {
std::string JsonEscape(const std::string &input) {
    std::string out;
    out.reserve(input.size() + 16);
    for (unsigned char c : input) {
        switch (c) {
            case '"': out += "\\\""; break;
            case '\\': out += "\\\\"; break;
            case '\b': out += "\\b"; break;
            case '\f': out += "\\f"; break;
            case '\n': out += "\\n"; break;
            case '\r': out += "\\r"; break;
            case '\t': out += "\\t"; break;
            default:
                if (c < 0x20) {
                    char buf[8];
                    std::snprintf(buf, sizeof(buf), "\\u%04x", unsigned(c));
                    out += buf;
                } else {
                    out += static_cast<char>(c);
                }
        }
    }
    return out;
}

const char *SignalName(int sig) {
    switch (sig) {
        case 4: return "SIGILL";
        case 5: return "SIGTRAP";
        case 6: return "SIGABRT";
        case 7: return "SIGBUS";
        case 8: return "SIGFPE";
        case 11: return "SIGSEGV";
        default: return "SIGNAL";
    }
}

void ResolvePcModule(uint64_t pc, std::string &modulePath, uint64_t &moduleOffset) {
    modulePath.clear();
    moduleOffset = 0;
    if (!pc) return;
    std::ifstream maps("/proc/self/maps");
    std::string line;
    while (std::getline(maps, line)) {
        unsigned long long lo = 0, hi = 0;
        if (std::sscanf(line.c_str(), " %llx-%llx", &lo, &hi) != 2) continue;
        if (pc >= lo && pc < hi) {
            const size_t pathPos = line.find(" /");
            modulePath = pathPos != std::string::npos ? line.substr(pathPos + 1) : "anonymous";
            moduleOffset = pc - lo;
            return;
        }
    }
    modulePath = "unmapped";
}

struct GuestRecord {
    uint64_t id=0;
    const uint8_t *sourceImage=nullptr;
    std::string sourceImageUuid;
    std::shared_ptr<HmGuestSessionOwner> owner;
    std::thread root;
    std::mutex statusMutex,joinMutex;
    HmProbeResult result;
    bool finished=false;
    bool crashed=false;
    std::string crashLogPath;
    std::string crashSummary;
    std::string crashExceptionName;
    std::string crashExceptionReason;
};
struct Registry {
    std::mutex mutex;
    std::map<uint64_t,std::shared_ptr<GuestRecord>> records;
    uint64_t nextId=1000;
};
std::string SourceImageUuid(const HmTargetDescriptor &target) {
    if(target.span<32)return {};
    auto word=[&](size_t at){uint32_t value=0;std::memcpy(&value,target.image+at,4);return value;};
    if(word(0)!=0xfeedfacfU)return {};
    const uint32_t count=word(16),bytes=word(20);
    if(count>4096||uint64_t(bytes)+32>target.span)return {};
    size_t offset=32,limit=32+bytes;
    for(uint32_t i=0;i<count;++i) {
        if(offset+8>limit)return {};
        const uint32_t command=word(offset),size=word(offset+4);
        if(size<8||size>limit-offset)return {};
        if(command==0x1b) {
            if(size<24)return {};
            static const char hex[]="0123456789abcdef";
            std::string result;result.reserve(32);
            for(size_t n=offset+8;n<offset+24;++n) {const uint8_t b=target.image[n];result+=hex[b>>4];result+=hex[b&15];}
            return result;
        }
        offset+=size;
    }
    return {};
}
Registry &Sessions() {static auto *registry=new Registry;return *registry;}
std::shared_ptr<GuestRecord> Find(uint64_t id) {
    auto &registry=Sessions();std::lock_guard<std::mutex> lock(registry.mutex);
    auto at=registry.records.find(id);return at==registry.records.end()?nullptr:at->second;
}
std::string DeriveHostFilesDir(const std::string &dataRoot, const std::string &sysroot) {
    const auto gdPos = dataRoot.find("/guest-data/");
    if (gdPos != std::string::npos) return dataRoot.substr(0, gdPos);
    if (!sysroot.empty()) {
        const auto slash = sysroot.rfind('/');
        return slash != std::string::npos ? sysroot.substr(0, slash) : sysroot;
    }
    return {};
}
void EnsureDirRecursive(const std::string &path) {
    if (path.empty()) return;
    std::string cur;
    cur.reserve(path.size());
    for (size_t i = 0; i < path.size(); ++i) {
        cur.push_back(path[i]);
        if (path[i] == '/' && cur.size() > 1) {
            ::mkdir(cur.c_str(), 0755);
        }
    }
    ::mkdir(cur.c_str(), 0755);
}
std::string DeriveFallbackDataRoot(const std::string &executable, const std::string &sysroot) {
    const std::string filesDir = DeriveHostFilesDir({}, sysroot);
    if (filesDir.empty()) return {};
    std::string name = "standalone";
    const auto slash = executable.rfind('/');
    if (slash != std::string::npos && slash + 1 < executable.size()) {
        name = executable.substr(slash + 1);
    }
    for (char &ch : name) {
        if (!(std::isalnum(static_cast<unsigned char>(ch)) || ch == '.' || ch == '-' || ch == '_')) ch = '_';
    }
    return filesDir + "/guest-data/" + name;
}
void EnsureGuestDataContainerDirs(const std::string &dataRoot) {
    if (dataRoot.empty()) return;
    EnsureDirRecursive(dataRoot);
    static const char *const kSubdirs[] = {
        "/Documents",
        "/Library",
        "/Library/Caches",
        "/Library/Preferences",
        "/Library/Application Support",
        "/Library/Keychain",
        "/tmp",
        "/.hm_sys",
    };
    for (const char *sub : kSubdirs) {
        EnsureDirRecursive(dataRoot + sub);
    }
}
bool ReadPersistedLiquidGlassSetting(const std::string &dataRoot, const std::string &sysroot, bool fallback) {
    const std::string filesDir = DeriveHostFilesDir(dataRoot, sysroot);
    if (filesDir.empty()) return fallback;
    std::ifstream in(filesDir + "/harmonios-settings.json", std::ios::in);
    if (!in) return fallback;
    std::string content((std::istreambuf_iterator<char>(in)), std::istreambuf_iterator<char>());
    const auto keyPos = content.find("\"liquidGlassEnabled\"");
    if (keyPos == std::string::npos) return fallback;
    const auto colon = content.find(':', keyPos);
    if (colon == std::string::npos) return fallback;
    size_t i = colon + 1;
    while (i < content.size() && (content[i] == ' ' || content[i] == '\t' || content[i] == '\r' || content[i] == '\n')) ++i;
    if (content.compare(i, 4, "true") == 0) return true;
    if (content.compare(i, 5, "false") == 0) return false;
    return fallback;
}
std::string ExpectedTarget(const HmTargetDescriptor &d,const std::string &path,std::vector<uint8_t> &expected) {
    std::ifstream input(path,std::ios::binary|std::ios::ate);
    if(!input||input.tellg()<8||input.tellg()>(512LL<<20))return "guest-original-file";
    expected.resize(static_cast<size_t>(input.tellg()));input.seekg(0);
    if(!input.read(reinterpret_cast<char *>(expected.data()),expected.size()))return "guest-original-read";
    uint64_t previousPc=0;
    auto *sites=static_cast<const HmTargetSwiftVwtAddressSite *>(d.swiftVwtAddressSites);
    for(size_t i=0;i<d.swiftVwtAddressSiteCount;++i) {
        const auto &site=sites[i];
        if(site.pc<=previousPc||site.pc<4||site.pc>d.span-4||site.fileOffset<4||site.fileOffset>expected.size()-4)return "guest-swift-site-range";
        uint32_t words[2] {};std::memcpy(words,expected.data()+site.fileOffset-4,sizeof(words));
        const auto table=site.metadataLoad&31,metadata=(site.metadataLoad>>5)&31;
        if(words[0]!=site.metadataLoad||words[1]!=site.operation||
           (site.metadataLoad&0xffe00c00U)!=0xf8400000U||((site.metadataLoad>>12)&0x1ff)!=0x1f8||
           (site.operation&0xffc00000U)!=0x91000000U||((site.operation>>10)&0xfff)!=64||
           ((site.operation>>5)&31)!=table||table==31||metadata==31||metadata==table||(site.operation&31)==31)
            return "guest-swift-site-mismatch";
        std::memcpy(expected.data()+site.fileOffset,&d.swiftVwtAddressBrk,4);previousPc=site.pc;
    }
    if(d.entryOffset>expected.size()-4)return "guest-entry-range";
    uint32_t word=0;std::memcpy(&word,expected.data()+d.entryOffset,4);
    if(word!=d.entryOriginalWord||d.entryReplayKind!=HmEntryReplayKindForInstruction(word))return "guest-entry-mismatch";
    if(d.entryWitnessInstalled) {
        if(!HmEntryPrologueSupported(word))return "guest-entry-unsupported";
        std::memcpy(expected.data()+d.entryOffset,&d.entryWitnessInstruction,4);
    }
    return {};
}
}
namespace {
static std::string NormalizeLexicalPath(const std::string &path)
{
    if (path.empty() || path[0] != '/') return path;
    std::vector<std::string> parts;
    size_t i = 0;
    while (i < path.size()) {
        while (i < path.size() && path[i] == '/') ++i;
        if (i >= path.size()) break;
        size_t j = i;
        while (j < path.size() && path[j] != '/') ++j;
        std::string seg = path.substr(i, j - i);
        if (seg == "..") {
            if (!parts.empty()) parts.pop_back();
        } else if (seg != ".") {
            parts.push_back(std::move(seg));
        }
        i = j;
    }
    std::string out;
    for (const auto &p : parts) {
        out.push_back('/');
        out.append(p);
    }
    return out.empty() ? "/" : out;
}

uint64_t StartGuestSessionImpl(const HmTargetDescriptor *target,const std::string &rawExecutable,
    const std::string &sysroot,std::string &error,const HmGuestSurfaceOptions *surface,
    bool headless,const std::string &headlessDataRoot) {
    const std::string executable = NormalizeLexicalPath(rawExecutable);
    error.clear();
    if(!hm_target_descriptor_valid(target)||executable.empty()||sysroot.empty()) {error="guest-session-input";return 0;}
    auto &registry=Sessions();
    std::shared_ptr<GuestRecord> staleRecord;
    uint64_t staleId=0;
    {
        std::lock_guard<std::mutex> lock(registry.mutex);
        for(auto &[id,record]:registry.records) {
            if(record->sourceImage==target->image&&record->owner->executable==executable&&record->owner->sysroot==sysroot) {
                std::lock_guard<std::mutex> status(record->statusMutex);
                if(record->finished||record->owner->session.stopRequested.load(std::memory_order_acquire)) {
                    staleId=id;
                    staleRecord=record;
                    break;
                }
                if(!headless && surface) {
                    if(surface->hostedInSimulator) {
                        record->owner->session.hostedInSimulator.store(true, std::memory_order_relaxed);
                    }
                    hm::probe::GuestSessionScope scope(record->owner->session);
                    record->owner->session.hostSurfacePixelRatio = surface->pixelRatio;
                    hm_set_guest_safe_area(surface->top, surface->left, surface->bottom, surface->right);
                    record->owner->session.interfaceStyle.store(surface->interfaceStyle, std::memory_order_relaxed);
                    auto attached = surface->nativeWindow
                        ? hm_harmony_surface_attach_native_window(surface->nativeWindow, surface->width, surface->height)
                        : hm_harmony_surface_attach(surface->id.c_str(), surface->width, surface->height);
                    if(attached.success) {
                        hm_harmony_surface_set_visible(surface->visible);
                        record->owner->session.guestSurfaceNeedsPresent.store(true, std::memory_order_release);
                        record->owner->session.sceneNeedsFrame.store(true, std::memory_order_release);
                        if(record->owner->session.frameSchedule) {
                            hm_frame_schedule_arm_settle(record->owner->session.frameSchedule);
                        }
                        std::lock_guard<std::mutex> evLock(record->owner->session.sceneEventMutex);
                        if(record->owner->session.sceneEventSourceReady.load(std::memory_order_acquire) &&
                           record->owner->session.g_activeProcess) {
                            hm_process_post_scene_event(record->owner->session.g_activeProcess);
                        }
                    }
                }
                return id; // Reopening a live App/Daemon selects its existing address space.
            }
        }
    }
    if(staleRecord) {
        staleRecord->owner->session.stopRequested.store(true, std::memory_order_release);
        hm::probe::CancelGuestSession(staleRecord->owner->session);
        {
            std::lock_guard<std::mutex> join(staleRecord->joinMutex);
            if(staleRecord->root.joinable())staleRecord->root.join();
        }
        {
            std::lock_guard<std::mutex> lock(registry.mutex);
            auto it=registry.records.find(staleId);
            if(it!=registry.records.end()&&it->second==staleRecord)registry.records.erase(it);
        }
        OH_LOG_Print(LOG_APP,LOG_INFO,0x484d,"Harmonios",
            "Reclaimed finished/stopped guest session handle=%{public}llu before relaunch",
            (unsigned long long)staleId);
        staleRecord.reset(); // Unmap old guest views before preparing fresh session.
    }
    std::lock_guard<std::mutex> lock(registry.mutex);
    for(auto &[id,record]:registry.records) {
        if(record->sourceImage==target->image&&record->owner->executable==executable&&record->owner->sysroot==sysroot) {
            std::lock_guard<std::mutex> status(record->statusMutex);
            if(!record->finished&&!record->owner->session.stopRequested.load(std::memory_order_acquire)) {
                return id;
            }
        }
    }
    std::vector<uint8_t> expected;
    error=ExpectedTarget(*target,executable,expected);if(!error.empty())return 0;
    auto record=std::make_shared<GuestRecord>();record->owner=std::make_shared<HmGuestSessionOwner>();
    error=record->owner->Prepare(target,expected.data(),expected.size());if(!error.empty())return 0;
    record->id=registry.nextId++;record->sourceImage=target->image;record->sourceImageUuid=SourceImageUuid(*target);
    auto &owner=*record->owner;owner.executable=executable;owner.sysroot=sysroot;
    owner.session.logicalPid=record->id;owner.session.diagnosticTimeoutSeconds=0;
    owner.session.headless.store(headless, std::memory_order_relaxed);
    if(headless) {
        const bool isAppex =
            executable.find(".appex/") != std::string::npos ||
            (executable.size() > 6 && executable.substr(executable.size() - 6) == "Widget") ||
            (executable.size() > 15 && executable.substr(executable.size() - 15) == "WidgetExtension");
        owner.session.isWidgetExtension.store(isAppex, std::memory_order_relaxed);
        owner.cache.dataRoot = headlessDataRoot;
        owner.session.publishedContextId.store(hm::graphics::hm_ca_context_alloc_id(), std::memory_order_relaxed);
    } else if(surface) {
        owner.cache.dataRoot = surface->dataRoot.empty()
            ? DeriveFallbackDataRoot(executable, sysroot)
            : surface->dataRoot;
        EnsureGuestDataContainerDirs(owner.cache.dataRoot);
        owner.session.hostedInSimulator.store(surface->hostedInSimulator, std::memory_order_relaxed);
        hm::probe::GuestSessionScope scope(owner.session);
        owner.session.hostSurfacePixelRatio=surface->pixelRatio;
        hm_set_guest_safe_area(surface->top,surface->left,surface->bottom,surface->right);
        owner.session.interfaceStyle.store(surface->interfaceStyle, std::memory_order_relaxed);
        auto attached = surface->nativeWindow
            ? hm_harmony_surface_attach_native_window(surface->nativeWindow, surface->width, surface->height)
            : hm_harmony_surface_attach(surface->id.c_str(), surface->width, surface->height);
        if(!attached.success) {error=attached.status;return 0;}
        hm_harmony_surface_set_visible(surface->visible);
    } else {
        // Compatibility for the first three-argument experimental caller.
        auto &legacy=*hm::probe::LegacySession().surface;
        std::lock_guard<std::mutex> lock(legacy.mutex);
        owner.session.surface->window=legacy.window;
        owner.session.surface->width=legacy.width;owner.session.surface->height=legacy.height;
    }
    if (!headless) {
        if (owner.session.customArgv.empty()) {
            owner.session.customArgv = {executable};
        }
        auto ensureEnv = [&](const char *keyPrefix, const char *kv) {
            for (const auto &e : owner.session.customEnvp) {
                if (e.rfind(keyPrefix, 0) == 0) return;
            }
            owner.session.customEnvp.push_back(kv);
        };
        ensureEnv("GIGACAGE_ENABLED=", "GIGACAGE_ENABLED=0");
        ensureEnv("Malloc=", "Malloc=1");
        ensureEnv("JSC_useJIT=", "JSC_useJIT=0");
        ensureEnv("HOME=", "HOME=/HarmoniosData");
        ensureEnv("CFFIXED_USER_HOME=", "CFFIXED_USER_HOME=/HarmoniosData");
        ensureEnv("TMPDIR=", "TMPDIR=/HarmoniosData/tmp/");
        ensureEnv("USER=", "USER=mobile");
        ensureEnv("LOGNAME=", "LOGNAME=mobile");
        const auto profile = hm::probe::ClassifyProcess(executable);
        owner.session.profileFlags.store(profile.flags, std::memory_order_release);
        if (profile.has(hm::probe::kProfNeedsMetalDevice) ||
            !(surface && surface->hostedInSimulator)) {
            owner.session.simNeedsMetalDevice.store(true, std::memory_order_release);
        }
        owner.session.workqueueWorkerCount.store(
            hm::probe::ComputeWorkerCount(profile, false, false),
            std::memory_order_release);
        if (!(surface && surface->hostedInSimulator)) {
            if (!owner.cache.dataRoot.empty()) {
                owner.session.useConfinedDataRoot.store(true, std::memory_order_release);
            }
            owner.session.simNeedsMetalDevice.store(true, std::memory_order_relaxed);
            (void)hm_metal_objc_device_create();
            hm_vpm_register_process(
                static_cast<uint32_t>(owner.session.logicalPid),
                owner.session.parentLogicalPid,
                501,
                501,
                executable.c_str());
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "Harmonios",
                "[TUNE] standalone_session handle=%{public}llu exe=%{public}s dataRoot=%{public}s profile=0x%{public}x",
                (unsigned long long)record->id, executable.c_str(),
                owner.cache.dataRoot.c_str(), profile.flags);
            static std::atomic<bool> sLoggedStandaloneContainerAndEnv{false};
            if (!sLoggedStandaloneContainerAndEnv.exchange(true, std::memory_order_relaxed)) {
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "Harmonios",
                    "[TUNE] standalone_container_and_env=1");
            }
        }
    }
    registry.records.emplace(record->id,record);
    try {
        record->root=std::thread([record] {
            auto &owner=*record->owner;owner.session.rootTid.store(gettid());owner.executionActive=true;
            HmProbeResult result;
            const bool isHeadless = owner.session.headless.load(std::memory_order_relaxed);
            if (!isHeadless) {
                const bool isFullSim = owner.cache.fullSimulatorRoot;
                const char *standaloneGlassEnv = std::getenv("HM_STANDALONE_LIQUID_GLASS");
                const bool glassWanted = isFullSim
                    ? ReadPersistedLiquidGlassSetting(owner.cache.dataRoot, owner.sysroot, true)
                    : (standaloneGlassEnv && standaloneGlassEnv[0] == '1');
                hm_liquidGlassEnabled.store(glassWanted, std::memory_order_relaxed);
                owner.cache.liquidGlassEnabled = glassWanted;
                const int patchResult = hm_guest_patch_design_compatibility(owner.executable.c_str(), glassWanted);
                owner.session.designCompatActive.store(!glassWanted && patchResult == 0,
                    std::memory_order_relaxed);
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "Harmonios",
                    "Liquid Glass launch setting handle=%{public}llu enabled=%{public}d designCompat=%{public}d",
                    (unsigned long long)record->id, glassWanted ? 1 : 0,
                    (!glassWanted && patchResult == 0) ? 1 : 0);
            } else {
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosVPM",
                    "Headless virtual process starting handle=%{public}llu exec=%{public}s ctxId=0x%{public}x",
                    (unsigned long long)record->id, owner.executable.c_str(),
                    owner.session.publishedContextId.load(std::memory_order_relaxed));
            }
        try {result=hm_start_prepared_dyld(owner.cache,owner.descriptor.image,owner.executable,owner.sysroot,owner.session);}
            catch(...) {result.status="guest-root-host-exception";}
            owner.executionActive=false;
            hm::graphics::hm_ca_context_remove_owner(static_cast<uint32_t>(owner.session.logicalPid));
            if (isHeadless) hm::vpm::hm_vpm_notify_daemon_exited(record->id);
            OH_LOG_Print(LOG_APP,LOG_WARN,0x484d,"Harmonios",
                "Managed root finished handle=%{public}llu status=%{public}s signal=%{public}d pc=0x%{public}llx address=0x%{public}llx detail=%{public}s",
                (unsigned long long)record->id,result.status.c_str(),result.signal,
                (unsigned long long)result.faultPc,(unsigned long long)result.faultAddress,
                result.detail.substr(0,2048).c_str());
            // Captured return frames live in message, separately from detail.
            // Keep the bounded chain in its own identity-tagged log record.
            if(result.message.rfind("mach_msg2 send: ",0)==0) {
                // Already captured bytes only: no terminal-time guest reads.
                const auto end=result.message.find(' ',sizeof("mach_msg2 send: ")-1);
                OH_LOG_Print(LOG_APP,LOG_WARN,0x484d,"Harmonios",
                    "Managed root Mach request handle=%{public}llu %{public}s",
                    (unsigned long long)record->id,result.message.substr(0,std::min<size_t>(end,271)).c_str());
            }
            const auto frames=result.message.find("return frames:");
            if(frames!=std::string::npos) OH_LOG_Print(LOG_APP,LOG_WARN,0x484d,"Harmonios",
                "Managed root return frames handle=%{public}llu %{public}s",
                (unsigned long long)record->id,result.message.substr(frames,1024).c_str());

            const bool stopRequested = owner.session.stopRequested.load(std::memory_order_acquire);
            const bool cleanExit = stopRequested || result.status == "passed" || result.status == "execution-cancelled";
            bool crashed = false;
            std::string crashLogPath, crashSummary, crashExcName, crashExcReason;
            if (!cleanExit) {
                crashed = true;
                std::string excFrames;
                uint64_t excTsNs = 0;
                {
                    std::lock_guard<std::mutex> excLock(owner.session.exceptionMutex);
                    crashExcName = owner.session.lastExceptionName;
                    crashExcReason = owner.session.lastExceptionReason;
                    excFrames = owner.session.lastExceptionFrames;
                    excTsNs = owner.session.lastExceptionTimestampNs;
                }
                const int effectiveSignal = result.signal ? result.signal : result.sceneSignal;
                const uint64_t effectiveFaultPc = result.faultPc ? result.faultPc : result.sceneFaultPc;
                const uint64_t effectiveFaultAddr = result.faultAddress ? result.faultAddress : result.sceneFaultPc;
                const uint64_t cacheBase = reinterpret_cast<uintptr_t>(owner.cache.base);
                const uint64_t targetBase = reinterpret_cast<uintptr_t>(owner.descriptor.image);
                const uint64_t cacheOffset = (effectiveFaultPc && cacheBase && effectiveFaultPc >= cacheBase)
                    ? (effectiveFaultPc - cacheBase) : 0;
                const uint64_t appOffset = (effectiveFaultPc && targetBase && effectiveFaultPc >= targetBase &&
                    effectiveFaultPc < targetBase + owner.descriptor.span)
                    ? (effectiveFaultPc - targetBase) : 0;
                std::string pcModule;
                uint64_t pcModuleOffset = 0;
                ResolvePcModule(effectiveFaultPc, pcModule, pcModuleOffset);

                if (!crashExcName.empty()) {
                    crashSummary = crashExcName;
                    if (!crashExcReason.empty()) {
                        crashSummary += ": ";
                        crashSummary += crashExcReason.substr(0, 140);
                    }
                } else if (effectiveSignal > 0) {
                    char buf[256] {};
                    if (appOffset) {
                        std::snprintf(buf, sizeof(buf), "%s(%d) at app+0x%llx",
                            SignalName(effectiveSignal), effectiveSignal, (unsigned long long)appOffset);
                    } else if (cacheOffset) {
                        std::snprintf(buf, sizeof(buf), "%s(%d) at cache+0x%llx",
                            SignalName(effectiveSignal), effectiveSignal, (unsigned long long)cacheOffset);
                    } else {
                        std::snprintf(buf, sizeof(buf), "%s(%d) at 0x%llx",
                            SignalName(effectiveSignal), effectiveSignal, (unsigned long long)effectiveFaultPc);
                    }
                    crashSummary = buf;
                } else {
                    crashSummary = result.status;
                    if (!result.detail.empty()) {
                        crashSummary += ": ";
                        crashSummary += result.detail.substr(0, 120);
                    }
                }

                std::string filesDir, bundleId = "unknown";
                const std::string &dataRoot = owner.cache.dataRoot;
                const auto gdPos = dataRoot.find("/guest-data/");
                if (gdPos != std::string::npos) {
                    filesDir = dataRoot.substr(0, gdPos);
                    bundleId = dataRoot.substr(gdPos + sizeof("/guest-data/") - 1);
                } else if (!owner.sysroot.empty()) {
                    const auto slash = owner.sysroot.rfind('/');
                    filesDir = slash != std::string::npos ? owner.sysroot.substr(0, slash) : owner.sysroot;
                }
                const auto nowMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                    std::chrono::system_clock::now().time_since_epoch()).count();
                if (!filesDir.empty()) {
                    const std::string logDir = filesDir + "/crash-logs";
                    ::mkdir(logDir.c_str(), 0755);
                    std::string safeBundle = bundleId;
                    for (char &ch : safeBundle) {
                        if (!(std::isalnum(static_cast<unsigned char>(ch)) || ch == '.' || ch == '-' || ch == '_')) ch = '_';
                    }
                    crashLogPath = logDir + "/crash-" + std::to_string(nowMs) + "-" + safeBundle + ".json";
                    const std::string latestPath = logDir + "/latest-crash.json";

                    std::ostringstream report;
                    report << "{"
                           << "\"timestampMs\":" << nowMs
                           << ",\"bundleId\":\"" << JsonEscape(bundleId) << "\""
                           << ",\"executable\":\"" << JsonEscape(owner.executable) << "\""
                           << ",\"handle\":" << record->id
                           << ",\"hostPid\":" << getpid()
                           << ",\"status\":\"" << JsonEscape(result.status) << "\""
                           << ",\"signal\":" << effectiveSignal
                           << ",\"signalName\":\"" << SignalName(effectiveSignal) << "\""
                           << ",\"summary\":\"" << JsonEscape(crashSummary) << "\""
                           << ",\"faultPc\":\"0x" << std::hex << effectiveFaultPc << "\""
                           << ",\"faultAddress\":\"0x" << effectiveFaultAddr << "\""
                           << ",\"cacheBase\":\"0x" << cacheBase << "\""
                           << ",\"cacheOffset\":\"0x" << cacheOffset << "\""
                           << ",\"targetBase\":\"0x" << targetBase << "\""
                           << ",\"appOffset\":\"0x" << appOffset << "\""
                           << ",\"pcModule\":\"" << JsonEscape(pcModule) << "\""
                           << ",\"pcModuleOffset\":\"0x" << pcModuleOffset << "\""
                           << std::dec
                           << ",\"syscall\":" << result.syscall
                           << ",\"exceptionName\":\"" << JsonEscape(crashExcName) << "\""
                           << ",\"exceptionReason\":\"" << JsonEscape(crashExcReason) << "\""
                           << ",\"exceptionFrames\":\"" << JsonEscape(excFrames) << "\""
                           << ",\"exceptionTimestampNs\":" << excTsNs
                           << ",\"detail\":\"" << JsonEscape(result.detail.substr(0, 2048)) << "\""
                           << ",\"message\":\"" << JsonEscape(result.message.substr(0, 2048)) << "\""
                           << ",\"unsupportedCalls\":\"" << JsonEscape(result.unsupportedCalls.substr(0, 4096)) << "\""
                           << ",\"requestPath\":\"" << JsonEscape(result.requestPath.substr(0, 512)) << "\""
                           << "}\n";
                    const std::string payload = report.str();
                    auto writeFile = [&](const std::string &path) {
                        std::ofstream outFile(path, std::ios::out | std::ios::trunc);
                        if (outFile) outFile.write(payload.data(), static_cast<std::streamsize>(payload.size()));
                    };
                    writeFile(crashLogPath);
                    writeFile(latestPath);
                }
                OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosCrash",
                    "Guest crashed bundle=%{public}s handle=%{public}llu status=%{public}s signal=%{public}d summary=%{public}s log=%{public}s",
                    bundleId.c_str(), (unsigned long long)record->id, result.status.c_str(),
                    effectiveSignal, crashSummary.c_str(), crashLogPath.c_str());
            }

            std::lock_guard<std::mutex> status(record->statusMutex);
            record->crashed = crashed;
            record->crashLogPath = std::move(crashLogPath);
            record->crashSummary = std::move(crashSummary);
            record->crashExceptionName = std::move(crashExcName);
            record->crashExceptionReason = std::move(crashExcReason);
            record->result=std::move(result);
            record->finished=true;
        });
    } catch(...) {registry.records.erase(record->id);error="guest-root-thread-create";return 0;}
    return record->id;
}
} // namespace

uint64_t hm_guest_registry_start(const HmTargetDescriptor *target,const std::string &executable,
    const std::string &sysroot,std::string &error,const HmGuestSurfaceOptions *surface) {
    if (!sysroot.empty()) {
        const auto slash = sysroot.rfind('/');
        if (slash != std::string::npos && slash > 0) {
            hm::vpm::hm_vpm_load_registry_file(sysroot.substr(0, slash));
        }
    }
    return StartGuestSessionImpl(target, executable, sysroot, error, surface, false, {});
}

uint64_t hm_guest_registry_start_by_target_so(const std::string &targetSoName,
    const std::string &executable,const std::string &sysroot,std::string &error,
    const HmGuestSurfaceOptions *surface) {
    error.clear();
    if (targetSoName.empty() || executable.empty() || sysroot.empty()) {
        error = "guest-session-input";
        return 0;
    }
    dlerror();
    void *soHandle = dlopen(targetSoName.c_str(), RTLD_NOW | RTLD_LOCAL);
    if (!soHandle) {
        const char *dlErr = dlerror();
        error = std::string("target-dlopen-failed:") + (dlErr ? dlErr : "unknown");
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosSim",
            "Failed to dlopen %{public}s: %{public}s", targetSoName.c_str(), error.c_str());
        return 0;
    }
    using DescribeFn = const HmTargetDescriptor *(*)();
    auto describe = reinterpret_cast<DescribeFn>(dlsym(soHandle, "hm_target_descriptor_v1"));
    const HmTargetDescriptor *desc = describe ? describe() : nullptr;
    if (!desc) {
        error = "target-descriptor-missing";
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosSim",
            "Missing hm_target_descriptor_v1 in %{public}s", targetSoName.c_str());
        return 0;
    }
    return hm_guest_registry_start(desc, executable, sysroot, error, surface);
}

uint64_t hm_guest_registry_start_headless(const HmTargetDescriptor *target,const std::string &executable,
    const std::string &sysroot,const std::string &dataRoot,std::string &error) {
    return StartGuestSessionImpl(target, executable, sysroot, error, nullptr, true, dataRoot);
}

bool hm_guest_registry_stop(uint64_t id) {
    auto record=Find(id);if(!record)return false;
    record->owner->session.stopRequested.store(true, std::memory_order_release);
    hm::probe::CancelGuestSession(record->owner->session);
    {
        std::lock_guard<std::mutex> join(record->joinMutex);
        if(record->root.joinable())record->root.join();
    }
    {
        auto &registry=Sessions();std::lock_guard<std::mutex> lock(registry.mutex);
        auto it=registry.records.find(id);
        if(it!=registry.records.end()&&it->second==record)registry.records.erase(it);
    }
    OH_LOG_Print(LOG_APP,LOG_INFO,0x484d,"Harmonios",
        "Reclaimed guest session handle=%{public}llu", (unsigned long long)id);
    return true;
}
bool hm_guest_registry_touch(uint64_t id,int32_t type,double x,double y,int32_t pointerId) {
    auto record=Find(id);if(!record||record->owner->session.stopRequested.load())return false;
    {std::lock_guard<std::mutex> status(record->statusMutex);if(record->finished)return false;}
    return hm::probe::DispatchSessionTouch(record->owner->session,type,x,y,pointerId);
}
bool hm_guest_registry_text_focus(uint64_t id) {
    auto record=Find(id);return record && !record->owner->session.stopRequested.load() &&
        record->owner->session.guestTextFocused.load(std::memory_order_acquire);
}
bool hm_guest_registry_text_input(uint64_t id,int32_t operation,const std::string &text,int32_t count) {
    auto record=Find(id);
    if(!record || operation<0 || operation>5 || text.size()>16384 || count<0 || count>256) return false;
    auto &session=record->owner->session;
    {
        std::lock_guard<std::mutex> lock(session.guestTextMutex);
        if(session.stopRequested.load() || !session.guestTextFocused.load(std::memory_order_acquire)) return false;
        if(session.guestTextEvents.size()>=128) return false;
        session.guestTextEvents.push_back({operation,text,count});
    }
    std::lock_guard<std::mutex> lock(session.sceneEventMutex);
    if(session.sceneEventSourceReady.load(std::memory_order_acquire) && session.g_activeProcess)
        hm_process_post_scene_event(session.g_activeProcess);
    return true;
}
std::string hm_guest_registry_poll_webviews(uint64_t id) {
    if (id == 0) {
        return hm::probe::PollSimulatorWebViewsJson();
    }
    auto record=Find(id);
    if(!record || record->owner->session.stopRequested.load()) return {};
    return hm::probe::PollSessionWebViewsJson(record->owner->session);
}
bool hm_guest_registry_webview_event(uint64_t id, const std::string &type, uint32_t webViewId,
    uint32_t evalId, const std::string &arg1, const std::string &arg2, const std::string &arg3, uint32_t flags) {
    hm::probe::WebViewHostEvent ev;
    ev.type = type;
    ev.webViewId = webViewId;
    ev.evalId = evalId;
    ev.arg1 = arg1;
    ev.arg2 = arg2;
    ev.arg3 = arg3;
    ev.flags = flags;
    if (id == 0) {
        return hm::probe::EnqueueSimulatorWebViewEvent(std::move(ev));
    }
    auto record=Find(id);
    if(!record || record->owner->session.stopRequested.load()) return false;
    return hm::probe::EnqueueSessionWebViewEvent(record->owner->session, std::move(ev));
}
std::string hm_guest_registry_state(uint64_t id,bool sampleRoot) {
    auto record=Find(id);if(!record)return "{\"found\":false}";
    auto &owner=*record->owner;auto &session=owner.session;
    std::lock_guard<std::mutex> status(record->statusMutex);
    const int sampleError=sampleRoot?(owner.executionActive.load()?hm_request_guest_root_sample(session):ESRCH):0;
    const auto sequence=session.sampleSequence.load(std::memory_order_acquire);
    const auto samples=session.sampleCount.load(std::memory_order_acquire);
    const auto pc=session.samplePc.load(),lr=session.sampleLr.load(),sp=session.sampleSp.load(),fp=session.sampleFp.load();
    const auto count=std::min<unsigned>(session.sampleFrameCount.load(),std::size(session.sampleFrames));
    uint64_t sampledFrames[16] {};
    for(unsigned i=0;i<count;++i)sampledFrames[i]=session.sampleFrames[i].load();
    const bool consistent=sequence&&!(sequence&1)&&sequence==session.sampleSequence.load(std::memory_order_acquire);
    Dl_info sampleInfo {};
    const bool sampleMapped=pc&&dladdr(reinterpret_cast<void *>(pc),&sampleInfo);
    const auto frames=hm_frame_diagnostics_progress_for_session(id);
    bool visible=false,attached=false;size_t retained=0;uint32_t width=0,height=0;
    {auto &surface=*session.surface;std::lock_guard<std::mutex> lock(surface.mutex);
     visible=surface.visible;attached=bool(surface.window);retained=surface.lastPixels.size();width=surface.width;height=surface.height;}
    std::array<uint64_t,hm::graphics::kFacadeCount> facadeCounts {};
    {std::lock_guard<std::mutex> lock(session.renderer->handleMutex);
     for(const auto &item:session.renderer->handles) {
         const auto kind=static_cast<size_t>(item.second.kind);
         if(kind<facadeCounts.size())++facadeCounts[kind];
     }}
    uint64_t semaphore[8] {};bool semaphoreAvailable=false;
    uint64_t sceneGenerations[2] {};
    bool sceneGenerationsAvailable = false;
    uint64_t coreAnimationDiagnostics[4] {};
    bool coreAnimationDiagnosticsAvailable = false;
    uint64_t timerProbe[3] {};
    uint64_t timerCancels[2] {};
    uint64_t netStats[3] {};
    size_t pendingTouches = 0;
    pendingTouches = hm_touch_queue_len(session.guestTouchQueue);
    {
        if (session.g_activeProcess) {
            hm_process_timer_probe(timerProbe, 3);
            hm_process_timer_cancels(session.g_activeProcess, timerCancels, 2);
            hm_process_net_stats(session.g_activeProcess, netStats, 3);
            semaphoreAvailable = hm_process_semaphore_snapshot(session.g_activeProcess,semaphore,8)==8;
            sceneGenerationsAvailable =
                hm_process_scene_event_generations(session.g_activeProcess,sceneGenerations,2);
            coreAnimationDiagnosticsAvailable = hm_process_core_animation_diagnostics(
                session.g_activeProcess,coreAnimationDiagnostics,4)==4;
        }
    }
    if (!session.fullSimulatorProcess.load(std::memory_order_acquire) &&
        !hm_vpm_simulator_active() &&
        session.appCodeExecuted.load(std::memory_order_acquire) &&
        !session.g_establishedWindow.load(std::memory_order_acquire)) {
        static uint64_t sLastTimerNow = 0;
        static int sStallTicks = 0;
        if (timerProbe[0] == sLastTimerNow) {
            ++sStallTicks;
        } else {
            sLastTimerNow = timerProbe[0];
            sStallTicks = 0;
        }
        if (sStallTicks == 4 || sStallTicks == 12 || sStallTicks == 28 || sStallTicks == 60) {
            const uint64_t base = session.g_guestBegin;
            const int64_t sys = session.activeRootSyscall.load(std::memory_order_acquire);
            const uint64_t pc = session.activeRootPc.load(std::memory_order_relaxed);
            const uint64_t lr = session.activeRootLr.load(std::memory_order_relaxed);
            const uint64_t a0 = session.activeRootArg0.load(std::memory_order_relaxed);
            const uint64_t a1 = session.activeRootArg1.load(std::memory_order_relaxed);
            const uint64_t a3 = session.activeRootArg3.load(std::memory_order_relaxed);
            const uint64_t a5 = session.activeRootArg5.load(std::memory_order_relaxed);
            uint64_t fp = session.activeRootFp.load(std::memory_order_relaxed) & 0x0000ffffffffffffULL;
            std::string bt;
            for (int f = 0; f < 8 && session.g_activeGuest && fp && (fp & 15ULL) == 0; ++f) {
                uint64_t rec[2] {};
                if (hm_guest_copy_in(session.g_activeGuest, fp, reinterpret_cast<uint8_t *>(rec), sizeof(rec)) != 0) break;
                const uint64_t ret = rec[1] & 0x0000ffffffffffffULL;
                const uint64_t nextFp = rec[0] & 0x0000ffffffffffffULL;
                if (!ret) break;
                char b[32];
                if (base && ret >= base && ret - base < (1ULL << 34)) {
                    std::snprintf(b, sizeof(b), "c+0x%llx", (unsigned long long)(ret - base));
                } else {
                    std::snprintf(b, sizeof(b), "0x%llx", (unsigned long long)ret);
                }
                if (!bt.empty()) bt += "<-";
                bt += b;
                if (nextFp <= fp || nextFp - fp > (1ULL << 20)) break;
                fp = nextFp;
            }
            if (sys == -47) {
                const uint32_t rcvPort = static_cast<uint32_t>(a5 >> 32);
                const uint32_t remotePort = static_cast<uint32_t>(a3 & 0xffffffffULL);
                const uint32_t localPort = static_cast<uint32_t>(a3 >> 32);
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                    "[TUNE] standalone_stall tick=%{public}d sys=%{public}lld pc=0x%{public}llx lr=0x%{public}llx a0=0x%{public}llx a1=0x%{public}llx rcv=0x%{public}x remote=0x%{public}x local=0x%{public}x metal=%{public}d bt=[%{public}s]",
                    sStallTicks, (long long)sys,
                    (unsigned long long)(base && pc >= base ? pc - base : pc),
                    (unsigned long long)(base && lr >= base ? lr - base : lr),
                    (unsigned long long)a0, (unsigned long long)a1,
                    rcvPort, remotePort, localPort,
                    session.simMetalDeviceRegistered.load(std::memory_order_relaxed) ? 1 : 0,
                    bt.c_str());
            } else {
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                    "[TUNE] standalone_stall tick=%{public}d sys=%{public}lld pc=0x%{public}llx lr=0x%{public}llx a0=0x%{public}llx a1=0x%{public}llx bt=[%{public}s]",
                    sStallTicks, (long long)sys,
                    (unsigned long long)(base && pc >= base ? pc - base : pc),
                    (unsigned long long)(base && lr >= base ? lr - base : lr),
                    (unsigned long long)a0, (unsigned long long)a1, bt.c_str());
            }
            if (sys == 375 && a0 > 0x100000 && session.g_activeGuest) {
                uint64_t qwords[12] {};
                if (!hm_guest_copy_in(session.g_activeGuest, a0, reinterpret_cast<uint8_t *>(qwords), sizeof(qwords))) {
                    for (size_t qi = 0; qi < 12; ++qi) {
                        const uint64_t ptr = qwords[qi] & 0x0000ffffffffffffULL;
                        if (ptr > 0x10000000ULL) {
                            char lbl[64] {};
                            if (!hm_guest_copy_in(session.g_activeGuest, ptr, reinterpret_cast<uint8_t *>(lbl), sizeof(lbl) - 1)) {
                                lbl[sizeof(lbl) - 1] = '\0';
                                size_t len = 0; bool ok = true;
                                while (len < sizeof(lbl) - 1 && lbl[len]) {
                                    unsigned char c = static_cast<unsigned char>(lbl[len]);
                                    if (c < 0x20 || c > 0x7e) { ok = false; break; }
                                    ++len;
                                }
                                if (ok && len >= 3) {
                                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                        "[TUNE] stall_q_label +0x%{public}zx: %{public}s", qi * 8, lbl);
                                }
                            }
                        }
                    }
                }
            }
            for (size_t wi = 0; wi < std::size(session.activeWorkers); ++wi) {
                const int64_t wsys = session.activeWorkers[wi].syscall.load(std::memory_order_acquire);
                if (wsys != 0) {
                    const uint64_t wlr = session.activeWorkers[wi].lr.load(std::memory_order_relaxed);
                    uint64_t wfp = session.activeWorkers[wi].fp.load(std::memory_order_relaxed) & 0x0000ffffffffffffULL;
                    std::string wbt;
                    for (int f = 0; f < 6 && session.g_activeGuest && wfp && (wfp & 15ULL) == 0; ++f) {
                        uint64_t rec[2] {};
                        if (hm_guest_copy_in(session.g_activeGuest, wfp, reinterpret_cast<uint8_t *>(rec), sizeof(rec)) != 0) break;
                        const uint64_t ret = rec[1] & 0x0000ffffffffffffULL;
                        const uint64_t nextFp = rec[0] & 0x0000ffffffffffffULL;
                        if (!ret) break;
                        char b[32];
                        std::snprintf(b, sizeof(b), "0x%llx", (unsigned long long)(base && ret >= base && ret - base < (1ULL << 34) ? ret - base : ret));
                        if (!wbt.empty()) wbt += "<-";
                        wbt += b;
                        if (nextFp <= wfp || nextFp - wfp > (1ULL << 20)) break;
                        wfp = nextFp;
                    }
                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                        "[TUNE] standalone_stall_worker slot=%{public}zu sys=%{public}lld lr=0x%{public}llx bt=[%{public}s]",
                        wi, (long long)wsys, (unsigned long long)(base && wlr >= base ? wlr - base : wlr),
                        wbt.c_str());
                }
            }
        }
    }
    const auto frameScheduleStats = hm_frame_schedule_stats(session.frameSchedule);
    std::ostringstream out;
    out<<"{\"found\":true,\"handle\":"<<id<<",\"hostPid\":"<<getpid()<<",\"logicalPid\":"<<session.logicalPid
       <<",\"sourceImageUuid\":\""<<record->sourceImageUuid<<"\""
       <<",\"surfaceVisible\":"<<(visible?"true":"false")<<",\"surfaceAttached\":"<<(attached?"true":"false")
       <<",\"retainedFrameBytes\":"<<retained<<",\"surfaceWidth\":"<<width<<",\"surfaceHeight\":"<<height
       <<",\"sceneEventSourceReady\":"<<(session.sceneEventSourceReady.load()?"true":"false")
       <<",\"sceneEventCallbacks\":"<<session.sceneEventCallbacks.load()<<",\"sceneEventWrongOwner\":"<<session.sceneEventWrongOwner.load()
       <<",\"sceneEventGenerationsAvailable\":"<<(sceneGenerationsAvailable?"true":"false")
       <<",\"sceneEventPosted\":"<<sceneGenerations[0]<<",\"sceneEventConsumed\":"<<sceneGenerations[1]
       <<",\"coreAnimationDiagnosticsAvailable\":"<<(coreAnimationDiagnosticsAvailable?"true":"false")
       <<",\"displayInfoRequestsReceived\":"<<coreAnimationDiagnostics[0]
       <<",\"displayInfoRepliesPrepared\":"<<coreAnimationDiagnostics[1]
       <<",\"displayInfoRepliesQueued\":"<<coreAnimationDiagnostics[2]
       <<",\"displayInfoRepliesDelivered\":"<<coreAnimationDiagnostics[3]
       <<",\"pendingTouches\":"<<pendingTouches
       <<",\"sceneFrameObserverReady\":"<<(session.sceneFrameObserverReady.load()?"true":"false")
       <<",\"netSockets\":"<<hm_net_socket_call_count()<<",\"netConnectCalls\":"<<hm_net_connect_call_count()
       <<",\"netStage\":"<<(session.g_activeProcess?hm_process_net_stage(session.g_activeProcess):0)
       <<",\"netConnects\":"<<netStats[0]<<",\"netConnectOk\":"<<netStats[1]<<",\"netLastErr\":"<<netStats[2]
       <<",\"walkSkips\":"<<session.sceneWalkSkips.load(std::memory_order_relaxed)
       <<",\"idleDirtyStreak\":"<<frameScheduleStats.idleDirtyStreak
       <<",\"countdownCut\":"<<frameScheduleStats.countdownCuts
       <<",\"timerCancelGuest\":"<<timerCancels[0]<<",\"timerCancelDelivery\":"<<timerCancels[1]
       <<",\"timerNow\":"<<timerProbe[0]<<",\"timerDeadline\":"<<timerProbe[1]
       <<",\"timerArms\":"<<(session.g_activeProcess?hm_process_timer_arm_count(session.g_activeProcess):0)
       <<",\"scenePaints\":"<<session.scenePaints.load()<<",\"scenePaintFailures\":"<<session.scenePaintFailures.load()
       <<",\"statusBarHidden\":"<<session.statusBarHidden.load(std::memory_order_relaxed)
       <<",\"statusBarStyle\":"<<session.statusBarStyle.load(std::memory_order_relaxed)
       <<",\"orientationMask\":"<<session.orientationMask.load(std::memory_order_relaxed)
       <<",\"glesActive\":"<<(session.glesActive.load(std::memory_order_acquire)?"true":"false")
       <<",\"imageOrientationConversions\":"<<session.renderer->imageOrientationConversions.load()
       <<",\"backingRasterConversions\":"<<session.renderer->backingRaster.conversions.load()
       <<",\"backingRasterContextCreates\":"<<session.renderer->backingRaster.contextCreates.load()
       <<",\"metalCommandBufferDisposals\":"<<session.renderer->commandBufferDisposals.load()
       <<",\"metalScheduledNotifications\":"<<session.renderer->scheduledNotifications.load()
       <<",\"metalCompletedNotifications\":"<<session.renderer->completedNotifications.load()
       <<",\"metalResourceHeapQueries\":"<<session.renderer->resourceHeapQueries.load()
       <<",\"metalCompletedHandlerRegistrations\":"<<session.renderer->completedHandlerRegistrations.load()
       <<",\"metalScheduledHandlerRegistrations\":"<<session.renderer->scheduledHandlerRegistrations.load()
       <<",\"metalCompletedHandlerInvocations\":"<<session.renderer->completedHandlerInvocations.load()
       <<",\"metalScheduledHandlerInvocations\":"<<session.renderer->scheduledHandlerInvocations.load()
       <<",\"metalCompletedHandlerDisposals\":"<<session.renderer->completedHandlerDisposals.load()
       <<",\"metalScheduledHandlerDisposals\":"<<session.renderer->scheduledHandlerDisposals.load()
       <<",\"metalHandlerAuditSelfTestsPassed\":"<<session.renderer->handlerAuditSelfTestsPassed.load()
       <<",\"metalCompletedCallbacksWithoutHandle\":"<<session.renderer->completedCallbacksWithoutHandle.load()
       <<",\"metalCompletedCallbacksWithCompletedHandle\":"<<session.renderer->completedCallbacksWithCompletedHandle.load()
       <<",\"metalTextureSizeQueries\":"<<session.renderer->textureSizeQueries.load()
       <<",\"metalTextureSizeLast\":"<<session.renderer->textureSizeLast.load()
       <<",\"metalDeviceSizeQueries\":"<<session.renderer->deviceSizeQueries.load()
       <<",\"metalDeviceSizeLast\":"<<session.renderer->deviceSizeLast.load()
       <<",\"liveMetalTextures\":"<<facadeCounts[static_cast<size_t>(hm::graphics::FacadeKind::Texture)]
       <<",\"liveMetalBuffers\":"<<facadeCounts[static_cast<size_t>(hm::graphics::FacadeKind::Buffer)]
       <<",\"liveMetalCommandBuffers\":"<<facadeCounts[static_cast<size_t>(hm::graphics::FacadeKind::CommandBuffer)]
       <<",\"liveMetalEncoders\":"<<facadeCounts[static_cast<size_t>(hm::graphics::FacadeKind::RenderEncoder)]
       <<",\"liveMetalPipelines\":"<<facadeCounts[static_cast<size_t>(hm::graphics::FacadeKind::Pipeline)]
       <<",\"layerTargetBusy\":"<<(session.renderer->layerTarget.busy.load()?"true":"false")
       <<",\"layerRendererCreates\":"<<session.renderer->layerTarget.rendererCreates.load()
       <<",\"layerTextureCreates\":"<<session.renderer->layerTarget.textureCreates.load()
       <<",\"layerRenderFrames\":"<<session.renderer->layerTarget.frames.load()
       <<",\"layerFencesCreated\":"<<session.renderer->layerTarget.fencesCreated.load()
       <<",\"layerFencesReleased\":"<<session.renderer->layerTarget.fencesReleased.load()
       <<",\"layerTargetPoisoned\":"<<(session.renderer->layerTarget.poisoned.load()?"true":"false")
       <<",\"machSemaphoreSnapshotAvailable\":"<<(semaphoreAvailable?"true":"false")
       <<",\"machSemaphores\":"<<semaphore[0]<<",\"machSemaphoreQueued\":"<<semaphore[1]
       <<",\"machSemaphoreGranted\":"<<semaphore[2]<<",\"machSemaphoreTokens\":"<<semaphore[3]
       <<",\"machSemaphoreWaits\":"<<semaphore[4]<<",\"machSemaphoreSignals\":"<<semaphore[5]
       <<",\"machSemaphoreLastWait\":"<<semaphore[6]<<",\"machSemaphoreLastSignal\":"<<semaphore[7]
       <<",\"validFrameCount\":"<<frames.validCount<<",\"rootTid\":"<<session.rootTid.load()<<",\"running\":"<<(owner.executionActive.load()?"true":"false")
       <<",\"dyldEntryNs\":"<<session.dyldEntryNs.load(std::memory_order_acquire)
       <<",\"appEntryNs\":"<<session.appEntryNs.load(std::memory_order_acquire)
       <<",\"finished\":"<<(record->finished?"true":"false")<<",\"stopRequested\":"<<(session.stopRequested.load()?"true":"false")
       <<",\"appExecuted\":"<<(session.appCodeExecuted.load()?"true":"false")<<",\"signals\":"<<session.signalCount.load()
       <<",\"dataFaultRequests\":"<<session.dataFaultRequests.load(std::memory_order_relaxed)
       <<",\"dataFaultLoaded\":"<<session.dataFaultLoaded.load(std::memory_order_relaxed)
       <<",\"dataFaultFailed\":"<<session.dataFaultFailed.load(std::memory_order_relaxed)
       <<",\"dataFaultOverflow\":"<<session.dataFaultAddressOverflow.load(std::memory_order_relaxed)
       <<",\"dataFaultTableArmed\":"<<(session.dataFaultTableArmed.load()?"true":"false")
       <<",\"tlsFastTraps\":"<<session.tlsFastTraps.load(std::memory_order_relaxed)
       <<",\"lastFaultAddressOffset\":\"0x"<<std::hex<<session.lastFaultAddressOffset.load(std::memory_order_relaxed)<<"\""<<std::dec
       <<",\"sampleRequested\":"<<(sampleRoot?"true":"false")<<",\"sampleError\":"<<sampleError<<",\"sampleCount\":"<<samples<<",\"sampleConsistent\":"<<(consistent?"true":"false")
       <<",\"samplePc\":"<<pc<<",\"sampleLr\":"<<lr<<",\"sampleSp\":"<<sp<<",\"sampleFp\":"<<fp
       <<",\"sampleModule\":\""<<(sampleMapped&&sampleInfo.dli_fname?sampleInfo.dli_fname:"")<<"\",\"sampleModuleOffset\":"
       <<(sampleMapped?pc-reinterpret_cast<uintptr_t>(sampleInfo.dli_fbase):0)
       <<",\"window\":\"0x"<<std::hex<<session.g_establishedWindow.load()<<"\",\"cache\":\"0x"<<reinterpret_cast<uintptr_t>(owner.cache.base)
       <<"\",\"bootstrap\":\"0x"<<reinterpret_cast<uintptr_t>(owner.cache.bootstrapBase)<<"\",\"target\":\"0x"<<reinterpret_cast<uintptr_t>(owner.descriptor.image)
       <<"\",\"status\":\""<<(record->finished?record->result.status:"running")<<"\",\"sampleFrames\":[";
    for(unsigned i=0;i<count;++i){if(i)out<<',';out<<'"'<<"0x"<<sampledFrames[i]<<'"';}
    out<<"],\"dataFaultAddresses\":[";
    {const unsigned faultSlots=session.dataFaultAddressCount.load(std::memory_order_relaxed);
     const unsigned faultCap=faultSlots<16?faultSlots:16;
     for(unsigned i=0;i<faultCap;++i){if(i)out<<',';
        out<<"{\"offset\":\"0x"<<std::hex<<session.dataFaultAddressOffsets[i].load(std::memory_order_relaxed)
           <<"\",\"hits\":"<<std::dec<<session.dataFaultAddressHits[i].load(std::memory_order_relaxed)<<'}';}}
    out<<"],\"trapSites\":[";
    {// hilog truncates a single line at ~4 KiB, so rank by hits and keep the
     // top 12: storm sites repeat and sort first, one-shot boot sites do not
     // need to appear in every dump.
     std::vector<std::pair<uint64_t,uint64_t>> ranked;
     const unsigned siteSlots=session.trapSiteCount.load(std::memory_order_relaxed);
     const unsigned siteCap=siteSlots<64?siteSlots:64;
     for(unsigned i=0;i<siteCap;++i)
         ranked.emplace_back(session.trapSiteOffsets[i].load(std::memory_order_relaxed),
                             session.trapSiteHits[i].load(std::memory_order_relaxed));
     std::stable_sort(ranked.begin(),ranked.end(),[](const auto&a,const auto&b){return a.second>b.second;});
     if(ranked.size()>12)ranked.resize(12);
     for(size_t i=0;i<ranked.size();++i){if(i)out<<',';
        out<<"{\"offset\":\"0x"<<std::hex<<ranked[i].first<<"\",\"hits\":"<<std::dec<<ranked[i].second<<'}';}}
    out<<"],\"terminalSignal\":"<<std::dec<<record->result.signal<<",\"terminalFaultPc\":"<<record->result.faultPc
       <<",\"terminalFaultAddress\":"<<record->result.faultAddress;
    // Identify the mapped module containing the terminal fault PC: the
    // host process can read its own maps at state-query time (the guest
    // is stopped but the process alive), giving the module path and the
    // pc offset without /proc access from the outside.
    if(record->result.faultPc){
        bool located=false;
        std::ifstream maps("/proc/self/maps");
        std::string line;
        while(std::getline(maps,line)){
            unsigned long long lo=0,hi=0;
            if(std::sscanf(line.c_str()," %llx-%llx",&lo,&hi)!=2) continue;
            if(record->result.faultPc>=lo&&record->result.faultPc<hi){
                const size_t pathPos=line.find(" /");
                out<<",\"terminalPcModule\":\"";
                if(pathPos!=std::string::npos) out<<line.substr(pathPos+1);
                out<<"\",\"terminalPcModuleOffset\":\"0x"<<std::hex
                   <<(record->result.faultPc-lo)<<"\"";
                located=true;
                break;
            }
        }
        if(!located) out<<",\"terminalPcModule\":\"unmapped\"";
        out<<std::dec;
    }
    out<<",\"crashed\":"<<(record->crashed?"true":"false")
       <<",\"crashSummary\":\""<<JsonEscape(record->crashSummary)<<"\""
       <<",\"crashLogPath\":\""<<JsonEscape(record->crashLogPath)<<"\""
       <<",\"crashExceptionName\":\""<<JsonEscape(record->crashExceptionName)<<"\""
       <<",\"crashExceptionReason\":\""<<JsonEscape(record->crashExceptionReason)<<"\""
       <<",\"fullTwoAppAcceptance\":false}";
    return out.str();
}

std::string hm_guest_registry_frames(uint64_t id) {
    if(!Find(id))return "{\"totalFrames\":0,\"recentFrames\":[]}";
    return hm_frame_diagnostics_for_session(id);
}

HmRenderSurfaceResult hm_guest_registry_attach_surface(uint64_t id,const HmGuestSurfaceOptions &surface) {
    auto record=Find(id);if(!record)return {false,"guest-not-found"};
    auto &session=record->owner->session;
    hm::probe::GuestSessionScope scope(session);
    auto result = surface.nativeWindow
        ? hm_harmony_surface_attach_native_window(surface.nativeWindow, surface.width, surface.height)
        : hm_harmony_surface_attach(surface.id.c_str(), surface.width, surface.height);
    if(result.success) {
        session.guestSurfaceNeedsPresent.store(true,std::memory_order_release);
        hm_guest_surface_geometry_changed(surface.pixelRatio);
        if(session.frameSchedule) hm_frame_schedule_arm_settle(session.frameSchedule);
        bool visible=false;
        {std::lock_guard<std::mutex> lock(session.surface->mutex);visible=session.surface->visible;}
        if(visible) hm_harmony_surface_set_visible(true);
        std::lock_guard<std::mutex> lock(session.sceneEventMutex);
        if(session.sceneEventSourceReady.load(std::memory_order_acquire)&&session.g_activeProcess)
            hm_process_post_scene_event(session.g_activeProcess);
    }
    return result;
}
HmRenderSurfaceResult hm_guest_registry_set_visible(uint64_t id,bool visible) {
    auto record=Find(id);if(!record)return {false,"guest-not-found"};
    auto &session=record->owner->session;
    hm::probe::GuestSessionScope scope(session);
    auto result=hm_harmony_surface_set_visible(visible);
    hm::probe::kits::SetAudioOutputPaused(!visible);
    if(visible) {
        session.sceneNeedsFrame.store(true,std::memory_order_release);
        if(session.frameSchedule) hm_frame_schedule_arm_settle(session.frameSchedule);
    } else {
        session.sceneNeedsFrame.store(true,std::memory_order_release);
    }
    {
        std::lock_guard<std::mutex> lock(session.sceneEventMutex);
        if(session.sceneEventSourceReady.load(std::memory_order_acquire)&&session.g_activeProcess)
            hm_process_post_scene_event(session.g_activeProcess);
    }
    return result;
}
size_t hm_guest_registry_running_count() {
    auto &registry = Sessions();
    std::lock_guard<std::mutex> lock(registry.mutex);
    size_t count = 0;
    for (const auto &kv : registry.records) {
        if (kv.second && !kv.second->finished) ++count;
    }
    return count;
}
bool hm_guest_registry_detach_surface(uint64_t id, bool preserveSession) {
    auto record=Find(id);if(!record)return false;
    {
        hm::probe::GuestSessionScope scope(record->owner->session);
        hm_harmony_surface_set_visible(false);
        hm_harmony_surface_detach();
    }
    const bool keepAlive = preserveSession ||
        record->owner->session.headless.load(std::memory_order_acquire) ||
        record->owner->session.hostedInSimulator.load(std::memory_order_acquire);
    // XComponent.onDestroy() fires when a standalone GuestAbility WindowStage is
    // destroyed (e.g. swiped away in Recents), whereas Simulator Mode switches
    // the shared XComponent across live virtual processes while keeping them
    // resident in background threads.
    if(!keepAlive) {
        const bool firstStop = !record->owner->session.stopRequested.exchange(true, std::memory_order_acq_rel);
        if(firstStop) {
            hm::probe::CancelGuestSession(record->owner->session);
            OH_LOG_Print(LOG_APP,LOG_INFO,0x484d,"Harmonios",
                "Surface detached for handle=%{public}llu; reclaiming guest session",
                (unsigned long long)id);
            try {
                std::thread([id, record]() mutable {
                    {
                        std::lock_guard<std::mutex> join(record->joinMutex);
                        if(record->root.joinable())record->root.join();
                    }
                    {
                        auto &registry=Sessions();
                        std::lock_guard<std::mutex> lock(registry.mutex);
                        auto it=registry.records.find(id);
                        if(it!=registry.records.end()&&it->second==record)registry.records.erase(it);
                    }
                    record.reset();
                    OH_LOG_Print(LOG_APP,LOG_INFO,0x484d,"Harmonios",
                        "Reclaimed guest session handle=%{public}llu after surface detach",
                        (unsigned long long)id);
                }).detach();
            } catch(...) {}
        }
    }
    return true;
}
bool hm_guest_registry_surface_attached(uint64_t id) {
    auto record=Find(id);if(!record)return false;
    hm::probe::GuestSessionScope scope(record->owner->session);return hm_harmony_surface_is_attached();
}
bool hm_guest_registry_present_iosurface_gpu_ex(
    uint64_t id, uint32_t swapId, uint32_t surfaceId,
    const uint32_t *overlaySurfaceIds, size_t overlayCount, bool directScanout) {
    auto record = Find(id);
    if (!record) return false;
    hm::probe::GuestSessionScope scope(record->owner->session);
    return hm_harmony_surface_present_iosurface_gpu(
        swapId, surfaceId, overlaySurfaceIds, overlayCount, directScanout);
}
bool hm_guest_registry_present_iosurface_gpu(
    uint64_t id, uint32_t swapId, uint32_t surfaceId, bool directScanout) {
    return hm_guest_registry_present_iosurface_gpu_ex(
        id, swapId, surfaceId, nullptr, 0, directScanout);
}
bool hm_guest_registry_present_bgra(
    uint64_t id, const uint8_t *pixels, size_t len,
    uint32_t width, uint32_t height, uint32_t bytesPerRow) {
    auto record = Find(id);
    if (!record) return false;
    hm::probe::GuestSessionScope scope(record->owner->session);
    const auto res = hm_harmony_surface_present_bgra(pixels, len, width, height, bytesPerRow);
    return res.success;
}
uint64_t hm_guest_registry_create_projected_window(const HmGuestSurfaceOptions &surface) {
    if (surface.id.empty() || surface.width == 0 || surface.height == 0 ||
        !(surface.pixelRatio > 0.0)) {
        return 0;
    }
    auto record = std::make_shared<GuestRecord>();
    record->owner = std::make_shared<HmGuestSessionOwner>();
    record->owner->session.hostedInSimulator.store(true, std::memory_order_release);
    auto &registry = Sessions();
    {
        std::lock_guard<std::mutex> lock(registry.mutex);
        record->id = registry.nextId++;
        registry.records[record->id] = record;
    }
    HmRenderSurfaceResult attachResult {false, "projected-attach-failed"};
    {
        hm::probe::GuestSessionScope scope(record->owner->session);
        attachResult = surface.nativeWindow
            ? hm_harmony_surface_attach_native_window(surface.nativeWindow, surface.width, surface.height)
            : hm_harmony_surface_attach(surface.id.c_str(), surface.width, surface.height);
        if (attachResult.success) {
            hm_guest_surface_geometry_changed(surface.pixelRatio);
            hm_harmony_surface_set_visible(true);
        }
    }
    if (!attachResult.success) {
        std::lock_guard<std::mutex> lock(registry.mutex);
        auto it = registry.records.find(record->id);
        if (it != registry.records.end() && it->second == record) {
            registry.records.erase(it);
        }
        return 0;
    }
    return record->id;
}
bool hm_guest_registry_destroy_projected_window(uint64_t id) {
    hm_ios_simulator_clear_active_projected_window(id);
    auto record = Find(id);
    if (!record) return false;
    {
        hm::probe::GuestSessionScope scope(record->owner->session);
        hm_harmony_surface_set_visible(false);
        hm_harmony_surface_detach();
    }
    auto &registry = Sessions();
    std::lock_guard<std::mutex> lock(registry.mutex);
    auto it = registry.records.find(id);
    if (it != registry.records.end() && it->second == record) {
        registry.records.erase(it);
    }
    return true;
}
bool hm_guest_registry_set_interface_style(uint64_t id, int32_t style) {
    auto record = Find(id);
    if (!record) return false;
    hm::probe::GuestSessionScope scope(record->owner->session);
    hm_set_guest_interface_style(style);
    return true;
}

void hm_guest_registry_safe_area(uint64_t id,double top,double left,double bottom,double right) {
    auto record=Find(id);if(!record)return;
    hm::probe::GuestSessionScope scope(record->owner->session);hm_set_guest_safe_area(top,left,bottom,right);
}
