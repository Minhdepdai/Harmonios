#include "vpm_camera_bridge.h"

#include <algorithm>
#include <atomic>
#include <cerrno>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <dlfcn.h>
#include <fcntl.h>
#include <memory>
#include <mutex>
#include <poll.h>
#include <sys/socket.h>
#include <thread>
#include <time.h>
#include <unistd.h>
#include <unordered_map>
#include <vector>

#if defined(__OHOS__)
#include <hilog/log.h>
#include <multimedia/image_framework/image/image_native.h>
#include <multimedia/image_framework/image/image_receiver_native.h>
#include <native_buffer/native_buffer.h>
#include <ohcamera/camera.h>
#include <ohcamera/camera_input.h>
#include <ohcamera/camera_manager.h>
#include <ohcamera/capture_session.h>
#include <ohcamera/preview_output.h>
#define VPM_CAM_LOGI(fmt, ...) OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCamera", fmt, ##__VA_ARGS__)
#define VPM_CAM_LOGW(fmt, ...) OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCamera", fmt, ##__VA_ARGS__)
#else
#define VPM_CAM_LOGI(fmt, ...) ((void)0)
#define VPM_CAM_LOGW(fmt, ...) ((void)0)
#endif

namespace {
std::atomic<bool> gCameraPermissionGranted {false};
std::atomic<uint64_t> gCameraStreamsOpened {0};
std::atomic<uint64_t> gCameraFramesSent {0};
} // namespace

void hm_vpm_hw_set_camera_permission(bool granted)
{
    gCameraPermissionGranted.store(granted, std::memory_order_release);
    VPM_CAM_LOGI("Camera permission updated -> %{public}d", granted ? 1 : 0);
}

bool hm_vpm_hw_is_camera_permission_granted()
{
    return gCameraPermissionGranted.load(std::memory_order_acquire);
}

std::string hm_vpm_camera_status_json()
{
    char buf[160];
    std::snprintf(
        buf,
        sizeof(buf),
        "{\"permission\":%s,\"streamsOpened\":%llu,\"framesSent\":%llu}",
        hm_vpm_hw_is_camera_permission_granted() ? "true" : "false",
        static_cast<unsigned long long>(gCameraStreamsOpened.load(std::memory_order_relaxed)),
        static_cast<unsigned long long>(gCameraFramesSent.load(std::memory_order_relaxed)));
    return std::string(buf);
}

#if defined(__OHOS__)
namespace {

struct FrameSize {
    uint32_t width;
    uint32_t height;
};

struct OhCameraSymbols {
    std::once_flag once;
    bool loaded = false;

    // libohcamera.so
    Camera_ErrorCode (*getCameraManager)(Camera_Manager **) = nullptr;
    Camera_ErrorCode (*deleteCameraManager)(Camera_Manager *) = nullptr;
    Camera_ErrorCode (*getSupportedCameras)(Camera_Manager *, Camera_Device **, uint32_t *) = nullptr;
    Camera_ErrorCode (*deleteSupportedCameras)(Camera_Manager *, Camera_Device *, uint32_t) = nullptr;
    Camera_ErrorCode (*getOutputCapability)(Camera_Manager *, const Camera_Device *, Camera_OutputCapability **) = nullptr;
    Camera_ErrorCode (*deleteOutputCapability)(Camera_Manager *, Camera_OutputCapability *) = nullptr;
    Camera_ErrorCode (*createCameraInput)(Camera_Manager *, const Camera_Device *, Camera_Input **) = nullptr;
    Camera_ErrorCode (*createCaptureSession)(Camera_Manager *, Camera_CaptureSession **) = nullptr;
    Camera_ErrorCode (*createPreviewOutput)(Camera_Manager *, const Camera_Profile *, const char *, Camera_PreviewOutput **) = nullptr;

    Camera_ErrorCode (*inputOpen)(Camera_Input *) = nullptr;
    Camera_ErrorCode (*inputClose)(Camera_Input *) = nullptr;
    Camera_ErrorCode (*inputRelease)(Camera_Input *) = nullptr;

