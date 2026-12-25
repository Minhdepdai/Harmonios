#include "avcodec_kit.h"
#include "../common/kit_common.h"

#include <atomic>
#include <cstdint>
#include <cstring>
#include <dlfcn.h>
#include <fcntl.h>
#include <mutex>
#include <string>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>
#include <unordered_map>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

struct CMTimeLocal {
    int64_t value;
    int32_t timescale;
    uint32_t flags;
    int64_t epoch;
};

struct CGRectLocal {
    double x;
    double y;
    double w;
    double h;
};

struct OhAvCodecBufferAttr {
    int64_t pts;
    int32_t size;
    int32_t offset;
    uint32_t flags;
};

struct VTDecompressionOutputCallbackRecord {
    void (*decompressionOutputCallback)(
        void *decompressionOutputRefCon,
        void *sourceFrameRefCon,
        int32_t status,
        uint32_t infoFlags,
        void *imageBuffer,
        CMTimeLocal presentationTimeStamp,
        CMTimeLocal presentationDuration);
    void *decompressionOutputRefCon;
};

struct AvCodecKitState {
    std::once_flag initOnce;

    // Codec capability & VDEC/ADEC (libnative_media_codecbase.so / libnative_media_vdec.so / libnative_media_adec.so / libnative_media_core.so)
    using AvGetCapFn = void *(*)(const char *mime, bool isEncoder);
    using AvGetCapByCatFn = void *(*)(const char *mime, bool isEncoder, int32_t category);
    using AvCapIsHwFn = bool (*)(void *cap);
    using AvCapGetNameFn = const char *(*)(void *cap);

    using AvVdecCreateByMimeFn = void *(*)(const char *mime);
    using AvVdecDestroyFn = int32_t (*)(void *codec);
    using AvVdecConfigureFn = int32_t (*)(void *codec, void *format);
    using AvVdecPrepareFn = int32_t (*)(void *codec);
    using AvVdecStartFn = int32_t (*)(void *codec);
    using AvVdecStopFn = int32_t (*)(void *codec);
    using AvVdecFlushFn = int32_t (*)(void *codec);
    using AvVdecQueryBufFn = int32_t (*)(void *codec, uint32_t *index, int64_t timeoutUs);
    using AvVdecGetBufFn = void *(*)(void *codec, uint32_t index);
    using AvVdecPushBufFn = int32_t (*)(void *codec, uint32_t index);
    using AvVdecFreeOutBufFn = int32_t (*)(void *codec, uint32_t index);

    using AvFormatCreateFn = void *(*)();
    using AvFormatDestroyFn = void (*)(void *format);
    using AvFormatSetIntFn = bool (*)(void *format, const char *key, int32_t value);
    using AvBufferGetAddrFn = uint8_t *(*)(void *buf);
    using AvBufferGetCapFn = int32_t (*)(void *buf);
    using AvBufferSetAttrFn = int32_t (*)(void *buf, const OhAvCodecBufferAttr *attr);

    using AvAdecCreateByMimeFn = void *(*)(const char *mime);
    using AvAdecDestroyFn = int32_t (*)(void *codec);

    // OH_AVPlayer (libavplayer.so)
    using AvPlayerCreateFn = void *(*)();
    using AvPlayerSetUrlFn = int32_t (*)(void *player, const char *url);
    using AvPlayerSetFdFn = int32_t (*)(void *player, int32_t fd, int64_t offset, int64_t size);
    using AvPlayerSimpleFn = int32_t (*)(void *player);
    using AvPlayerSetVolFn = int32_t (*)(void *player, float left, float right);
    using AvPlayerSeekFn = int32_t (*)(void *player, int32_t mSeconds, int32_t mode);
    using AvPlayerGetI32Fn = int32_t (*)(void *player, int32_t *outVal);
    using AvPlayerSetRateFn = int32_t (*)(void *player, float rate);
    using AvPlayerIsPlayingFn = bool (*)(void *player);

    AvGetCapFn avGetCap = nullptr;
    AvGetCapByCatFn avGetCapByCategory = nullptr;
    AvCapIsHwFn avCapIsHardware = nullptr;
    AvCapGetNameFn avCapGetName = nullptr;

    AvVdecCreateByMimeFn avVdecCreateByMime = nullptr;
    AvVdecDestroyFn avVdecDestroy = nullptr;
    AvVdecConfigureFn avVdecConfigure = nullptr;
    AvVdecPrepareFn avVdecPrepare = nullptr;
    AvVdecStartFn avVdecStart = nullptr;
    AvVdecStopFn avVdecStop = nullptr;
    AvVdecFlushFn avVdecFlush = nullptr;
    AvVdecQueryBufFn avVdecQueryInput = nullptr;
    AvVdecGetBufFn avVdecGetInput = nullptr;
    AvVdecPushBufFn avVdecPushInput = nullptr;
    AvVdecQueryBufFn avVdecQueryOutput = nullptr;
    AvVdecFreeOutBufFn avVdecFreeOutput = nullptr;

    AvFormatCreateFn avFormatCreate = nullptr;
    AvFormatDestroyFn avFormatDestroy = nullptr;
    AvFormatSetIntFn avFormatSetInt = nullptr;
    AvBufferGetAddrFn avBufferGetAddr = nullptr;
    AvBufferGetCapFn avBufferGetCap = nullptr;
    AvBufferSetAttrFn avBufferSetAttr = nullptr;

    AvAdecCreateByMimeFn avAdecCreateByMime = nullptr;
    AvAdecDestroyFn avAdecDestroy = nullptr;

    AvPlayerCreateFn avPlayerCreate = nullptr;
    AvPlayerSetUrlFn avPlayerSetUrl = nullptr;
    AvPlayerSetFdFn avPlayerSetFd = nullptr;
    AvPlayerSimpleFn avPlayerPrepare = nullptr;
    AvPlayerSimpleFn avPlayerPlay = nullptr;
    AvPlayerSimpleFn avPlayerPause = nullptr;
    AvPlayerSimpleFn avPlayerStop = nullptr;
    AvPlayerSimpleFn avPlayerReset = nullptr;
    AvPlayerSimpleFn avPlayerRelease = nullptr;
    AvPlayerSetVolFn avPlayerSetVolume = nullptr;
    AvPlayerSeekFn avPlayerSeek = nullptr;
    AvPlayerGetI32Fn avPlayerGetCurrentTime = nullptr;
    AvPlayerGetI32Fn avPlayerGetDuration = nullptr;
    AvPlayerGetI32Fn avPlayerGetVideoWidth = nullptr;
    AvPlayerGetI32Fn avPlayerGetVideoHeight = nullptr;
    AvPlayerSetRateFn avPlayerSetPlaybackRate = nullptr;
    AvPlayerIsPlayingFn avPlayerIsPlaying = nullptr;

