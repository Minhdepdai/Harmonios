#include "avcodec_kit.h"
#include "../common/kit_common.h"

#include <dlfcn.h>
#include <mutex>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

struct AvCodecKitState {
    std::once_flag initOnce;

    using AvGetCapFn = void *(*)(const char *mime, bool isEncoder);
    using AvGetCapByCatFn = void *(*)(const char *mime, bool isEncoder, int32_t category);
    using AvCapIsHwFn = bool (*)(void *cap);
    using AvCapGetNameFn = const char *(*)(void *cap);
    using AvVdecCreateByMimeFn = void *(*)(const char *mime);
    using AvVdecDestroyFn = int32_t (*)(void *codec);
    using AvAdecCreateByMimeFn = void *(*)(const char *mime);
    using AvAdecDestroyFn = int32_t (*)(void *codec);

    AvGetCapFn avGetCap = nullptr;
    AvGetCapByCatFn avGetCapByCategory = nullptr;
    AvCapIsHwFn avCapIsHardware = nullptr;
    AvCapGetNameFn avCapGetName = nullptr;
    AvVdecCreateByMimeFn avVdecCreateByMime = nullptr;
    AvVdecDestroyFn avVdecDestroy = nullptr;
    AvAdecCreateByMimeFn avAdecCreateByMime = nullptr;
    AvAdecDestroyFn avAdecDestroy = nullptr;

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
            if (void *h = dlopen("libnative_media_vdec.so", RTLD_LAZY | RTLD_LOCAL)) {
                avVdecCreateByMime = reinterpret_cast<AvVdecCreateByMimeFn>(
                    dlsym(h, "OH_VideoDecoder_CreateByMime"));
                avVdecDestroy = reinterpret_cast<AvVdecDestroyFn>(dlsym(h, "OH_VideoDecoder_Destroy"));
            }
            if (void *h = dlopen("libnative_media_adec.so", RTLD_LAZY | RTLD_LOCAL)) {
                avAdecCreateByMime = reinterpret_cast<AvAdecCreateByMimeFn>(
                    dlsym(h, "OH_AudioDecoder_CreateByMime"));
                avAdecDestroy = reinterpret_cast<AvAdecDestroyFn>(dlsym(h, "OH_AudioDecoder_Destroy"));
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
                "AVCodec Kit: vdec=%{public}d adec=%{public}d hw(avc=%{public}d hevc=%{public}d vp9=%{public}d av1=%{public}d) audio(aac=%{public}d mp3=%{public}d flac=%{public}d opus=%{public}d)",
                avVdecCreateByMime != nullptr, avAdecCreateByMime != nullptr,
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

} // namespace

void EnsureAvCodecKitLoaded() { State().EnsureLoaded(); }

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
#endif