    Camera_ErrorCode (*sessionBeginConfig)(Camera_CaptureSession *) = nullptr;
    Camera_ErrorCode (*sessionAddInput)(Camera_CaptureSession *, Camera_Input *) = nullptr;
    Camera_ErrorCode (*sessionAddPreviewOutput)(Camera_CaptureSession *, Camera_PreviewOutput *) = nullptr;
    Camera_ErrorCode (*sessionCommitConfig)(Camera_CaptureSession *) = nullptr;
    Camera_ErrorCode (*sessionStart)(Camera_CaptureSession *) = nullptr;
    Camera_ErrorCode (*sessionStop)(Camera_CaptureSession *) = nullptr;
    Camera_ErrorCode (*sessionRelease)(Camera_CaptureSession *) = nullptr;

    Camera_ErrorCode (*previewRelease)(Camera_PreviewOutput *) = nullptr;

    // libimage_receiver.so
    Image_ErrorCode (*optsCreate)(OH_ImageReceiverOptions **) = nullptr;
    Image_ErrorCode (*optsSetSize)(OH_ImageReceiverOptions *, Image_Size) = nullptr;
    Image_ErrorCode (*optsSetCapacity)(OH_ImageReceiverOptions *, int32_t) = nullptr;
    Image_ErrorCode (*optsRelease)(OH_ImageReceiverOptions *) = nullptr;
    Image_ErrorCode (*receiverCreate)(OH_ImageReceiverOptions *, OH_ImageReceiverNative **) = nullptr;
    Image_ErrorCode (*receiverGetSurfaceId)(OH_ImageReceiverNative *, uint64_t *) = nullptr;
    Image_ErrorCode (*receiverOn)(OH_ImageReceiverNative *, OH_ImageReceiver_OnCallback) = nullptr;
    Image_ErrorCode (*receiverOff)(OH_ImageReceiverNative *) = nullptr;
    Image_ErrorCode (*receiverReadLatest)(OH_ImageReceiverNative *, OH_ImageNative **) = nullptr;
    Image_ErrorCode (*receiverRelease)(OH_ImageReceiverNative *) = nullptr;

    // libohimage.so
    Image_ErrorCode (*imgGetSize)(OH_ImageNative *, Image_Size *) = nullptr;
    Image_ErrorCode (*imgGetComponentTypes)(OH_ImageNative *, uint32_t **, size_t *) = nullptr;
    Image_ErrorCode (*imgGetByteBuffer)(OH_ImageNative *, uint32_t, OH_NativeBuffer **) = nullptr;
    Image_ErrorCode (*imgGetBufferSize)(OH_ImageNative *, uint32_t, size_t *) = nullptr;
    Image_ErrorCode (*imgGetRowStride)(OH_ImageNative *, uint32_t, int32_t *) = nullptr;
    Image_ErrorCode (*imgGetPixelStride)(OH_ImageNative *, uint32_t, int32_t *) = nullptr;
    Image_ErrorCode (*imgGetTimestamp)(OH_ImageNative *, int64_t *) = nullptr;
    Image_ErrorCode (*imgRelease)(OH_ImageNative *) = nullptr;

    // libnative_buffer.so
    void (*nbGetConfig)(OH_NativeBuffer *, OH_NativeBuffer_Config *) = nullptr;
    int32_t (*nbMap)(OH_NativeBuffer *, void **) = nullptr;
    int32_t (*nbUnmap)(OH_NativeBuffer *) = nullptr;

    template <typename T>
    static bool LoadSym(void *h, const char *name, T &out)
    {
        out = reinterpret_cast<T>(dlsym(h, name));
        return out != nullptr;
    }