    bool hwAvcDecode = false;
    bool hwHevcDecode = false;
    bool hwVp9Decode = false;
    bool hwAv1Decode = false;
    bool audioAacDecode = false;
    bool audioMp3Decode = false;
    bool audioFlacDecode = false;
    bool audioOpusDecode = false;

    void EnsureLoaded()
    {
        std::call_once(initOnce, [this]() {
            if (void *h = dlopen("libnative_media_codecbase.so", RTLD_LAZY | RTLD_LOCAL)) {
                avGetCap = reinterpret_cast<AvGetCapFn>(dlsym(h, "OH_AVCodec_GetCapability"));
                avGetCapByCategory = reinterpret_cast<AvGetCapByCatFn>(
                    dlsym(h, "OH_AVCodec_GetCapabilityByCategory"));
                avCapIsHardware = reinterpret_cast<AvCapIsHwFn>(dlsym(h, "OH_AVCapability_IsHardware"));
                avCapGetName = reinterpret_cast<AvCapGetNameFn>(dlsym(h, "OH_AVCapability_GetName"));
            }
            if (void *h = dlopen("libnative_media_core.so", RTLD_LAZY | RTLD_LOCAL)) {
                avFormatCreate = reinterpret_cast<AvFormatCreateFn>(dlsym(h, "OH_AVFormat_Create"));
                avFormatDestroy = reinterpret_cast<AvFormatDestroyFn>(dlsym(h, "OH_AVFormat_Destroy"));
                avFormatSetInt = reinterpret_cast<AvFormatSetIntFn>(dlsym(h, "OH_AVFormat_SetIntValue"));
                avBufferGetAddr = reinterpret_cast<AvBufferGetAddrFn>(dlsym(h, "OH_AVBuffer_GetAddr"));
                avBufferGetCap = reinterpret_cast<AvBufferGetCapFn>(dlsym(h, "OH_AVBuffer_GetCapacity"));
                avBufferSetAttr = reinterpret_cast<AvBufferSetAttrFn>(dlsym(h, "OH_AVBuffer_SetBufferAttr"));
            }
            if (void *h = dlopen("libnative_media_vdec.so", RTLD_LAZY | RTLD_LOCAL)) {
                avVdecCreateByMime = reinterpret_cast<AvVdecCreateByMimeFn>(
                    dlsym(h, "OH_VideoDecoder_CreateByMime"));
                avVdecDestroy = reinterpret_cast<AvVdecDestroyFn>(dlsym(h, "OH_VideoDecoder_Destroy"));
                avVdecConfigure = reinterpret_cast<AvVdecConfigureFn>(dlsym(h, "OH_VideoDecoder_Configure"));
                avVdecPrepare = reinterpret_cast<AvVdecPrepareFn>(dlsym(h, "OH_VideoDecoder_Prepare"));
                avVdecStart = reinterpret_cast<AvVdecStartFn>(dlsym(h, "OH_VideoDecoder_Start"));
                avVdecStop = reinterpret_cast<AvVdecStopFn>(dlsym(h, "OH_VideoDecoder_Stop"));
                avVdecFlush = reinterpret_cast<AvVdecFlushFn>(dlsym(h, "OH_VideoDecoder_Flush"));
                avVdecQueryInput = reinterpret_cast<AvVdecQueryBufFn>(dlsym(h, "OH_VideoDecoder_QueryInputBuffer"));
                avVdecGetInput = reinterpret_cast<AvVdecGetBufFn>(dlsym(h, "OH_VideoDecoder_GetInputBuffer"));
                avVdecPushInput = reinterpret_cast<AvVdecPushBufFn>(dlsym(h, "OH_VideoDecoder_PushInputBuffer"));
                avVdecQueryOutput = reinterpret_cast<AvVdecQueryBufFn>(dlsym(h, "OH_VideoDecoder_QueryOutputBuffer"));
                avVdecFreeOutput = reinterpret_cast<AvVdecFreeOutBufFn>(dlsym(h, "OH_VideoDecoder_FreeOutputBuffer"));
            }
            if (void *h = dlopen("libnative_media_adec.so", RTLD_LAZY | RTLD_LOCAL)) {
                avAdecCreateByMime = reinterpret_cast<AvAdecCreateByMimeFn>(
                    dlsym(h, "OH_AudioDecoder_CreateByMime"));
                avAdecDestroy = reinterpret_cast<AvAdecDestroyFn>(dlsym(h, "OH_AudioDecoder_Destroy"));
            }
            if (void *h = dlopen("libavplayer.so", RTLD_LAZY | RTLD_LOCAL)) {
                avPlayerCreate = reinterpret_cast<AvPlayerCreateFn>(dlsym(h, "OH_AVPlayer_Create"));
                avPlayerSetUrl = reinterpret_cast<AvPlayerSetUrlFn>(dlsym(h, "OH_AVPlayer_SetURLSource"));
                avPlayerSetFd = reinterpret_cast<AvPlayerSetFdFn>(dlsym(h, "OH_AVPlayer_SetFDSource"));
                avPlayerPrepare = reinterpret_cast<AvPlayerSimpleFn>(dlsym(h, "OH_AVPlayer_Prepare"));
                avPlayerPlay = reinterpret_cast<AvPlayerSimpleFn>(dlsym(h, "OH_AVPlayer_Play"));
                avPlayerPause = reinterpret_cast<AvPlayerSimpleFn>(dlsym(h, "OH_AVPlayer_Pause"));
                avPlayerStop = reinterpret_cast<AvPlayerSimpleFn>(dlsym(h, "OH_AVPlayer_Stop"));
                avPlayerReset = reinterpret_cast<AvPlayerSimpleFn>(dlsym(h, "OH_AVPlayer_Reset"));
                avPlayerRelease = reinterpret_cast<AvPlayerSimpleFn>(dlsym(h, "OH_AVPlayer_Release"));
                avPlayerSetVolume = reinterpret_cast<AvPlayerSetVolFn>(dlsym(h, "OH_AVPlayer_SetVolume"));
                avPlayerSeek = reinterpret_cast<AvPlayerSeekFn>(dlsym(h, "OH_AVPlayer_Seek"));
                avPlayerGetCurrentTime = reinterpret_cast<AvPlayerGetI32Fn>(dlsym(h, "OH_AVPlayer_GetCurrentTime"));
                avPlayerGetDuration = reinterpret_cast<AvPlayerGetI32Fn>(dlsym(h, "OH_AVPlayer_GetDuration"));
                avPlayerGetVideoWidth = reinterpret_cast<AvPlayerGetI32Fn>(dlsym(h, "OH_AVPlayer_GetVideoWidth"));
                avPlayerGetVideoHeight = reinterpret_cast<AvPlayerGetI32Fn>(dlsym(h, "OH_AVPlayer_GetVideoHeight"));
                avPlayerSetPlaybackRate = reinterpret_cast<AvPlayerSetRateFn>(dlsym(h, "OH_AVPlayer_SetPlaybackRate"));
                avPlayerIsPlaying = reinterpret_cast<AvPlayerIsPlayingFn>(dlsym(h, "OH_AVPlayer_IsPlaying"));
            }
            if (avGetCapByCategory) {
                auto probeHw = [&](const char *mime) -> bool {
                    void *cap = avGetCapByCategory(mime, false, 0 /* HARDWARE */);
                    if (!cap) return false;
                    return avCapIsHardware ? avCapIsHardware(cap) : true;
                };
                hwAvcDecode = probeHw("video/avc");
                hwHevcDecode = probeHw("video/hevc");
                hwVp9Decode = probeHw("video/x-vnd.on2.vp9");
                hwAv1Decode = probeHw("video/av01");
            }
            if (avGetCap) {
                audioAacDecode = avGetCap("audio/mp4a-latm", false) != nullptr;
                audioMp3Decode = avGetCap("audio/mpeg", false) != nullptr;
                audioFlacDecode = avGetCap("audio/flac", false) != nullptr;
                audioOpusDecode = avGetCap("audio/opus", false) != nullptr;
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosKits",
                "AVCodec Kit: vdec=%{public}d adec=%{public}d avplayer=%{public}d hw(avc=%{public}d hevc=%{public}d vp9=%{public}d av1=%{public}d) audio(aac=%{public}d mp3=%{public}d flac=%{public}d opus=%{public}d)",
                avVdecCreateByMime != nullptr, avAdecCreateByMime != nullptr, avPlayerCreate != nullptr,
                hwAvcDecode, hwHevcDecode, hwVp9Decode, hwAv1Decode,
                audioAacDecode, audioMp3Decode, audioFlacDecode, audioOpusDecode);
        });
    }
};

