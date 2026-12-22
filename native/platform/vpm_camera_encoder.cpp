#include "vpm_camera_bridge.h"

#include <arpa/inet.h>
#include <algorithm>
#include <atomic>
#include <cerrno>
#include <chrono>
#include <condition_variable>
#include <cstdio>
#include <cstring>
#include <deque>
#include <dlfcn.h>
#include <fcntl.h>
#include <memory>
#include <mutex>
#include <sys/socket.h>
#include <thread>
#include <unistd.h>
#include <vector>

#if defined(__OHOS__)
#include <hilog/log.h>
#include <multimedia/player_framework/native_avbuffer.h>
#include <multimedia/player_framework/native_avbuffer_info.h>
#include <multimedia/player_framework/native_avcapability.h>
#include <multimedia/player_framework/native_avcodec_base.h>
#include <multimedia/player_framework/native_avcodec_videoencoder.h>
#include <multimedia/player_framework/native_averrors.h>
#include <multimedia/player_framework/native_avformat.h>
#define VPM_VENC_LOGI(fmt, ...) OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosVenc", fmt, ##__VA_ARGS__)
#define VPM_VENC_LOGW(fmt, ...) OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosVenc", fmt, ##__VA_ARGS__)

namespace {

struct OhVencSymbols {
    std::once_flag once;
    bool loaded = false;

    const char *mimeAvc = nullptr;
    const char *keyWidth = nullptr;
    const char *keyHeight = nullptr;
    const char *keyPixelFormat = nullptr;
    const char *keyBitrate = nullptr;
    const char *keyFrameRate = nullptr;
    const char *keyIFrameInterval = nullptr;
    const char *keyBitrateMode = nullptr;
    const char *keyProfile = nullptr;
    const char *keyRequestIFrame = nullptr;
    const char *keyVideoStride = nullptr;
    const char *keyVideoSliceHeight = nullptr;

    OH_AVCapability *(*getCapByCategory)(const char *, bool, OH_AVCodecCategory) = nullptr;
    bool (*capIsHardware)(OH_AVCapability *) = nullptr;
    const char *(*capGetName)(OH_AVCapability *) = nullptr;
    bool (*capIsVideoSizeSupported)(OH_AVCapability *, int32_t, int32_t) = nullptr;
    OH_AVErrCode (*capGetSupportedPixFmts)(OH_AVCapability *, const int32_t **, uint32_t *) = nullptr;

    OH_AVCodec *(*createByName)(const char *) = nullptr;
    OH_AVErrCode (*destroy)(OH_AVCodec *) = nullptr;
    OH_AVErrCode (*registerCallback)(OH_AVCodec *, OH_AVCodecCallback, void *) = nullptr;
    OH_AVErrCode (*configure)(OH_AVCodec *, OH_AVFormat *) = nullptr;
    OH_AVErrCode (*prepare)(OH_AVCodec *) = nullptr;
    OH_AVErrCode (*start)(OH_AVCodec *) = nullptr;
    OH_AVErrCode (*stop)(OH_AVCodec *) = nullptr;
    OH_AVErrCode (*setParameter)(OH_AVCodec *, OH_AVFormat *) = nullptr;
    OH_AVFormat *(*getInputDescription)(OH_AVCodec *) = nullptr;
    OH_AVErrCode (*pushInputBuffer)(OH_AVCodec *, uint32_t) = nullptr;
    OH_AVErrCode (*freeOutputBuffer)(OH_AVCodec *, uint32_t) = nullptr;

    OH_AVFormat *(*fmtCreate)(void) = nullptr;
    void (*fmtDestroy)(OH_AVFormat *) = nullptr;
    bool (*fmtSetInt)(OH_AVFormat *, const char *, int32_t) = nullptr;
    bool (*fmtSetLong)(OH_AVFormat *, const char *, int64_t) = nullptr;
    bool (*fmtSetDouble)(OH_AVFormat *, const char *, double) = nullptr;
    bool (*fmtGetInt)(OH_AVFormat *, const char *, int32_t *) = nullptr;

    uint8_t *(*bufGetAddr)(OH_AVBuffer *) = nullptr;
    OH_AVErrCode (*bufGetAttr)(OH_AVBuffer *, OH_AVCodecBufferAttr *) = nullptr;
    OH_AVErrCode (*bufSetAttr)(OH_AVBuffer *, const OH_AVCodecBufferAttr *) = nullptr;