    bool Load()
    {
        std::call_once(once, [this]() {
            void *cam = dlopen("libohcamera.so", RTLD_LAZY | RTLD_LOCAL);
            void *rcv = dlopen("libimage_receiver.so", RTLD_LAZY | RTLD_LOCAL);
            void *img = dlopen("libohimage.so", RTLD_LAZY | RTLD_LOCAL);
            void *nb = dlopen("libnative_buffer.so", RTLD_LAZY | RTLD_LOCAL);
            if (!cam || !rcv || !img || !nb) {
                VPM_CAM_LOGW("dlopen failed: cam=%{public}d rcv=%{public}d img=%{public}d nb=%{public}d",
                    cam != nullptr, rcv != nullptr, img != nullptr, nb != nullptr);
                return;
            }
            bool ok = true;
            ok &= LoadSym(cam, "OH_Camera_GetCameraManager", getCameraManager);
            ok &= LoadSym(cam, "OH_Camera_DeleteCameraManager", deleteCameraManager);
            ok &= LoadSym(cam, "OH_CameraManager_GetSupportedCameras", getSupportedCameras);
            ok &= LoadSym(cam, "OH_CameraManager_DeleteSupportedCameras", deleteSupportedCameras);
            ok &= LoadSym(cam, "OH_CameraManager_GetSupportedCameraOutputCapability", getOutputCapability);
            ok &= LoadSym(cam, "OH_CameraManager_DeleteSupportedCameraOutputCapability", deleteOutputCapability);
            ok &= LoadSym(cam, "OH_CameraManager_CreateCameraInput", createCameraInput);
            ok &= LoadSym(cam, "OH_CameraManager_CreateCaptureSession", createCaptureSession);
            ok &= LoadSym(cam, "OH_CameraManager_CreatePreviewOutput", createPreviewOutput);
            ok &= LoadSym(cam, "OH_CameraInput_Open", inputOpen);
            ok &= LoadSym(cam, "OH_CameraInput_Close", inputClose);
            ok &= LoadSym(cam, "OH_CameraInput_Release", inputRelease);
            ok &= LoadSym(cam, "OH_CaptureSession_BeginConfig", sessionBeginConfig);
            ok &= LoadSym(cam, "OH_CaptureSession_AddInput", sessionAddInput);
            ok &= LoadSym(cam, "OH_CaptureSession_AddPreviewOutput", sessionAddPreviewOutput);
            ok &= LoadSym(cam, "OH_CaptureSession_CommitConfig", sessionCommitConfig);
            ok &= LoadSym(cam, "OH_CaptureSession_Start", sessionStart);
            ok &= LoadSym(cam, "OH_CaptureSession_Stop", sessionStop);
            ok &= LoadSym(cam, "OH_CaptureSession_Release", sessionRelease);
            ok &= LoadSym(cam, "OH_PreviewOutput_Release", previewRelease);

            ok &= LoadSym(rcv, "OH_ImageReceiverOptions_Create", optsCreate);
            ok &= LoadSym(rcv, "OH_ImageReceiverOptions_SetSize", optsSetSize);
            ok &= LoadSym(rcv, "OH_ImageReceiverOptions_SetCapacity", optsSetCapacity);
            ok &= LoadSym(rcv, "OH_ImageReceiverOptions_Release", optsRelease);
            ok &= LoadSym(rcv, "OH_ImageReceiverNative_Create", receiverCreate);
            ok &= LoadSym(rcv, "OH_ImageReceiverNative_GetReceivingSurfaceId", receiverGetSurfaceId);
            ok &= LoadSym(rcv, "OH_ImageReceiverNative_On", receiverOn);
            ok &= LoadSym(rcv, "OH_ImageReceiverNative_Off", receiverOff);
            ok &= LoadSym(rcv, "OH_ImageReceiverNative_ReadLatestImage", receiverReadLatest);
            ok &= LoadSym(rcv, "OH_ImageReceiverNative_Release", receiverRelease);

            ok &= LoadSym(img, "OH_ImageNative_GetImageSize", imgGetSize);
            ok &= LoadSym(img, "OH_ImageNative_GetComponentTypes", imgGetComponentTypes);
            ok &= LoadSym(img, "OH_ImageNative_GetByteBuffer", imgGetByteBuffer);
            ok &= LoadSym(img, "OH_ImageNative_GetBufferSize", imgGetBufferSize);
            ok &= LoadSym(img, "OH_ImageNative_GetRowStride", imgGetRowStride);
            ok &= LoadSym(img, "OH_ImageNative_GetPixelStride", imgGetPixelStride);
            ok &= LoadSym(img, "OH_ImageNative_GetTimestamp", imgGetTimestamp);
            ok &= LoadSym(img, "OH_ImageNative_Release", imgRelease);

            ok &= LoadSym(nb, "OH_NativeBuffer_GetConfig", nbGetConfig);
            ok &= LoadSym(nb, "OH_NativeBuffer_Map", nbMap);
            ok &= LoadSym(nb, "OH_NativeBuffer_Unmap", nbUnmap);
            loaded = ok;
            if (!ok) {
                VPM_CAM_LOGW("One or more OHOS camera NDK symbols missing; camera bridge disabled");
            }
        });
        return loaded;
    }
};

OhCameraSymbols &Syms()
{
    static OhCameraSymbols s;
    return s;
}

uint64_t NowMonotonicNs()
{
    struct timespec ts {};
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return static_cast<uint64_t>(ts.tv_sec) * 1000000000ULL + static_cast<uint64_t>(ts.tv_nsec);
}

bool WriteAll(int fd, const void *buf, size_t len)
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

struct CameraSession {
    int hostFd = -1;
    uint32_t width = 0;
    uint32_t height = 0;
    std::atomic<bool> closed {false};
    std::atomic<bool> stillRequested {false};
    std::mutex sendMutex;
    std::vector<uint8_t> packetBuf; // [1 tag][8 ts][w*h*3/2 nv12]