AvCodecKitState &State()
{
    static AvCodecKitState s;
    return s;
}

struct AvPlayerEntry {
    void *ohPlayer = nullptr;
    int fd = -1;
    std::string sourceUrl;
    float rate = 0.0f;
    float volume = 1.0f;
    bool muted = false;
    bool prepared = false;
    int32_t currentTimeMs = 0;
    int32_t durationMs = 0;
    void *currentItem = nullptr;
};

struct VtDecoderSession {
    void *ohDecoder = nullptr;
    uint32_t codecType = 0x61766331u; // avc1
    int32_t width = 1280;
    int32_t height = 720;
    bool started = false;
    VTDecompressionOutputCallbackRecord callbackRecord {};
};

struct AvCodecGuestState {
    bool installed = false;
    bool vtGotPatched = false;
    void *origPlayerDealloc = nullptr;
    void *origPlayerReplaceItem = nullptr;
    void *origLayerSetPlayer = nullptr;
    void *vtSessionClass = nullptr;
};

PerGuestState<AvCodecGuestState> gAvCodecGuest;
std::mutex gAvCodecMutex;
std::unordered_map<void *, AvPlayerEntry> gAvPlayers;
std::unordered_map<void *, void *> gPlayerByItem;
std::unordered_map<void *, void *> gPlayerByLayer;
std::unordered_map<void *, VtDecoderSession> gVtSessions;

bool IsStandaloneAvCodecMode()
{
    return !CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire);
}

const char *MimeForFourCC(uint32_t fourcc)
{
    switch (fourcc) {
        case 0x61766331u: return "video/avc";
        case 0x68766331u:
        case 0x68657631u: return "video/hevc";
        case 0x76703039u: return "video/x-vnd.on2.vp9";
        case 0x61763031u: return "video/av01";
        default: return "video/avc";
    }
}

std::string ResolveHostMediaPath(const std::string &rawUrl)
{
    if (rawUrl.rfind("file://", 0) != 0) return rawUrl;
    std::string path = rawUrl.substr(7);
    const auto *guest = CurrentSession().g_activeGuest;
    if (guest && !guest->dataRoot.empty()) {
        if (path.rfind("/HarmoniosData", 0) == 0) {
            return guest->dataRoot + path.substr(14);
        }
        if (path.rfind("/var/mobile", 0) == 0) {
            return guest->dataRoot + path.substr(11);
        }
        if (path.rfind("/private/var/mobile", 0) == 0) {
            return guest->dataRoot + path.substr(19);
        }
    }
    return path;
}

std::string ExtractUrlFromPlayerItem(GuestSceneCalls &calls, void *item)
{
    if (!item) return {};
    void *asset = calls.lookup(item, "asset") ? calls.callObject(item, "asset") : nullptr;
    if (!asset) return {};
    void *urlObj = calls.lookup(asset, "URL") ? calls.callObject(asset, "URL") : nullptr;
    if (!urlObj) return {};
    void *absObj = calls.lookup(urlObj, "absoluteString") ? calls.callObject(urlObj, "absoluteString") : nullptr;
    return GuestStringToUtf8(calls, absObj);
}

void ConfigureOhPlayerForUrlLocked(AvPlayerEntry &entry, const std::string &url)
{
    auto &st = State();
    st.EnsureLoaded();
    if (!st.avPlayerCreate) return;
    if (entry.ohPlayer && st.avPlayerReset) {
        st.avPlayerReset(entry.ohPlayer);
        entry.prepared = false;
    }
    if (entry.fd >= 0) {
        ::close(entry.fd);
        entry.fd = -1;
    }
    if (!entry.ohPlayer) {
        entry.ohPlayer = st.avPlayerCreate();
    }
    if (!entry.ohPlayer || url.empty()) return;

    entry.sourceUrl = url;
    if (url.rfind("file://", 0) == 0 && st.avPlayerSetFd) {
        const std::string hostPath = ResolveHostMediaPath(url);
        int fd = ::open(hostPath.c_str(), O_RDONLY);
        if (fd >= 0) {
            struct stat sb {};
            if (::fstat(fd, &sb) == 0 && sb.st_size > 0) {
                entry.fd = fd;
                if (st.avPlayerSetFd(entry.ohPlayer, fd, 0, sb.st_size) == 0 && st.avPlayerPrepare) {
                    if (st.avPlayerPrepare(entry.ohPlayer) == 0) entry.prepared = true;
                }
            } else {
                ::close(fd);
            }
        }
    } else if (st.avPlayerSetUrl) {
        if (st.avPlayerSetUrl(entry.ohPlayer, url.c_str()) == 0 && st.avPlayerPrepare) {
            if (st.avPlayerPrepare(entry.ohPlayer) == 0) entry.prepared = true;
        }
    }
}

void EnsurePlayerBoundToCurrentItemLocked(GuestSceneCalls &calls, void *player, AvPlayerEntry &entry)
{
    if (!entry.sourceUrl.empty()) return;
    void *item = entry.currentItem;
    if (!item && calls.lookup(player, "currentItem")) {
        item = calls.callObject(player, "currentItem");
    }
    if (!item) return;
    entry.currentItem = item;
    gPlayerByItem[item] = player;
    const std::string url = ExtractUrlFromPlayerItem(calls, item);
    if (!url.empty()) {
        ConfigureOhPlayerForUrlLocked(entry, url);
    }
}