    template <typename T>
    static bool LoadSym(void *h, const char *name, T &out)
    {
        out = reinterpret_cast<T>(dlsym(h, name));
        return out != nullptr;
    }

    static const char *LoadKey(void *h, const char *name)
    {
        auto *ptr = reinterpret_cast<const char **>(dlsym(h, name));
        return (ptr && *ptr) ? *ptr : nullptr;
    }

    bool Load()
    {
        std::call_once(once, [this]() {
            void *venc = dlopen("libnative_media_venc.so", RTLD_LAZY | RTLD_LOCAL);
            void *base = dlopen("libnative_media_codecbase.so", RTLD_LAZY | RTLD_LOCAL);
            void *core = dlopen("libnative_media_core.so", RTLD_LAZY | RTLD_LOCAL);
            if (!venc || !base || !core) {
                VPM_VENC_LOGW("dlopen failed: venc=%{public}d base=%{public}d core=%{public}d",
                    venc != nullptr, base != nullptr, core != nullptr);
                return;
            }
            mimeAvc = LoadKey(base, "OH_AVCODEC_MIMETYPE_VIDEO_AVC");
            keyWidth = LoadKey(base, "OH_MD_KEY_WIDTH");
            keyHeight = LoadKey(base, "OH_MD_KEY_HEIGHT");
            keyPixelFormat = LoadKey(base, "OH_MD_KEY_PIXEL_FORMAT");
            keyBitrate = LoadKey(base, "OH_MD_KEY_BITRATE");
            keyFrameRate = LoadKey(base, "OH_MD_KEY_FRAME_RATE");
            keyIFrameInterval = LoadKey(base, "OH_MD_KEY_I_FRAME_INTERVAL");
            keyBitrateMode = LoadKey(base, "OH_MD_KEY_VIDEO_ENCODE_BITRATE_MODE");
            keyProfile = LoadKey(base, "OH_MD_KEY_PROFILE");
            keyRequestIFrame = LoadKey(base, "OH_MD_KEY_REQUEST_I_FRAME");
            keyVideoStride = LoadKey(base, "OH_MD_KEY_VIDEO_STRIDE");
            keyVideoSliceHeight = LoadKey(base, "OH_MD_KEY_VIDEO_SLICE_HEIGHT");

            bool ok = (mimeAvc && keyWidth && keyHeight && keyPixelFormat && keyBitrate);
            ok &= LoadSym(base, "OH_AVCodec_GetCapabilityByCategory", getCapByCategory);
            ok &= LoadSym(base, "OH_AVCapability_IsHardware", capIsHardware);
            ok &= LoadSym(base, "OH_AVCapability_GetName", capGetName);
            ok &= LoadSym(base, "OH_AVCapability_IsVideoSizeSupported", capIsVideoSizeSupported);
            ok &= LoadSym(base, "OH_AVCapability_GetVideoSupportedPixelFormats", capGetSupportedPixFmts);

            ok &= LoadSym(venc, "OH_VideoEncoder_CreateByName", createByName);
            ok &= LoadSym(venc, "OH_VideoEncoder_Destroy", destroy);
            ok &= LoadSym(venc, "OH_VideoEncoder_RegisterCallback", registerCallback);
            ok &= LoadSym(venc, "OH_VideoEncoder_Configure", configure);
            ok &= LoadSym(venc, "OH_VideoEncoder_Prepare", prepare);
            ok &= LoadSym(venc, "OH_VideoEncoder_Start", start);
            ok &= LoadSym(venc, "OH_VideoEncoder_Stop", stop);
            ok &= LoadSym(venc, "OH_VideoEncoder_SetParameter", setParameter);
            ok &= LoadSym(venc, "OH_VideoEncoder_GetInputDescription", getInputDescription);
            ok &= LoadSym(venc, "OH_VideoEncoder_PushInputBuffer", pushInputBuffer);
            ok &= LoadSym(venc, "OH_VideoEncoder_FreeOutputBuffer", freeOutputBuffer);

            ok &= LoadSym(core, "OH_AVFormat_Create", fmtCreate);
            ok &= LoadSym(core, "OH_AVFormat_Destroy", fmtDestroy);
            ok &= LoadSym(core, "OH_AVFormat_SetIntValue", fmtSetInt);
            ok &= LoadSym(core, "OH_AVFormat_SetLongValue", fmtSetLong);
            ok &= LoadSym(core, "OH_AVFormat_SetDoubleValue", fmtSetDouble);
            ok &= LoadSym(core, "OH_AVFormat_GetIntValue", fmtGetInt);
            ok &= LoadSym(core, "OH_AVBuffer_GetAddr", bufGetAddr);
            ok &= LoadSym(core, "OH_AVBuffer_GetBufferAttr", bufGetAttr);
            ok &= LoadSym(core, "OH_AVBuffer_SetBufferAttr", bufSetAttr);
            loaded = ok;
            if (!ok) {
                VPM_VENC_LOGW("Missing OHOS AVCodec VideoEncoder symbols; falling back to guest SW encoder");
            }
        });
        return loaded;
    }
};

OhVencSymbols &VencSyms()
{
    static OhVencSymbols s;
    return s;
}

bool ReadAllFd(int fd, void *buf, size_t len)
{
    auto *p = static_cast<uint8_t *>(buf);
    while (len > 0) {
        ssize_t n;
        do {
            n = ::recv(fd, p, len, 0);
        } while (n < 0 && errno == EINTR);
        if (n <= 0) return false;
        p += n;
        len -= static_cast<size_t>(n);
    }
    return true;
}

bool WriteAllFd(int fd, const void *buf, size_t len)
{
    const auto *p = static_cast<const uint8_t *>(buf);
    while (len > 0) {
        ssize_t n;
        do {
            n = ::send(fd, p, len, MSG_NOSIGNAL);
        } while (n < 0 && errno == EINTR);
        if (n <= 0) return false;
        p += n;
        len -= static_cast<size_t>(n);
    }
    return true;
}

size_t FindStartCode(const uint8_t *p, size_t pos, size_t end)
{
    while (pos + 3 <= end) {
        if (p[pos] == 0 && p[pos + 1] == 0 &&
            (p[pos + 2] == 1 || (p[pos + 2] == 0 && pos + 3 < end && p[pos + 3] == 1))) {
            return pos;
        }
        ++pos;
    }
    return end;
}

void ExtractSpsPps(const uint8_t *data, size_t len,
                   std::vector<uint8_t> &sps, std::vector<uint8_t> &pps)
{
    size_t pos = FindStartCode(data, 0, len);
    while (pos < len) {
        const size_t scLen = (pos + 2 < len && data[pos + 2] == 1) ? 3 : 4;
        const size_t begin = pos + scLen;
        const size_t next = FindStartCode(data, begin, len);
        if (begin < next) {
            const uint8_t nalType = data[begin] & 0x1fu;
            if (nalType == 7 && sps.empty()) {
                sps.assign(data + begin, data + next);
            } else if (nalType == 8 && pps.empty()) {
                pps.assign(data + begin, data + next);
            }
        }
        pos = next;
    }
}

struct InputSlot {
    uint32_t index = 0;
    OH_AVBuffer *buffer = nullptr;
};

struct VencSession {
    int hostFd = -1;
    int32_t width = 0;
    int32_t height = 0;
    int32_t stride = 0;
    int32_t sliceHeight = 0;
    OH_AVCodec *codec = nullptr;