    Camera_Manager *manager = nullptr;
    Camera_Input *input = nullptr;
    Camera_PreviewOutput *preview = nullptr;
    Camera_CaptureSession *capture = nullptr;
    OH_ImageReceiverNative *receiver = nullptr;

    void ShutdownCamera()
    {
        auto &s = Syms();
        if (receiver) {
            s.receiverOff(receiver);
        }
        if (capture) {
            s.sessionStop(capture);
            s.sessionRelease(capture);
            capture = nullptr;
        }
        if (preview) {
            s.previewRelease(preview);
            preview = nullptr;
        }
        if (input) {
            s.inputClose(input);
            s.inputRelease(input);
            input = nullptr;
        }
        if (receiver) {
            s.receiverRelease(receiver);
            receiver = nullptr;
        }
        if (manager) {
            s.deleteCameraManager(manager);
            manager = nullptr;
        }
        if (hostFd >= 0) {
            ::shutdown(hostFd, SHUT_RDWR);
            ::close(hostFd);
            hostFd = -1;
        }
    }
};

std::mutex gReceiversMutex;
std::unordered_map<OH_ImageReceiverNative *, std::shared_ptr<CameraSession>> gReceivers;

// Converts an OH_ImageNative YUV_420_SP frame into tight NV12 bytes in `dst`.
// Handles NV21 (CrCb) -> NV12 (CbCr) byte swap when needed.
bool PackNv12(OH_ImageNative *image, uint32_t dstW, uint32_t dstH, uint8_t *dst)
{
    auto &s = Syms();
    Image_Size size {};
    if (s.imgGetSize(image, &size) != IMAGE_SUCCESS || size.width == 0 || size.height == 0) {
        return false;
    }
    size_t typeCount = 0;
    if (s.imgGetComponentTypes(image, nullptr, &typeCount) != IMAGE_SUCCESS || typeCount == 0) {
        return false;
    }
    std::vector<uint32_t> types(typeCount, 0);
    uint32_t *typesPtr = types.data();
    if (s.imgGetComponentTypes(image, &typesPtr, &typeCount) != IMAGE_SUCCESS || typeCount == 0) {
        return false;
    }

    const uint32_t copyW = std::min(dstW, size.width) & ~1u;
    const uint32_t copyH = std::min(dstH, size.height) & ~1u;
    if (copyW < 2 || copyH < 2) return false;

    uint8_t *dstY = dst;
    uint8_t *dstUV = dst + static_cast<size_t>(dstW) * dstH;
    std::memset(dstY, 16, static_cast<size_t>(dstW) * dstH);
    std::memset(dstUV, 128, static_cast<size_t>(dstW) * (dstH / 2));

    // Read Y plane from types[0].
    OH_NativeBuffer *nb0 = nullptr;
    size_t bufSize0 = 0;
    int32_t rowStride0 = 0;
    if (s.imgGetByteBuffer(image, types[0], &nb0) != IMAGE_SUCCESS || !nb0) {
        return false;
    }
    s.imgGetBufferSize(image, types[0], &bufSize0);
    s.imgGetRowStride(image, types[0], &rowStride0);
    if (rowStride0 <= 0) rowStride0 = static_cast<int32_t>(size.width);

    OH_NativeBuffer_Config cfg {};
    s.nbGetConfig(nb0, &cfg);
    // NATIVEBUFFER_PIXEL_FMT_YCRCB_420_SP == 25 (NV21), YCBCR_420_SP == 24 (NV12)
    const bool isNv21 = (cfg.format == 25);

    void *ptr0 = nullptr;
    if (s.nbMap(nb0, &ptr0) != 0 || !ptr0) {
        return false;
    }
    const auto *src0 = static_cast<const uint8_t *>(ptr0);
    for (uint32_t y = 0; y < copyH; ++y) {
        const size_t off = static_cast<size_t>(y) * static_cast<size_t>(rowStride0);
        if (off + copyW > bufSize0) break;
        std::memcpy(dstY + static_cast<size_t>(y) * dstW, src0 + off, copyW);
    }

    if (typeCount == 1) {
        // Single contiguous buffer containing both Y and interleaved UV/VU planes.
        const size_t uvBase = static_cast<size_t>(rowStride0) * size.height;
        for (uint32_t y = 0; y < copyH / 2; ++y) {
            const size_t off = uvBase + static_cast<size_t>(y) * static_cast<size_t>(rowStride0);
            if (off + copyW > bufSize0) break;
            uint8_t *out = dstUV + static_cast<size_t>(y) * dstW;
            const uint8_t *in = src0 + off;
            if (!isNv21) {
                std::memcpy(out, in, copyW);
            } else {
                for (uint32_t x = 0; x < copyW; x += 2) {
                    out[x] = in[x + 1];
                    out[x + 1] = in[x];
                }
            }
        }
        s.nbUnmap(nb0);
        return true;
    }
    s.nbUnmap(nb0);

    // Multi-plane buffer (types[1] = U/Cb or UV, optional types[2] = V/Cr).
    OH_NativeBuffer *nb1 = nullptr;
    size_t bufSize1 = 0;
    int32_t rowStride1 = 0;
    int32_t pxStride1 = 1;
    if (s.imgGetByteBuffer(image, types[1], &nb1) != IMAGE_SUCCESS || !nb1) {
        return true;
    }
    s.imgGetBufferSize(image, types[1], &bufSize1);
    s.imgGetRowStride(image, types[1], &rowStride1);
    s.imgGetPixelStride(image, types[1], &pxStride1);
    if (rowStride1 <= 0) rowStride1 = static_cast<int32_t>(size.width);

    void *ptr1 = nullptr;
    if (s.nbMap(nb1, &ptr1) == 0 && ptr1) {
        const auto *src1 = static_cast<const uint8_t *>(ptr1);
        if (pxStride1 == 2) {
            // Semi-planar interleaved chroma.
            for (uint32_t y = 0; y < copyH / 2; ++y) {
                const size_t off = static_cast<size_t>(y) * static_cast<size_t>(rowStride1);
                if (off + copyW > bufSize1) break;
                uint8_t *out = dstUV + static_cast<size_t>(y) * dstW;
                const uint8_t *in = src1 + off;
                if (!isNv21) {
                    std::memcpy(out, in, copyW);
                } else {
                    for (uint32_t x = 0; x < copyW; x += 2) {
                        out[x] = in[x + 1];
                        out[x + 1] = in[x];
                    }
                }
            }
        } else if (typeCount >= 3) {
            OH_NativeBuffer *nb2 = nullptr;
            size_t bufSize2 = 0;
            int32_t rowStride2 = 0;
            int32_t pxStride2 = 1;
            void *ptr2 = nullptr;
            if (s.imgGetByteBuffer(image, types[2], &nb2) == IMAGE_SUCCESS && nb2 &&
                s.nbMap(nb2, &ptr2) == 0 && ptr2) {
                s.imgGetBufferSize(image, types[2], &bufSize2);
                s.imgGetRowStride(image, types[2], &rowStride2);
                s.imgGetPixelStride(image, types[2], &pxStride2);
                if (rowStride2 <= 0) rowStride2 = static_cast<int32_t>(size.width / 2);
                const auto *src2 = static_cast<const uint8_t *>(ptr2);
                for (uint32_t y = 0; y < copyH / 2; ++y) {
                    uint8_t *out = dstUV + static_cast<size_t>(y) * dstW;
                    const size_t r1 = static_cast<size_t>(y) * static_cast<size_t>(rowStride1);
                    const size_t r2 = static_cast<size_t>(y) * static_cast<size_t>(rowStride2);
                    for (uint32_t x = 0; x < copyW / 2; ++x) {
                        const size_t o1 = r1 + static_cast<size_t>(x) * static_cast<size_t>(std::max(1, pxStride1));
                        const size_t o2 = r2 + static_cast<size_t>(x) * static_cast<size_t>(std::max(1, pxStride2));
                        if (o1 >= bufSize1 || o2 >= bufSize2) break;
                        out[x * 2] = isNv21 ? src2[o2] : src1[o1];
                        out[x * 2 + 1] = isNv21 ? src1[o1] : src2[o2];
                    }
                }
                s.nbUnmap(nb2);
            }
        }
        s.nbUnmap(nb1);
    }
    return true;
}

void OnImageAvailable(OH_ImageReceiverNative *receiver)
{
    std::shared_ptr<CameraSession> session;
    {
        std::lock_guard<std::mutex> lock(gReceiversMutex);
        auto it = gReceivers.find(receiver);
        if (it == gReceivers.end()) return;
        session = it->second;
    }
    if (!session || session->closed.load(std::memory_order_acquire)) return;

    auto &s = Syms();
    OH_ImageNative *image = nullptr;
    if (s.receiverReadLatest(receiver, &image) != IMAGE_SUCCESS || !image) {
        return;
    }

    int64_t ts = 0;
    if (s.imgGetTimestamp(image, &ts) != IMAGE_SUCCESS || ts <= 0) {
        ts = static_cast<int64_t>(NowMonotonicNs());
    }

    {
        std::lock_guard<std::mutex> lock(session->sendMutex);
        if (!session->closed.load(std::memory_order_acquire) && session->hostFd >= 0) {
            const size_t nv12Bytes = static_cast<size_t>(session->width) * session->height * 3 / 2;
            session->packetBuf.resize(1 + 8 + nv12Bytes);
            if (PackNv12(image, session->width, session->height, session->packetBuf.data() + 9)) {
                std::memcpy(session->packetBuf.data() + 1, &ts, sizeof(ts));
                session->packetBuf[0] = 0; // preview
                if (!WriteAll(session->hostFd, session->packetBuf.data(), session->packetBuf.size())) {
                    session->closed.store(true, std::memory_order_release);
                } else {
                    const uint64_t total = gCameraFramesSent.fetch_add(1, std::memory_order_relaxed) + 1;
                    if (total == 1 || (total % 60) == 0) {
                        VPM_CAM_LOGI("Camera frame sent #%{public}llu (%{public}ux%{public}u)",
                            static_cast<unsigned long long>(total), session->width, session->height);
                    }
                    if (session->stillRequested.exchange(false, std::memory_order_acq_rel)) {
                        session->packetBuf[0] = 1; // still image
                        VPM_CAM_LOGI("Camera still frame sent (%ux%u)", session->width, session->height);
                        if (!WriteAll(session->hostFd, session->packetBuf.data(), session->packetBuf.size())) {
                            session->closed.store(true, std::memory_order_release);
                        }
                    }
                }
            }
        }
    }

    s.imgRelease(image);
}

void RunSessionWatchdog(std::shared_ptr<CameraSession> session)
{
    while (!session->closed.load(std::memory_order_acquire)) {
        const int fd = session->hostFd;
        if (fd < 0) break;
        struct pollfd pfd {fd, POLLIN | POLLHUP | POLLERR, 0};
        const int pr = ::poll(&pfd, 1, 200);
        if (pr < 0) {
            if (errno == EINTR) continue;
            break;
        }
        if (pr == 0) continue;
        if (pfd.revents & (POLLHUP | POLLERR | POLLNVAL)) {
            break;
        }
        if (pfd.revents & POLLIN) {
            uint8_t cmd = 0;
            const ssize_t n = ::recv(fd, &cmd, 1, MSG_DONTWAIT);
            if (n == 0) break; // peer closed
            if (n < 0) {
                if (errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR) continue;
                break;
            }
            if (cmd == 1) {
                session->stillRequested.store(true, std::memory_order_release);
            }
        }
    }

    session->closed.store(true, std::memory_order_release);
    if (session->receiver) {
        std::lock_guard<std::mutex> lock(gReceiversMutex);
        gReceivers.erase(session->receiver);
    }
    std::lock_guard<std::mutex> lock(session->sendMutex);
    session->ShutdownCamera();
    VPM_CAM_LOGI("Camera session closed");
}

Camera_Profile PickYuvProfile(const Camera_OutputCapability *cap)
{
    Camera_Profile best {};
    bool found = false;
    int64_t bestScore = -1;
    const uint32_t targetW = 1280;
    const uint32_t targetH = 720;
    for (uint32_t i = 0; i < cap->previewProfilesSize; ++i) {
        const Camera_Profile *p = cap->previewProfiles[i];
        if (!p || p->format != CAMERA_FORMAT_YUV_420_SP) continue;
        if (p->size.width < 2 || p->size.height < 2) continue;
        if ((p->size.width & 1) || (p->size.height & 1)) continue;
        if (p->size.width > 1920 || p->size.height > 1440) continue;
        const int64_t dw = static_cast<int64_t>(p->size.width) - targetW;
        const int64_t dh = static_cast<int64_t>(p->size.height) - targetH;
        const int64_t dist = std::llabs(dw) + std::llabs(dh);
        const int64_t score = 1000000 - dist;
        if (!found || score > bestScore) {
            best = *p;
            bestScore = score;
            found = true;
        }
    }
    return best;
}

} // namespace