// ---- AVPlayer / AVPlayerItem / AVPlayerLayer ObjC Hooks (standalone only) ----

void HookAVPlayerPlay(void *self, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    auto &st = State();
    st.EnsureLoaded();
    std::lock_guard<std::mutex> lock(gAvCodecMutex);
    auto &entry = gAvPlayers[self];
    EnsurePlayerBoundToCurrentItemLocked(calls, self, entry);
    entry.rate = 1.0f;
    if (entry.ohPlayer && st.avPlayerPlay) {
        st.avPlayerPlay(entry.ohPlayer);
    }
}

void HookAVPlayerPause(void *self, void *)
{
    GuestX18Guard guard;
    auto &st = State();
    std::lock_guard<std::mutex> lock(gAvCodecMutex);
    auto &entry = gAvPlayers[self];
    entry.rate = 0.0f;
    if (entry.ohPlayer && st.avPlayerPause) {
        st.avPlayerPause(entry.ohPlayer);
    }
}

float HookAVPlayerGetRate(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAvCodecMutex);
    auto it = gAvPlayers.find(self);
    return it != gAvPlayers.end() ? it->second.rate : 0.0f;
}

void HookAVPlayerSetRate(void *self, void *, float rate)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    auto &st = State();
    st.EnsureLoaded();
    std::lock_guard<std::mutex> lock(gAvCodecMutex);
    auto &entry = gAvPlayers[self];
    EnsurePlayerBoundToCurrentItemLocked(calls, self, entry);
    entry.rate = rate;
    if (entry.ohPlayer) {
        if (rate <= 0.0f) {
            if (st.avPlayerPause) st.avPlayerPause(entry.ohPlayer);
        } else {
            if (st.avPlayerSetPlaybackRate) st.avPlayerSetPlaybackRate(entry.ohPlayer, rate);
            if (st.avPlayerPlay) st.avPlayerPlay(entry.ohPlayer);
        }
    }
}

float HookAVPlayerGetVolume(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAvCodecMutex);
    auto it = gAvPlayers.find(self);
    return it != gAvPlayers.end() ? it->second.volume : 1.0f;
}

void HookAVPlayerSetVolume(void *self, void *, float volume)
{
    GuestX18Guard guard;
    auto &st = State();
    std::lock_guard<std::mutex> lock(gAvCodecMutex);
    auto &entry = gAvPlayers[self];
    entry.volume = volume < 0.0f ? 0.0f : (volume > 1.0f ? 1.0f : volume);
    if (entry.ohPlayer && st.avPlayerSetVolume) {
        const float eff = entry.muted ? 0.0f : entry.volume;
        st.avPlayerSetVolume(entry.ohPlayer, eff, eff);
    }
}

bool HookAVPlayerIsMuted(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gAvCodecMutex);
    auto it = gAvPlayers.find(self);
    return it != gAvPlayers.end() ? it->second.muted : false;
}

void HookAVPlayerSetMuted(void *self, void *, bool muted)
{
    GuestX18Guard guard;
    auto &st = State();
    std::lock_guard<std::mutex> lock(gAvCodecMutex);
    auto &entry = gAvPlayers[self];
    entry.muted = muted;
    if (entry.ohPlayer && st.avPlayerSetVolume) {
        const float eff = entry.muted ? 0.0f : entry.volume;
        st.avPlayerSetVolume(entry.ohPlayer, eff, eff);
    }
}

int64_t HookAVPlayerStatus(void *, void *)
{
    GuestX18Guard guard;
    return 1; // AVPlayerStatusReadyToPlay
}

CMTimeLocal HookAVPlayerCurrentTime(void *self, void *)
{
    GuestX18Guard guard;
    auto &st = State();
    int32_t ms = 0;
    {
        std::lock_guard<std::mutex> lock(gAvCodecMutex);
        auto it = gAvPlayers.find(self);
        if (it != gAvPlayers.end()) {
            if (it->second.ohPlayer && st.avPlayerGetCurrentTime) {
                int32_t cur = 0;
                if (st.avPlayerGetCurrentTime(it->second.ohPlayer, &cur) == 0 && cur >= 0) {
                    it->second.currentTimeMs = cur;
                }
            }
            ms = it->second.currentTimeMs;
        }
    }
    return CMTimeLocal {ms, 1000, 1 /* kCMTimeFlags_Valid */, 0};
}

void HookAVPlayerSeekToTime(void *self, void *, CMTimeLocal time)
{
    GuestX18Guard guard;
    auto &st = State();
    int32_t targetMs = 0;
    if (time.timescale > 0) {
        targetMs = static_cast<int32_t>((time.value * 1000) / time.timescale);
        if (targetMs < 0) targetMs = 0;
    }
    std::lock_guard<std::mutex> lock(gAvCodecMutex);
    auto &entry = gAvPlayers[self];
    entry.currentTimeMs = targetMs;
    if (entry.ohPlayer && st.avPlayerSeek) {
        st.avPlayerSeek(entry.ohPlayer, targetMs, 0 /* AV_SEEK_NEXT_SYNC */);
    }
}

void HookAVPlayerSeekToTimeCompletion(void *self, void *, CMTimeLocal time, void *completion)
{
    HookAVPlayerSeekToTime(self, nullptr, time);
    if (completion) {
        auto *lit = static_cast<GuestBlockLiteral *>(completion);
        const uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
        if (fnAddr) {
            SyncCurrentGuestX18();
            using BoolBlockFn = void (*)(void *, bool);
            reinterpret_cast<BoolBlockFn>(fnAddr)(completion, true);
        }
    }
}

void HookAVPlayerReplaceCurrentItem(void *self, void *cmd, void *item)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    if (void *orig = gAvCodecGuest.current().origPlayerReplaceItem) {
        using OrigFn = void (*)(void *, void *, void *);
        SyncCurrentGuestX18();
        reinterpret_cast<OrigFn>(orig)(self, cmd, item);
    }
    const std::string url = ExtractUrlFromPlayerItem(calls, item);
    std::lock_guard<std::mutex> lock(gAvCodecMutex);
    auto &entry = gAvPlayers[self];
    entry.currentItem = item;
    if (item) gPlayerByItem[item] = self;
    if (!url.empty()) {
        ConfigureOhPlayerForUrlLocked(entry, url);
    }
}

void HookAVPlayerDealloc(void *self, void *cmd)
{
    GuestX18Guard guard;
    auto &st = State();
    void *ohPlayer = nullptr;
    int fd = -1;
    void *item = nullptr;
    {
        std::lock_guard<std::mutex> lock(gAvCodecMutex);
        auto it = gAvPlayers.find(self);
        if (it != gAvPlayers.end()) {
            ohPlayer = it->second.ohPlayer;
            fd = it->second.fd;
            item = it->second.currentItem;
            gAvPlayers.erase(it);
        }
        if (item) gPlayerByItem.erase(item);
    }
    if (ohPlayer && st.avPlayerRelease) st.avPlayerRelease(ohPlayer);
    if (fd >= 0) ::close(fd);
    if (void *orig = gAvCodecGuest.current().origPlayerDealloc) {
        using OrigFn = void (*)(void *, void *);
        SyncCurrentGuestX18();
        reinterpret_cast<OrigFn>(orig)(self, cmd);
    } else {
        CallNSObjectDealloc(self);
    }
}