    std::mutex mutex;
    std::condition_variable cv;
    std::deque<InputSlot> freeInputs;
    bool error = false;
    bool stopped = false;

    bool probeDone = false;
    std::vector<uint8_t> sps;
    std::vector<uint8_t> pps;
    std::mutex sendMutex;

    void Shutdown()
    {
        auto &s = VencSyms();
        {
            std::lock_guard<std::mutex> lock(mutex);
            stopped = true;
            cv.notify_all();
        }
        if (codec) {
            s.stop(codec);
            s.destroy(codec);
            codec = nullptr;
        }
        if (hostFd >= 0) {
            ::shutdown(hostFd, SHUT_RDWR);
            ::close(hostFd);
            hostFd = -1;
        }
    }
};

void OnVencError(OH_AVCodec *, int32_t errorCode, void *userData)
{
    auto *st = static_cast<VencSession *>(userData);
    VPM_VENC_LOGW("OH_VideoEncoder error=%{public}d", errorCode);
    std::lock_guard<std::mutex> lock(st->mutex);
    st->error = true;
    st->cv.notify_all();
}

void OnVencStreamChanged(OH_AVCodec *, OH_AVFormat *, void *) {}

void OnVencNeedInput(OH_AVCodec *, uint32_t index, OH_AVBuffer *buffer, void *userData)
{
    auto *st = static_cast<VencSession *>(userData);
    std::lock_guard<std::mutex> lock(st->mutex);
    if (!st->stopped) {
        st->freeInputs.push_back(InputSlot {index, buffer});
        st->cv.notify_all();
    }
}

void OnVencNewOutput(OH_AVCodec *codec, uint32_t index, OH_AVBuffer *buffer, void *userData)
{
    auto *st = static_cast<VencSession *>(userData);
    auto &s = VencSyms();
    OH_AVCodecBufferAttr attr {};
    const uint8_t *addr = s.bufGetAddr(buffer);
    if (s.bufGetAttr(buffer, &attr) != AV_ERR_OK || !addr || attr.size <= 0) {
        s.freeOutputBuffer(codec, index);
        return;
    }

    const uint8_t *data = addr + attr.offset;
    const size_t size = static_cast<size_t>(attr.size);
    const bool isCodecData = (attr.flags & AVCODEC_BUFFER_FLAGS_CODEC_DATA) != 0;
    const bool isSync = (attr.flags & AVCODEC_BUFFER_FLAGS_SYNC_FRAME) != 0;

    bool shouldSend = false;
    {
        std::lock_guard<std::mutex> lock(st->mutex);
        if (!st->probeDone) {
            ExtractSpsPps(data, size, st->sps, st->pps);
            if (!st->sps.empty() && !st->pps.empty()) {
                st->probeDone = true;
                st->cv.notify_all();
            }
        } else if (!isCodecData && !st->stopped && !st->error) {
            shouldSend = true;
        }
    }

    if (shouldSend) {
        std::lock_guard<std::mutex> slock(st->sendMutex);
        if (st->hostFd >= 0 && size <= 4 * 1024 * 1024) {
            const int32_t signedLen = isSync ? static_cast<int32_t>(size) : -static_cast<int32_t>(size);
            const uint32_t netLen = htonl(static_cast<uint32_t>(signedLen));
            if (!WriteAllFd(st->hostFd, &netLen, sizeof(netLen)) ||
                !WriteAllFd(st->hostFd, data, size)) {
                std::lock_guard<std::mutex> lock(st->mutex);
                st->error = true;
                st->cv.notify_all();
            }
        }
    }

    s.freeOutputBuffer(codec, index);
}

void CopyNv12ToInputBuffer(const VencSession *st, OH_AVBuffer *buf, const uint8_t *nv12)
{
    auto &s = VencSyms();
    uint8_t *dst = s.bufGetAddr(buf);
    if (!dst) return;
    const int32_t w = st->width;
    const int32_t h = st->height;
    const int32_t stride = st->stride > 0 ? st->stride : w;
    const int32_t sliceH = st->sliceHeight > 0 ? st->sliceHeight : h;

    for (int32_t y = 0; y < h; ++y) {
        std::memcpy(dst + static_cast<size_t>(y) * stride, nv12 + static_cast<size_t>(y) * w, w);
    }
    const uint8_t *srcUv = nv12 + static_cast<size_t>(w) * h;
    uint8_t *dstUv = dst + static_cast<size_t>(stride) * sliceH;
    for (int32_t y = 0; y < h / 2; ++y) {
        std::memcpy(dstUv + static_cast<size_t>(y) * stride, srcUv + static_cast<size_t>(y) * w, w);
    }
}

void RunEncoderSession(int hostFd)
{
    auto &s = VencSyms();
    auto st = std::make_unique<VencSession>();
    st->hostFd = hostFd;

    uint32_t dims[2] {};
    if (!ReadAllFd(hostFd, dims, sizeof(dims))) {
        st->Shutdown();
        return;
    }
    st->width = static_cast<int32_t>(ntohl(dims[0]));
    st->height = static_cast<int32_t>(ntohl(dims[1]));
    if (st->width < 16 || st->height < 16 || (st->width & 1) || (st->height & 1) ||
        st->width > 4096 || st->height > 4096) {
        st->Shutdown();
        return;
    }

    OH_AVCapability *cap = s.getCapByCategory(s.mimeAvc, true, HARDWARE);
    if (!cap || !s.capIsHardware(cap) ||
        !s.capIsVideoSizeSupported(cap, st->width, st->height)) {
        VPM_VENC_LOGW("No HW H.264 encoder for %{public}dx%{public}d", st->width, st->height);
        st->Shutdown();
        return;
    }

    const int32_t *pixFmts = nullptr;
    uint32_t pixCount = 0;
    bool supportsNv12 = false;
    if (s.capGetSupportedPixFmts(cap, &pixFmts, &pixCount) == AV_ERR_OK && pixFmts) {
        for (uint32_t i = 0; i < pixCount; ++i) {
            if (pixFmts[i] == AV_PIXEL_FORMAT_NV12) {
                supportsNv12 = true;
                break;
            }
        }
    }
    if (!supportsNv12) {
        VPM_VENC_LOGW("HW H.264 encoder does not advertise NV12");
        st->Shutdown();
        return;
    }

    const char *codecName = s.capGetName(cap);
    st->codec = codecName ? s.createByName(codecName) : nullptr;
    if (!st->codec) {
        st->Shutdown();
        return;
    }

    OH_AVCodecCallback cb {OnVencError, OnVencStreamChanged, OnVencNeedInput, OnVencNewOutput};
    if (s.registerCallback(st->codec, cb, st.get()) != AV_ERR_OK) {
        st->Shutdown();
        return;
    }

    OH_AVFormat *fmt = s.fmtCreate();
    if (!fmt) {
        st->Shutdown();
        return;
    }
    const int64_t bitrate = std::clamp<int64_t>(
        static_cast<int64_t>(st->width) * st->height * 6, 2000000, 20000000);
    s.fmtSetInt(fmt, s.keyWidth, st->width);
    s.fmtSetInt(fmt, s.keyHeight, st->height);
    s.fmtSetInt(fmt, s.keyPixelFormat, AV_PIXEL_FORMAT_NV12);
    s.fmtSetLong(fmt, s.keyBitrate, bitrate);
    if (s.keyFrameRate) s.fmtSetDouble(fmt, s.keyFrameRate, 30.0);
    if (s.keyIFrameInterval) s.fmtSetInt(fmt, s.keyIFrameInterval, 1000);
    if (s.keyBitrateMode) s.fmtSetInt(fmt, s.keyBitrateMode, BITRATE_MODE_CBR);
    if (s.keyProfile) s.fmtSetInt(fmt, s.keyProfile, AVC_PROFILE_HIGH);

    const OH_AVErrCode cfgErr = s.configure(st->codec, fmt);
    s.fmtDestroy(fmt);
    if (cfgErr != AV_ERR_OK) {
        VPM_VENC_LOGW("OH_VideoEncoder_Configure failed err=%{public}d", static_cast<int>(cfgErr));
        st->Shutdown();
        return;
    }

    st->stride = st->width;
    st->sliceHeight = st->height;
    if (OH_AVFormat *inDesc = s.getInputDescription(st->codec)) {
        int32_t stride = 0, sliceH = 0;
        if (s.keyVideoStride && s.fmtGetInt(inDesc, s.keyVideoStride, &stride) && stride >= st->width) {
            st->stride = stride;
        }
        if (s.keyVideoSliceHeight && s.fmtGetInt(inDesc, s.keyVideoSliceHeight, &sliceH) && sliceH >= st->height) {
            st->sliceHeight = sliceH;
        }
        s.fmtDestroy(inDesc);
    }

    if (s.prepare(st->codec) != AV_ERR_OK || s.start(st->codec) != AV_ERR_OK) {
        VPM_VENC_LOGW("OH_VideoEncoder prepare/start failed");
        st->Shutdown();
        return;
    }

    // Submit a black NV12 probe frame to extract SPS/PPS before accepting real frames.
    const size_t nv12Bytes = static_cast<size_t>(st->width) * st->height * 3 / 2;
    std::vector<uint8_t> probe(nv12Bytes, 128);
    std::memset(probe.data(), 16, static_cast<size_t>(st->width) * st->height);

    InputSlot slot {};
    {
        std::unique_lock<std::mutex> lock(st->mutex);
        if (!st->cv.wait_for(lock, std::chrono::milliseconds(1500),
                [&]() { return !st->freeInputs.empty() || st->error || st->stopped; }) ||
            st->freeInputs.empty()) {
            st->Shutdown();
            return;
        }
        slot = st->freeInputs.front();
        st->freeInputs.pop_front();
    }
    CopyNv12ToInputBuffer(st.get(), slot.buffer, probe.data());
    OH_AVCodecBufferAttr pattr {0, static_cast<int32_t>(
        static_cast<size_t>(st->stride) * st->sliceHeight * 3 / 2), 0, AVCODEC_BUFFER_FLAGS_NONE};
    s.bufSetAttr(slot.buffer, &pattr);
    s.pushInputBuffer(st->codec, slot.index);

    std::vector<uint8_t> sps, pps;
    {
        std::unique_lock<std::mutex> lock(st->mutex);
        if (!st->cv.wait_for(lock, std::chrono::milliseconds(1500),
                [&]() { return st->probeDone || st->error || st->stopped; }) ||
            !st->probeDone) {
            VPM_VENC_LOGW("Timed out waiting for SPS/PPS from HW H.264 encoder");
            st->Shutdown();
            return;
        }
        sps = st->sps;
        pps = st->pps;
    }

    uint32_t hdr[2] {htonl(static_cast<uint32_t>(sps.size())), htonl(static_cast<uint32_t>(pps.size()))};
    {
        std::lock_guard<std::mutex> slock(st->sendMutex);
        if (!WriteAllFd(hostFd, hdr, sizeof(hdr)) ||
            !WriteAllFd(hostFd, sps.data(), sps.size()) ||
            !WriteAllFd(hostFd, pps.data(), pps.size())) {
            st->Shutdown();
            return;
        }
    }

    VPM_VENC_LOGI("HW H.264 encoder ready: %{public}dx%{public}d stride=%{public}d slice=%{public}d sps=%{public}zu pps=%{public}zu",
        st->width, st->height, st->stride, st->sliceHeight, sps.size(), pps.size());

    std::vector<uint8_t> frame(1 + nv12Bytes);
    int64_t ptsUs = 33333;
    bool firstRealFrame = true;
    while (ReadAllFd(hostFd, frame.data(), frame.size())) {
        const bool forceSync = firstRealFrame || (frame[0] != 0);
        firstRealFrame = false;

        InputSlot in {};
        {
            std::unique_lock<std::mutex> lock(st->mutex);
            if (!st->cv.wait_for(lock, std::chrono::milliseconds(2000),
                    [&]() { return !st->freeInputs.empty() || st->error || st->stopped; }) ||
                st->freeInputs.empty()) {
                break;
            }
            in = st->freeInputs.front();
            st->freeInputs.pop_front();
        }

        if (forceSync && s.keyRequestIFrame) {
            if (OH_AVFormat *pf = s.fmtCreate()) {
                s.fmtSetInt(pf, s.keyRequestIFrame, 1);
                s.setParameter(st->codec, pf);
                s.fmtDestroy(pf);
            }
        }

        CopyNv12ToInputBuffer(st.get(), in.buffer, frame.data() + 1);
        OH_AVCodecBufferAttr attr {ptsUs, static_cast<int32_t>(
            static_cast<size_t>(st->stride) * st->sliceHeight * 3 / 2), 0, AVCODEC_BUFFER_FLAGS_NONE};
        ptsUs += 33333;
        s.bufSetAttr(in.buffer, &attr);
        if (s.pushInputBuffer(st->codec, in.index) != AV_ERR_OK) {
            break;
        }
    }

    st->Shutdown();
    VPM_VENC_LOGI("HW H.264 encoder session closed");
}

} // namespace

extern "C" int hm_camera_open_encoder(int flags)
{
    if ((flags & O_ACCMODE) != O_RDWR) {
        errno = EACCES;
        return -1;
    }
    if (!VencSyms().Load()) {
        errno = ENODEV;
        return -1;
    }
    int sv[2] {-1, -1};
    if (::socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, sv) != 0) {
        return -1;
    }
    std::thread(RunEncoderSession, sv[0]).detach();
    return sv[1];
}
#else
extern "C" int hm_camera_open_encoder(int)
{
    errno = ENODEV;
    return -1;
}
#endif