extern "C" int hm_camera_open_stream(int kind, int flags)
{
    if ((flags & O_ACCMODE) != O_RDWR) {
        errno = EACCES;
        return -1;
    }
    if (!hm_vpm_hw_is_camera_permission_granted()) {
        VPM_CAM_LOGW("hm_camera_open_stream(%d) denied: no CAMERA permission", kind);
        errno = EACCES;
        return -1;
    }
    auto &s = Syms();
    if (!s.Load()) {
        errno = ENODEV;
        return -1;
    }

    auto session = std::make_shared<CameraSession>();
    Camera_ErrorCode err = s.getCameraManager(&session->manager);
    if (err != CAMERA_OK || !session->manager) {
        VPM_CAM_LOGW("OH_Camera_GetCameraManager failed err=%{public}d", static_cast<int>(err));
        errno = ENODEV;
        return -1;
    }

    Camera_Device *devices = nullptr;
    uint32_t count = 0;
    err = s.getSupportedCameras(session->manager, &devices, &count);
    if (err != CAMERA_OK || !devices || count == 0) {
        VPM_CAM_LOGW("GetSupportedCameras failed err=%{public}d count=%{public}u", static_cast<int>(err), count);
        session->ShutdownCamera();
        errno = ENODEV;
        return -1;
    }

    const Camera_Position wantPos = (kind == 7) ? CAMERA_POSITION_FRONT : CAMERA_POSITION_BACK;
    int selected = -1;
    for (uint32_t i = 0; i < count; ++i) {
        if (devices[i].cameraPosition != wantPos) continue;
        if (kind == 6) {
            if (devices[i].cameraType == CAMERA_TYPE_ULTRA_WIDE) {
                selected = static_cast<int>(i);
                break;
            }
        } else if (selected < 0 || devices[i].cameraType == CAMERA_TYPE_WIDE_ANGLE) {
            selected = static_cast<int>(i);
            if (devices[i].cameraType == CAMERA_TYPE_WIDE_ANGLE) break;
        }
    }
    if (selected < 0) {
        s.deleteSupportedCameras(session->manager, devices, count);
        session->ShutdownCamera();
        errno = ENODEV;
        return -1;
    }

    Camera_OutputCapability *cap = nullptr;
    err = s.getOutputCapability(session->manager, &devices[selected], &cap);
    if (err != CAMERA_OK || !cap) {
        s.deleteSupportedCameras(session->manager, devices, count);
        session->ShutdownCamera();
        errno = ENODEV;
        return -1;
    }

    Camera_Profile profile = PickYuvProfile(cap);
    s.deleteOutputCapability(session->manager, cap);
    if (profile.size.width == 0 || profile.size.height == 0) {
        VPM_CAM_LOGW("No YUV_420_SP preview profile available for kind=%{public}d", kind);
        s.deleteSupportedCameras(session->manager, devices, count);
        session->ShutdownCamera();
        errno = ENODEV;
        return -1;
    }

    session->width = profile.size.width;
    session->height = profile.size.height;

    OH_ImageReceiverOptions *opts = nullptr;
    if (s.optsCreate(&opts) != IMAGE_SUCCESS || !opts) {
        s.deleteSupportedCameras(session->manager, devices, count);
        session->ShutdownCamera();
        errno = EIO;
        return -1;
    }
    s.optsSetSize(opts, Image_Size {session->width, session->height});
    s.optsSetCapacity(opts, 4);
    const Image_ErrorCode rerr = s.receiverCreate(opts, &session->receiver);
    s.optsRelease(opts);
    if (rerr != IMAGE_SUCCESS || !session->receiver) {
        s.deleteSupportedCameras(session->manager, devices, count);
        session->ShutdownCamera();
        errno = EIO;
        return -1;
    }

    uint64_t surfaceId = 0;
    if (s.receiverGetSurfaceId(session->receiver, &surfaceId) != IMAGE_SUCCESS || surfaceId == 0) {
        s.deleteSupportedCameras(session->manager, devices, count);
        session->ShutdownCamera();
        errno = EIO;
        return -1;
    }
    char surfaceIdStr[32] {};
    std::snprintf(surfaceIdStr, sizeof(surfaceIdStr), "%llu", static_cast<unsigned long long>(surfaceId));

    int sv[2] {-1, -1};
    if (::socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, sv) != 0) {
        const int saved = errno;
        s.deleteSupportedCameras(session->manager, devices, count);
        session->ShutdownCamera();
        errno = saved;
        return -1;
    }
    session->hostFd = sv[0];
    const int guestFd = sv[1];

    const FrameSize sizes[2] {{session->width, session->height}, {session->width, session->height}};
    if (!WriteAll(session->hostFd, sizes, sizeof(sizes))) {
        ::close(guestFd);
        s.deleteSupportedCameras(session->manager, devices, count);
        session->ShutdownCamera();
        errno = EIO;
        return -1;
    }

    {
        std::lock_guard<std::mutex> lock(gReceiversMutex);
        gReceivers[session->receiver] = session;
    }
    s.receiverOn(session->receiver, OnImageAvailable);

    err = s.createCameraInput(session->manager, &devices[selected], &session->input);
    s.deleteSupportedCameras(session->manager, devices, count);
    if (err != CAMERA_OK || !session->input) {
        goto fail;
    }
    err = s.inputOpen(session->input);
    if (err != CAMERA_OK) goto fail;

    err = s.createPreviewOutput(session->manager, &profile, surfaceIdStr, &session->preview);
    if (err != CAMERA_OK || !session->preview) goto fail;

    err = s.createCaptureSession(session->manager, &session->capture);
    if (err != CAMERA_OK || !session->capture) goto fail;

    if (s.sessionBeginConfig(session->capture) != CAMERA_OK ||
        s.sessionAddInput(session->capture, session->input) != CAMERA_OK ||
        s.sessionAddPreviewOutput(session->capture, session->preview) != CAMERA_OK ||
        s.sessionCommitConfig(session->capture) != CAMERA_OK ||
        s.sessionStart(session->capture) != CAMERA_OK) {
        goto fail;
    }

    gCameraStreamsOpened.fetch_add(1, std::memory_order_relaxed);
    VPM_CAM_LOGI("Opened camera stream kind=%{public}d %{public}ux%{public}u",
        kind, session->width, session->height);
    std::thread(RunSessionWatchdog, session).detach();
    return guestFd;

fail:
    VPM_CAM_LOGW("Failed to start OHOS camera session kind=%{public}d err=%{public}d",
        kind, static_cast<int>(err));
    {
        std::lock_guard<std::mutex> lock(gReceiversMutex);
        gReceivers.erase(session->receiver);
    }
    ::close(guestFd);
    session->ShutdownCamera();
    errno = EIO;
    return -1;
}
#else
extern "C" int hm_camera_open_stream(int, int)
{
    errno = ENODEV;
    return -1;
}
#endif