int64_t HookAVPlayerItemStatus(void *, void *) { GuestX18Guard guard; return 1; /* ReadyToPlay */ }
bool HookAVPlayerItemTrue(void *, void *) { GuestX18Guard guard; return true; }
bool HookAVPlayerItemFalse(void *, void *) { GuestX18Guard guard; return false; }

CMTimeLocal HookAVPlayerItemDuration(void *self, void *)
{
    GuestX18Guard guard;
    auto &st = State();
    int32_t durMs = 0;
    {
        std::lock_guard<std::mutex> lock(gAvCodecMutex);
        auto pit = gPlayerByItem.find(self);
        if (pit != gPlayerByItem.end()) {
            auto eit = gAvPlayers.find(pit->second);
            if (eit != gAvPlayers.end()) {
                if (eit->second.ohPlayer && st.avPlayerGetDuration) {
                    int32_t d = 0;
                    if (st.avPlayerGetDuration(eit->second.ohPlayer, &d) == 0 && d > 0) {
                        eit->second.durationMs = d;
                    }
                }
                durMs = eit->second.durationMs;
            }
        }
    }
    return CMTimeLocal {durMs, 1000, 1 /* kCMTimeFlags_Valid */, 0};
}

void HookAVPlayerLayerSetPlayer(void *self, void *cmd, void *player)
{
    GuestX18Guard guard;
    {
        std::lock_guard<std::mutex> lock(gAvCodecMutex);
        if (player) gPlayerByLayer[self] = player;
        else gPlayerByLayer.erase(self);
    }
    if (void *orig = gAvCodecGuest.current().origLayerSetPlayer) {
        using OrigFn = void (*)(void *, void *, void *);
        SyncCurrentGuestX18();
        reinterpret_cast<OrigFn>(orig)(self, cmd, player);
    }
}

bool HookAVPlayerLayerReadyForDisplay(void *, void *) { GuestX18Guard guard; return true; }

CGRectLocal HookAVPlayerLayerVideoRect(void *self, void *)
{
    GuestX18Guard guard;
    auto &st = State();
    int32_t vw = 0, vh = 0;
    {
        std::lock_guard<std::mutex> lock(gAvCodecMutex);
        auto lit = gPlayerByLayer.find(self);
        if (lit != gPlayerByLayer.end()) {
            auto eit = gAvPlayers.find(lit->second);
            if (eit != gAvPlayers.end() && eit->second.ohPlayer) {
                if (st.avPlayerGetVideoWidth) st.avPlayerGetVideoWidth(eit->second.ohPlayer, &vw);
                if (st.avPlayerGetVideoHeight) st.avPlayerGetVideoHeight(eit->second.ohPlayer, &vh);
            }
        }
    }
    if (vw > 0 && vh > 0) {
        return CGRectLocal {0.0, 0.0, static_cast<double>(vw), static_cast<double>(vh)};
    }
    return CGRectLocal {0.0, 0.0, 320.0, 180.0};
}

// ---- VideoToolbox C API Hooks -> OH_VideoDecoder ----

void HookVtSessionDealloc(void *self, void *)
{
    GuestX18Guard guard;
    auto &st = State();
    void *ohDec = nullptr;
    {
        std::lock_guard<std::mutex> lock(gAvCodecMutex);
        auto it = gVtSessions.find(self);
        if (it != gVtSessions.end()) {
            ohDec = it->second.ohDecoder;
            gVtSessions.erase(it);
        }
    }
    if (ohDec) {
        if (st.avVdecStop) st.avVdecStop(ohDec);
        if (st.avVdecDestroy) st.avVdecDestroy(ohDec);
    }
    CallNSObjectDealloc(self);
}

void *EnsureVtSessionClass(GuestSceneCalls &calls)
{
    auto &ag = gAvCodecGuest.current();
    if (ag.vtSessionClass) return ag.vtSessionClass;
    if (void *existing = calls.getClass("HMVTDecompressionSession")) {
        ag.vtSessionClass = existing;
        return existing;
    }
    using AllocClsFn = void *(*)(void *, const char *, size_t);
    using AddMethodFn = bool (*)(void *, void *, void *, const char *);
    using RegClsFn = void (*)(void *);
    const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
    const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
    const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
    if (!allocCls || !addMethod || !regCls) return nullptr;
    void *nsObj = calls.getClass("NSObject");
    if (!nsObj) return nullptr;
    SyncCurrentGuestX18();
    void *cls = allocCls(nsObj, "HMVTDecompressionSession", 0);
    if (!cls) return nullptr;
    addMethod(cls, calls.selector("dealloc"), reinterpret_cast<void *>(&HookVtSessionDealloc), "v@:");
    regCls(cls);
    ag.vtSessionClass = cls;
    return cls;
}

bool HookVTIsHardwareDecodeSupported(uint32_t codecType)
{
    GuestX18Guard guard;
    return IsHardwareVideoDecodeSupported(codecType);
}

int32_t HookVTDecompressionSessionCreate(
    void *,
    void *videoFormatDescription,
    void *,
    void *,
    const VTDecompressionOutputCallbackRecord *outputCallback,
    void **decompressionSessionOut)
{
    GuestX18Guard guard;
    if (!decompressionSessionOut) return -12902; // kVTParameterErr
    *decompressionSessionOut = nullptr;

    auto &st = State();
    st.EnsureLoaded();
    GuestSceneCalls calls;
    void *cls = EnsureVtSessionClass(calls);
    if (!cls) cls = calls.getClass("NSObject");
    if (!cls) return -12902;

    void *allocObj = calls.callObject(cls, "alloc");
    void *sessionObj = allocObj ? calls.callObject(allocObj, "init") : nullptr;
    if (!sessionObj) return -12902;

    VtDecoderSession sess;
    if (outputCallback) sess.callbackRecord = *outputCallback;

    // Resolve codec type and dimensions from CMVideoFormatDescription if symbols available
    using DlsymFn = void *(*)(void *, const char *);
    if (videoFormatDescription) {
        if (auto dlsymFn = reinterpret_cast<DlsymFn>(GuestObjcRuntimeSymbol("_dlsym"))) {
            void *global = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
            SyncCurrentGuestX18();
            if (void *sym = dlsymFn(global, "CMFormatDescriptionGetMediaSubType")) {
                using SubTypeFn = uint32_t (*)(void *);
                auto fn = reinterpret_cast<SubTypeFn>(hm_pac_sign_pointer(
                    hm_pac_strip_instruction(reinterpret_cast<uint64_t>(sym)), 0, 0));
                SyncCurrentGuestX18();
                const uint32_t fourcc = fn(videoFormatDescription);
                if (fourcc != 0) sess.codecType = fourcc;
            }
            SyncCurrentGuestX18();
            if (void *sym = dlsymFn(global, "CMVideoFormatDescriptionGetDimensions")) {
                using DimsFn = int64_t (*)(void *);
                auto fn = reinterpret_cast<DimsFn>(hm_pac_sign_pointer(
                    hm_pac_strip_instruction(reinterpret_cast<uint64_t>(sym)), 0, 0));
                SyncCurrentGuestX18();
                const int64_t dims = fn(videoFormatDescription);
                const int32_t w = static_cast<int32_t>(dims & 0xffffffffLL);
                const int32_t h = static_cast<int32_t>((dims >> 32) & 0xffffffffLL);
                if (w > 0 && h > 0 && w <= 8192 && h <= 8192) {
                    sess.width = w;
                    sess.height = h;
                }
            }
        }
    }

    if (st.avVdecCreateByMime) {
        const char *mime = MimeForFourCC(sess.codecType);
        sess.ohDecoder = st.avVdecCreateByMime(mime);
        if (sess.ohDecoder && st.avFormatCreate && st.avFormatSetInt && st.avVdecConfigure) {
            if (void *fmt = st.avFormatCreate()) {
                st.avFormatSetInt(fmt, "width", sess.width);
                st.avFormatSetInt(fmt, "height", sess.height);
                st.avFormatSetInt(fmt, "pixel_format", 2 /* AV_PIXEL_FORMAT_NV12 */);
                if (st.avVdecConfigure(sess.ohDecoder, fmt) == 0 && st.avVdecPrepare &&
                    st.avVdecPrepare(sess.ohDecoder) == 0 && st.avVdecStart &&
                    st.avVdecStart(sess.ohDecoder) == 0) {
                    sess.started = true;
                }
                if (st.avFormatDestroy) st.avFormatDestroy(fmt);
            }
        }
    }

    {
        std::lock_guard<std::mutex> lock(gAvCodecMutex);
        gVtSessions[sessionObj] = sess;
    }
    *decompressionSessionOut = sessionObj;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosAVCodec",
        "VTDecompressionSessionCreate fourcc=0x%{public}x %{public}dx%{public}d ohDec=%{public}p started=%{public}d",
        sess.codecType, sess.width, sess.height, sess.ohDecoder, sess.started ? 1 : 0);
    return 0; // noErr
}

int32_t HookVTDecompressionSessionDecodeFrame(
    void *session,
    void *sampleBuffer,
    uint32_t,
    void *sourceFrameRefCon,
    uint32_t *infoFlagsOut)
{
    GuestX18Guard guard;
    if (infoFlagsOut) *infoFlagsOut = 0;
    if (!session) return -12902;

    auto &st = State();
    VtDecoderSession copy {};
    bool found = false;
    {
        std::lock_guard<std::mutex> lock(gAvCodecMutex);
        auto it = gVtSessions.find(session);
        if (it != gVtSessions.end()) {
            copy = it->second;
            found = true;
        }
    }
    if (!found) return -12903; // kVTInvalidSessionErr

    // Push encoded bitstream into OH_VideoDecoder when started & sample buffer is accessible
    if (copy.ohDecoder && copy.started && sampleBuffer &&
        st.avVdecQueryInput && st.avVdecGetInput && st.avVdecPushInput &&
        st.avBufferGetAddr && st.avBufferGetCap && st.avBufferSetAttr) {
        using DlsymFn = void *(*)(void *, const char *);
        if (auto dlsymFn = reinterpret_cast<DlsymFn>(GuestObjcRuntimeSymbol("_dlsym"))) {
            void *global = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
            SyncCurrentGuestX18();
            void *getDataBufSym = dlsymFn(global, "CMSampleBufferGetDataBuffer");
            SyncCurrentGuestX18();
            void *getPtrSym = dlsymFn(global, "CMBlockBufferGetDataPointer");
            if (getDataBufSym && getPtrSym) {
                using GetDataBufFn = void *(*)(void *);
                using GetPtrFn = int32_t (*)(void *, size_t, size_t *, size_t *, char **);
                auto getDataBuf = reinterpret_cast<GetDataBufFn>(hm_pac_sign_pointer(
                    hm_pac_strip_instruction(reinterpret_cast<uint64_t>(getDataBufSym)), 0, 0));
                auto getPtr = reinterpret_cast<GetPtrFn>(hm_pac_sign_pointer(
                    hm_pac_strip_instruction(reinterpret_cast<uint64_t>(getPtrSym)), 0, 0));
                SyncCurrentGuestX18();
                if (void *blockBuf = getDataBuf(sampleBuffer)) {
                    size_t lenAtOffset = 0;
                    size_t totalLen = 0;
                    char *dataPtr = nullptr;
                    SyncCurrentGuestX18();
                    if (getPtr(blockBuf, 0, &lenAtOffset, &totalLen, &dataPtr) == 0 &&
                        dataPtr && lenAtOffset > 0) {
                        uint32_t inIdx = 0;
                        if (st.avVdecQueryInput(copy.ohDecoder, &inIdx, 2000 /* 2ms */) == 0) {
                            if (void *avBuf = st.avVdecGetInput(copy.ohDecoder, inIdx)) {
                                uint8_t *dst = st.avBufferGetAddr(avBuf);
                                const int32_t cap = st.avBufferGetCap(avBuf);
                                const size_t copyLen = (static_cast<size_t>(cap) < lenAtOffset)
                                    ? static_cast<size_t>(cap) : lenAtOffset;
                                if (dst && copyLen > 0) {
                                    std::memcpy(dst, dataPtr, copyLen);
                                    OhAvCodecBufferAttr attr {0, static_cast<int32_t>(copyLen), 0, 0};
                                    st.avBufferSetAttr(avBuf, &attr);
                                    st.avVdecPushInput(copy.ohDecoder, inIdx);
                                }
                            }
                        }
                        if (st.avVdecQueryOutput && st.avVdecFreeOutput) {
                            uint32_t outIdx = 0;
                            if (st.avVdecQueryOutput(copy.ohDecoder, &outIdx, 0) == 0) {
                                st.avVdecFreeOutput(copy.ohDecoder, outIdx);
                            }
                        }
                    }
                }
            }
        }
    }

    if (copy.callbackRecord.decompressionOutputCallback) {
        const uint64_t fnAddr = hm_pac_strip_instruction(
            reinterpret_cast<uint64_t>(copy.callbackRecord.decompressionOutputCallback));
        if (fnAddr) {
            CMTimeLocal pts {0, 1000, 1, 0};
            CMTimeLocal dur {33, 1000, 1, 0};
            SyncCurrentGuestX18();
            reinterpret_cast<decltype(copy.callbackRecord.decompressionOutputCallback)>(fnAddr)(
                copy.callbackRecord.decompressionOutputRefCon, sourceFrameRefCon, 0, 0, nullptr, pts, dur);
        }
    }
    return 0; // noErr
}

void HookVTDecompressionSessionInvalidate(void *session)
{
    GuestX18Guard guard;
    if (!session) return;
    auto &st = State();
    void *ohDec = nullptr;
    {
        std::lock_guard<std::mutex> lock(gAvCodecMutex);
        auto it = gVtSessions.find(session);
        if (it != gVtSessions.end()) {
            ohDec = it->second.ohDecoder;
            it->second.ohDecoder = nullptr;
            it->second.started = false;
        }
    }
    if (ohDec) {
        if (st.avVdecStop) st.avVdecStop(ohDec);
        if (st.avVdecDestroy) st.avVdecDestroy(ohDec);
    }
}

int32_t HookVTDecompressionSessionWaitForAsync(void *)
{
    GuestX18Guard guard;
    return 0; // noErr
}

void InstallVideoToolboxGotHooks()
{
    auto &ag = gAvCodecGuest.current();
    if (ag.vtGotPatched || !IsStandaloneAvCodecMode()) return;

    using DlsymFn = void *(*)(void *, const char *);
    using ImageCountFn = uint32_t (*)();
    using ImageHeaderFn = const void *(*)(uint32_t);
    using ImageSlideFn = intptr_t (*)(uint32_t);
    using ImageNameFn = const char *(*)(uint32_t);

    auto dlsymFn = reinterpret_cast<DlsymFn>(GuestObjcRuntimeSymbol("_dlsym"));
    if (!dlsymFn) return;
    void *const rtldDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
    auto resolve = [&](const char *sym) -> uint64_t {
        SyncCurrentGuestX18();
        void *p = dlsymFn(rtldDefault, sym);
        return p ? hm_pac_strip_instruction(reinterpret_cast<uint64_t>(p)) : 0;
    };

    const uint64_t tCreate = resolve("VTDecompressionSessionCreate");
    const uint64_t tDecode = resolve("VTDecompressionSessionDecodeFrame");
    const uint64_t tInvalidate = resolve("VTDecompressionSessionInvalidate");
    const uint64_t tWait = resolve("VTDecompressionSessionWaitForAsynchronousFrames");
    const uint64_t tHwSup = resolve("VTIsHardwareDecodeSupported");
    if (!tCreate && !tDecode && !tHwSup) return;

    const auto imgCountFn = reinterpret_cast<ImageCountFn>(hm_pac_sign_pointer(resolve("_dyld_image_count"), 0, 0));
    const auto imgHdrFn = reinterpret_cast<ImageHeaderFn>(hm_pac_sign_pointer(resolve("_dyld_get_image_header"), 0, 0));
    const auto imgSlideFn = reinterpret_cast<ImageSlideFn>(hm_pac_sign_pointer(resolve("_dyld_get_image_vmaddr_slide"), 0, 0));
    const auto imgNameFn = reinterpret_cast<ImageNameFn>(hm_pac_sign_pointer(resolve("_dyld_get_image_name"), 0, 0));
    if (!imgCountFn || !imgHdrFn || !imgSlideFn || !imgNameFn) return;

    struct MachHdr { uint32_t magic, cpu, sub, type, ncmds, sizeofcmds, flags, res; };
    struct LoadCmd { uint32_t cmd, cmdsize; };
    struct SegCmd { uint32_t cmd, cmdsize; char segname[16]; uint64_t vmaddr, vmsize, fileoff, filesize; uint32_t maxp, initp, nsects, flags; };
    struct Sect64 { char sectname[16], segname[16]; uint64_t addr, size; uint32_t off, align, reloff, nreloc, flags, r1, r2, r3; };

    const size_t pageSize = static_cast<size_t>(sysconf(_SC_PAGESIZE));
    const uint32_t count = imgCountFn();
    int totalPatched = 0;

    for (uint32_t i = 0; i < count; ++i) {
        SyncCurrentGuestX18();
        const char *name = imgNameFn(i);
        const auto *hdr = reinterpret_cast<const MachHdr *>(imgHdrFn(i));
        if (!name || !hdr || hdr->magic != 0xfeedfacfU) continue;
        if (std::strncmp(name, "/System/", 8) == 0 || std::strncmp(name, "/usr/lib/", 9) == 0) continue;
        const intptr_t slide = imgSlideFn(i);
        const uint8_t *cursor = reinterpret_cast<const uint8_t *>(hdr) + sizeof(MachHdr);
        for (uint32_t c = 0; c < hdr->ncmds; ++c) {
            const auto *lc = reinterpret_cast<const LoadCmd *>(cursor);
            if (lc->cmd == 0x19U) {
                const auto *seg = reinterpret_cast<const SegCmd *>(cursor);
                if (std::strncmp(seg->segname, "__DATA", 6) == 0 || std::strncmp(seg->segname, "__AUTH", 6) == 0) {
                    const auto *sects = reinterpret_cast<const Sect64 *>(cursor + sizeof(SegCmd));
                    for (uint32_t s = 0; s < seg->nsects; ++s) {
                        const auto &sec = sects[s];
                        if (std::strncmp(sec.sectname, "__got", 5) != 0 &&
                            std::strncmp(sec.sectname, "__la_symbol_ptr", 15) != 0 &&
                            std::strncmp(sec.sectname, "__auth_got", 10) != 0) continue;
                        if (sec.size < 8 || !sec.addr) continue;
                        auto *slots = reinterpret_cast<uint64_t *>(static_cast<uintptr_t>(sec.addr) + slide);
                        const size_t n = sec.size / sizeof(uint64_t);
                        for (size_t k = 0; k < n; ++k) {
                            const uint64_t stripped = hm_pac_strip_instruction(slots[k]);
                            uint64_t replacement = 0;
                            if (tCreate && stripped == tCreate) {
                                replacement = reinterpret_cast<uint64_t>(&HookVTDecompressionSessionCreate);
                            } else if (tDecode && stripped == tDecode) {
                                replacement = reinterpret_cast<uint64_t>(&HookVTDecompressionSessionDecodeFrame);
                            } else if (tInvalidate && stripped == tInvalidate) {
                                replacement = reinterpret_cast<uint64_t>(&HookVTDecompressionSessionInvalidate);
                            } else if (tWait && stripped == tWait) {
                                replacement = reinterpret_cast<uint64_t>(&HookVTDecompressionSessionWaitForAsync);
                            } else if (tHwSup && stripped == tHwSup) {
                                replacement = reinterpret_cast<uint64_t>(&HookVTIsHardwareDecodeSupported);
                            }
                            if (!replacement || slots[k] == replacement) continue;
                            const uintptr_t page = reinterpret_cast<uintptr_t>(&slots[k]) & ~(pageSize - 1);
                            if (mprotect(reinterpret_cast<void *>(page), pageSize, PROT_READ | PROT_WRITE) != 0) continue;
                            slots[k] = replacement;
                            ++totalPatched;
                        }
                    }
                }
            }
            cursor += lc->cmdsize;
        }
    }
    ag.vtGotPatched = true;
    if (totalPatched > 0) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosAVCodec",
            "Patched %{public}d VideoToolbox GOT entries", totalPatched);
    }
}

} // namespace

void ResetAvCodecKit()
{
    gAvCodecGuest.eraseCurrent();
    std::lock_guard<std::mutex> lock(gAvCodecMutex);
    auto &st = State();
    for (auto &kv : gAvPlayers) {
        if (kv.second.ohPlayer && st.avPlayerRelease) st.avPlayerRelease(kv.second.ohPlayer);
        if (kv.second.fd >= 0) ::close(kv.second.fd);
    }
    gAvPlayers.clear();
    gPlayerByItem.clear();
    gPlayerByLayer.clear();
    for (auto &kv : gVtSessions) {
        if (kv.second.ohDecoder) {
            if (st.avVdecStop) st.avVdecStop(kv.second.ohDecoder);
            if (st.avVdecDestroy) st.avVdecDestroy(kv.second.ohDecoder);
        }
    }
    gVtSessions.clear();
}

bool InstallAvCodecKit(GuestSceneCalls &calls)
{
    State().EnsureLoaded();
    if (!IsStandaloneAvCodecMode()) return false;
    auto &ag = gAvCodecGuest.current();
    if (ag.installed) return false;

    bool hookedAny = false;
    if (void *playerCls = calls.getClass("AVPlayer")) {
        SwizzleInstanceMethod(calls, playerCls, "play", reinterpret_cast<void *>(&HookAVPlayerPlay));
        SwizzleInstanceMethod(calls, playerCls, "pause", reinterpret_cast<void *>(&HookAVPlayerPause));
        SwizzleInstanceMethod(calls, playerCls, "rate", reinterpret_cast<void *>(&HookAVPlayerGetRate));
        SwizzleInstanceMethod(calls, playerCls, "setRate:", reinterpret_cast<void *>(&HookAVPlayerSetRate));
        SwizzleInstanceMethod(calls, playerCls, "volume", reinterpret_cast<void *>(&HookAVPlayerGetVolume));
        SwizzleInstanceMethod(calls, playerCls, "setVolume:", reinterpret_cast<void *>(&HookAVPlayerSetVolume));
        SwizzleInstanceMethod(calls, playerCls, "isMuted", reinterpret_cast<void *>(&HookAVPlayerIsMuted));
        SwizzleInstanceMethod(calls, playerCls, "setMuted:", reinterpret_cast<void *>(&HookAVPlayerSetMuted));
        SwizzleInstanceMethod(calls, playerCls, "status", reinterpret_cast<void *>(&HookAVPlayerStatus));
        SwizzleInstanceMethod(calls, playerCls, "currentTime", reinterpret_cast<void *>(&HookAVPlayerCurrentTime));
        SwizzleInstanceMethod(calls, playerCls, "seekToTime:", reinterpret_cast<void *>(&HookAVPlayerSeekToTime));
        SwizzleInstanceMethod(calls, playerCls, "seekToTime:completionHandler:",
            reinterpret_cast<void *>(&HookAVPlayerSeekToTimeCompletion));
        ag.origPlayerReplaceItem = SwizzleInstanceMethod(calls, playerCls, "replaceCurrentItemWithPlayerItem:",
            reinterpret_cast<void *>(&HookAVPlayerReplaceCurrentItem));
        ag.origPlayerDealloc = SwizzleInstanceMethod(calls, playerCls, "dealloc",
            reinterpret_cast<void *>(&HookAVPlayerDealloc));
        hookedAny = true;
    }
    if (void *itemCls = calls.getClass("AVPlayerItem")) {
        SwizzleInstanceMethod(calls, itemCls, "status", reinterpret_cast<void *>(&HookAVPlayerItemStatus));
        SwizzleInstanceMethod(calls, itemCls, "duration", reinterpret_cast<void *>(&HookAVPlayerItemDuration));
        SwizzleInstanceMethod(calls, itemCls, "isPlaybackLikelyToKeepUp", reinterpret_cast<void *>(&HookAVPlayerItemTrue));
        SwizzleInstanceMethod(calls, itemCls, "isPlaybackBufferEmpty", reinterpret_cast<void *>(&HookAVPlayerItemFalse));
        SwizzleInstanceMethod(calls, itemCls, "isPlaybackBufferFull", reinterpret_cast<void *>(&HookAVPlayerItemTrue));
        hookedAny = true;
    }
    if (void *layerCls = calls.getClass("AVPlayerLayer")) {
        ag.origLayerSetPlayer = SwizzleInstanceMethod(calls, layerCls, "setPlayer:",
            reinterpret_cast<void *>(&HookAVPlayerLayerSetPlayer));
        SwizzleInstanceMethod(calls, layerCls, "isReadyForDisplay",
            reinterpret_cast<void *>(&HookAVPlayerLayerReadyForDisplay));
        SwizzleInstanceMethod(calls, layerCls, "videoRect",
            reinterpret_cast<void *>(&HookAVPlayerLayerVideoRect));
        hookedAny = true;
    }
    InstallVideoToolboxGotHooks();
    if (hookedAny || ag.vtGotPatched) {
        ag.installed = true;
        return true;
    }
    return false;
}

void EnsureAvCodecKitLoaded()
{
    State().EnsureLoaded();
    if (IsStandaloneAvCodecMode() && !gAvCodecGuest.current().installed) {
        GuestSceneCalls calls;
        InstallAvCodecKit(calls);
    }
}

bool IsHardwareVideoDecodeSupported(uint32_t fourcc)
{
    auto &s = State();
    s.EnsureLoaded();
    switch (fourcc) {
        case 0x61766331u: return s.hwAvcDecode;
        case 0x68766331u:
        case 0x68657631u: return s.hwHevcDecode;
        case 0x76703039u: return s.hwVp9Decode;
        case 0x61763031u: return s.hwAv1Decode;
        default: return false;
    }
}

bool IsAudioDecodeSupported(uint32_t fourcc)
{
    auto &s = State();
    s.EnsureLoaded();
    switch (fourcc) {
        case 0x61616320u: return s.audioAacDecode;
        case 0x2e6d7033u: return s.audioMp3Decode;
        case 0x666c6163u: return s.audioFlacDecode;
        case 0x6f707573u: return s.audioOpusDecode;
        default: return false;
    }
}

} // namespace hm::probe::kits
#else
namespace hm::probe::kits {
void EnsureAvCodecKitLoaded() {}
void ResetAvCodecKit() {}
bool InstallAvCodecKit(GuestSceneCalls &) { return false; }
bool IsHardwareVideoDecodeSupported(uint32_t) { return false; }
bool IsAudioDecodeSupported(uint32_t) { return false; }
} // namespace hm::probe::kits
#endif
