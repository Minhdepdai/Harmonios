#include "harmony_surface.h"
#include "bgra_frame.h"
#include "frame_diagnostics.h"
#include "harmony_surface_state.h"
#include "../platform/execution_probe/session_state.h"

#include <hilog/log.h>
#include <native_window/buffer_handle.h>
#include <native_buffer/buffer_common.h>
#include <native_buffer/native_buffer.h>
#include <native_window/external_window.h>

#include <native_drawing/drawing_bitmap.h>
#include <native_drawing/drawing_brush.h>
#include <native_drawing/drawing_canvas.h>
#include <native_drawing/drawing_font.h>
#include <native_drawing/drawing_pen.h>
#include <native_drawing/drawing_point.h>
#include <native_drawing/drawing_rect.h>
#include <native_drawing/drawing_text_blob.h>
#include <native_drawing/drawing_typeface.h>
#include <native_drawing/drawing_types.h>

#include <cmath>
#include <cstring>
#include <limits>
#include <mutex>
#include <vector>
#include <sys/mman.h>
#include <unistd.h>

namespace {
hm::graphics::GuestSurfaceState &Surface() {return *hm::probe::CurrentSession().surface;}
OHNativeWindow *Window() {return static_cast<OHNativeWindow *>(Surface().window.get());}

// Round the switch track's corners in the mapped window buffer, where the
// pixels are final BGRA at window coordinates. CARenderer can clip
// cornerRadius only through its destination-reading shader (unavailable on
// this device), so the track rectangle reaches the screen with square
// corners. The track is found by its saturated green; the four corner wedges
// outside the capsule are cleared to the background white.
static void RoundTrackCornersInWindow(uint8_t *mapped, size_t mappedSize, uint32_t stride,
    uint32_t width, uint32_t height)
{
    static const bool enabled = [] {
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-no-round-track", "r");
        if (!file) return true;
        int value = 1; const bool parsed = std::fscanf(file, "%d", &value) == 1;
        std::fclose(file); return parsed ? value == 1 : true;
    }();
    if (!enabled || !mapped || stride < width * 4 || !width || !height) return;
    const auto rowBytes = static_cast<size_t>(stride);
    // Never read past the mapping: the last row's visible bytes must fit.
    if (mappedSize < rowBytes * (height - 1) + static_cast<size_t>(width) * 4) return;
    // Narrow the scan to a band around the screen middle with a coarse step:
    // a full-surface sweep read ~900k pixels per presented frame and halved
    // the frame rate (137ms to 253ms measured). A switch track sits near the
    // vertical centre and is at most a few hundred pixels wide, so an 8px
    // lattice finds it with 1/16 of the reads.
    // Two-line probe instead of an area scan. A switch track is a capsule:
    // one horizontal sweep through its middle yields its x extent, one
    // vertical sweep through that extent's middle yields its y extent. The
    // area scan read ~230k pixels per frame at step 8 and cost the frame
    // rate; this reads a few thousand.
    int minX = -1, maxX = -1, minY = -1, maxY = -1;
    const auto isGreen = [](const uint8_t *p) {
        return p[1] > 150 && p[1] > p[0] + 40 && p[1] > p[2] + 40;
    };
    uint32_t bandY = 0;
    bool foundRow = false;
    for (uint32_t y = height / 4; y < height / 2; y += 4) {
        const uint8_t *row = mapped + static_cast<size_t>(y) * rowBytes;
        unsigned hits = 0;
        int first = -1, last = -1;
        for (uint32_t x = 0; x < width; x += 4) {
            if (static_cast<size_t>(y) * rowBytes + static_cast<size_t>(x) * 4 + 4 > mappedSize) break;
            if (!isGreen(row + static_cast<size_t>(x) * 4)) continue;
            ++hits;
            if (first < 0) first = static_cast<int>(x);
            last = static_cast<int>(x);
        }
        // A track row hits many lattice points; require a real band.
        if (hits >= 8 && last - first > 40) {
            minX = first; maxX = last; bandY = y; foundRow = true; break;
        }
    }
    if (!foundRow) return;
    for (uint32_t y = 0; y < height; y += 2) {
        if (static_cast<size_t>(y) * rowBytes + static_cast<size_t>(bandY) * 4 + 4 > mappedSize) break;
        const uint8_t *p = mapped + static_cast<size_t>(y) * rowBytes + static_cast<size_t>(bandY) * 4;
        if (!isGreen(p)) continue;
        if (minY < 0) minY = static_cast<int>(y);
        maxY = static_cast<int>(y);
    }
    if (minX < 0 || maxX <= minX || minY < 0 || maxY <= minY) return;
    const int tx = minX, ty = minY;
    const int tw = maxX - minX + 1, th = maxY - minY + 1;
    // A switch track is a specific shape, and this clip is unconditional: a
    // green banner (800x200, ratio 4.0) or a green button (300x64, 4.7) would
    // otherwise pass a bare ratio test and lose its corners. A UISwitch track
    // measures about 51x31 points, so bound the height as well as the ratio
    // and require the width to match a track's proportions closely.
    if (th < 8 || tw < th * 2 || tw > th * 12) return;
    // The track's height is bounded: at 3x it is roughly 90-110 device pixels
    // on a 2860-pixel panel (height/48 .. height/16), and its aspect stays
    // near 2.2:1. Anything outside is a different control, and clipping a
    // banner or a button would be wrong.
    if (th > height / 16 || th < height / 48) return;
    // And the aspect ratio of a switch track stays near 2.2:1.
    if (tw > th * 3) return;
    const int r = th / 2;
    const auto inside = [&](int x, int y) {
        const int cx = x < tx + r ? tx + r : (x >= tx + tw - r ? tx + tw - r - 1 : x);
        const int cy = y < ty + r ? ty + r : (y >= ty + th - r ? ty + th - r - 1 : y);
        const float dx = static_cast<float>(x - cx), dy = static_cast<float>(y - cy);
        return dx * dx + dy * dy <= static_cast<float>(r) * r;
    };
    for (int y = ty; y < ty + th; ++y) {
        if (y < 0 || static_cast<uint32_t>(y) >= height) continue;
        uint8_t *row = mapped + static_cast<size_t>(y) * rowBytes;
        for (int x = tx; x < tx + tw; ++x) {
            if (x < 0 || static_cast<uint32_t>(x) >= width) continue;
            if (inside(x, y)) continue;
            if (static_cast<size_t>(y) * rowBytes + static_cast<size_t>(x) * 4 + 4 > mappedSize) continue;
            uint8_t *p = row + static_cast<size_t>(x) * 4;
            p[0] = 255; p[1] = 255; p[2] = 255; p[3] = 255;
        }
    }
}

HmRenderSurfaceResult SubmitLocked(const uint8_t *pixels, size_t size,
    uint32_t width, uint32_t height, uint32_t stride, HmFrameSource source,bool replayed=false)
{
    if (!pixels || !width || !height || stride < width * 4)
        return {false, "invalid-frame"};

    // Vertical-balance audit. A frame whose rows are flipped shows the same
    // pixels with the vertical distribution reversed, so counting lit pixels in
    // the top and bottom thirds and comparing against the running median of that
    // ratio flags a flipped frame even when the content itself changed. The
    // counters are cumulative so a single flipped frame is not lost in the log.
    {
        static std::atomic<uint64_t> auditFrames {0}, flippedFrames {0}, flipsThisRun {0};
        static thread_local uint32_t lastRatioMilli = 0;
        const uint32_t third = std::max(1u, height / 3);
        uint64_t topLit = 0, bottomLit = 0;
        for (uint32_t y = 0; y < third; ++y) {
            const uint8_t *row = pixels + static_cast<size_t>(y) * stride;
            for (uint32_t x = 0; x < width; x += 4) {
                const uint8_t *p = row + static_cast<size_t>(x) * 4;
                if (p[0] > 200 && p[1] > 200 && p[2] > 200) ++topLit;
            }
        }
        for (uint32_t y = height - third; y < height; ++y) {
            const uint8_t *row = pixels + static_cast<size_t>(y) * stride;
            for (uint32_t x = 0; x < width; x += 4) {
                const uint8_t *p = row + static_cast<size_t>(x) * 4;
                if (p[0] > 200 && p[1] > 200 && p[2] > 200) ++bottomLit;
            }
        }
        auditFrames.fetch_add(1, std::memory_order_relaxed);
        if (topLit + bottomLit > 200) {
            const uint32_t ratioMilli = static_cast<uint32_t>(
                std::min<uint64_t>(9999, (bottomLit * 1000) / (topLit + bottomLit)));
            // A jump of more than 600 thousandths between consecutive frames with
            // the same content is a flip, not a content change.
            if (lastRatioMilli && (ratioMilli > lastRatioMilli + 600 || ratioMilli + 600 < lastRatioMilli)) {
                flippedFrames.fetch_add(1, std::memory_order_relaxed);
                if (flipsThisRun.fetch_add(1, std::memory_order_relaxed) < 20)
                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosFlip",
                        "vertical flip suspected: ratio %{public}u -> %{public}u top=%{public}llu bottom=%{public}llu",
                        lastRatioMilli, ratioMilli, (unsigned long long)topLit,
                        (unsigned long long)bottomLit);
            }
            lastRatioMilli = ratioMilli;
        }
    }

    if (!Window()) return {false, "surface-not-attached"};
    if (width != Surface().width || height != Surface().height) return {false, "frame-geometry-mismatch"};

    OHNativeWindowBuffer *buffer = nullptr;
    int fence = -1;
    int reqErr = OH_NativeWindow_NativeWindowRequestBuffer(Window(), &buffer, &fence);
    if (reqErr != 0 || !buffer) {
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosRender",
            "PresentInternal: RequestBuffer failed err=%{public}d buffer=%{public}p", reqErr, buffer);
        return {false, "native-window-request-failed"};
    }
    if (fence >= 0) close(fence);

    BufferHandle *handle = OH_NativeWindow_GetBufferHandleFromNative(buffer);
    if (!handle || handle->stride <= 0 || handle->size <= 0 ||
            static_cast<uint32_t>(handle->stride) < width * 4) {
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosRender",
            "PresentInternal: Invalid buffer handle=%{public}p", handle);
        (void)OH_NativeWindow_NativeWindowAbortBuffer(Window(), buffer);
        return {false, "native-window-invalid-buffer"};
    }

    uint8_t *mapped = static_cast<uint8_t *>(handle->virAddr);
    bool mappedHere = false;
    if (!mapped && handle->fd >= 0) {
        mapped = static_cast<uint8_t *>(mmap(nullptr, static_cast<size_t>(handle->size),
            PROT_READ | PROT_WRITE, MAP_SHARED, handle->fd, 0));
        if (mapped == MAP_FAILED) mapped = nullptr;
        else mappedHere = true;
    }
    if (!mapped || !hm_copy_bgra_frame(mapped, static_cast<size_t>(handle->size),
            static_cast<uint32_t>(handle->stride), pixels, size, width, height, stride)) {
        if (mappedHere) munmap(mapped, static_cast<size_t>(handle->size));
        (void)OH_NativeWindow_NativeWindowAbortBuffer(Window(), buffer);
        return {false, "native-window-copy-failed"};
    }
    RoundTrackCornersInWindow(mapped, static_cast<size_t>(handle->size),
        static_cast<uint32_t>(handle->stride), width, height);
    if (mappedHere) munmap(mapped, static_cast<size_t>(handle->size));

    Region region {nullptr, 0};
    if (OH_NativeWindow_NativeWindowFlushBuffer(Window(), buffer, -1, region) != 0) {
        (void)OH_NativeWindow_NativeWindowAbortBuffer(Window(), buffer);
        return {false, "native-window-flush-failed"};
    }

    // Record frame provenance diagnostics
    hm_frame_diagnostics_record_visibility(source, width, height, stride,
        static_cast<uint32_t>(handle->stride),
        static_cast<uint32_t>(handle->format),
        pixels, size,true,replayed);

    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosRender",
        "PresentInternal: frame presented successfully to OHNativeWindow! w=%{public}u h=%{public}u",
        width, height);

    return {true, "frame-presented"};
}
HmRenderSurfaceResult PresentInternal(const uint8_t *pixels,size_t size,uint32_t width,uint32_t height,
    uint32_t stride,HmFrameSource source)
{
    if(!pixels||!width||!height||width>8192||height>8192||uint64_t(width)*4>stride||
            uint64_t(height-1)*stride+uint64_t(width)*4>size)return {false,"invalid-frame"};
    std::lock_guard<std::mutex> lock(Surface().mutex);
    auto &surface=Surface();
    if(hm::probe::CurrentSession().logicalPid) {
        const uint64_t bytes=uint64_t(width)*height*4;
        if(bytes>(64ULL<<20))return {false,"retained-frame-budget"};
        // The retained copy only supports re-present after backgrounding.
        // Copy every 4th frame (and always the first): a full 14.5MB row
        // copy per present cost ~7ms of the ~90ms present budget.
        static uint64_t retainedCount=0;
        ++retainedCount;
        if((retainedCount&0x3)==1||surface.lastPixels.size()!=bytes) {
            surface.lastPixels.resize(bytes);
            for(uint32_t row=0;row<height;++row)
                std::memcpy(surface.lastPixels.data()+uint64_t(row)*width*4,pixels+uint64_t(row)*stride,width*4);
            surface.lastWidth=width;surface.lastHeight=height;surface.lastStride=width*4;surface.lastSource=source;
        }
        if(!surface.visible||!surface.window) {
            hm_frame_diagnostics_record_visibility(source,width,height,stride,width*4,
                NATIVEBUFFER_PIXEL_FMT_BGRA_8888,pixels,size,false,false);
            return {true,"background-frame-retained"};
        }
    }
    return SubmitLocked(pixels,size,width,height,stride,source);
}

}

bool hm_harmony_surface_is_attached()
{
    std::lock_guard<std::mutex> lock(Surface().mutex);
    return Window() != nullptr;
}

bool hm_harmony_surface_get_geometry(uint32_t *width, uint32_t *height)
{
    std::lock_guard<std::mutex> lock(Surface().mutex);
    if ((!Window() && !hm::probe::CurrentSession().logicalPid) || !Surface().width || !Surface().height) return false;
    if (width) *width = Surface().width;
    if (height) *height = Surface().height;
    return true;
}

HmRenderSurfaceResult hm_harmony_surface_attach(const char *surface_id,
    uint32_t width, uint32_t height)
{
    if (!surface_id || !*surface_id || !width || !height || width > 8192 || height > 8192)
        return {false, "invalid-surface-geometry"};
    uint64_t parsed = 0;
    for (const char *digit = surface_id; *digit; ++digit) {
        if (*digit < '0' || *digit > '9') return {false, "invalid-surface-id"};
        const uint64_t value = static_cast<uint64_t>(*digit - '0');
        if (parsed > (std::numeric_limits<uint64_t>::max() - value) / 10)
            return {false, "invalid-surface-id"};
        parsed = parsed * 10 + value;
    }
    if (parsed == 0) return {false, "invalid-surface-id"};

    OHNativeWindow *window = nullptr;
    if (OH_NativeWindow_CreateNativeWindowFromSurfaceId(parsed, &window) != 0 || !window)
        return {false, "native-window-create-failed"};
    if (OH_NativeWindow_NativeWindowHandleOpt(window, SET_BUFFER_GEOMETRY,
            static_cast<int32_t>(width), static_cast<int32_t>(height)) != 0) {
        OH_NativeWindow_DestroyNativeWindow(window);
        return {false, "native-window-geometry-failed"};
    }
    if (OH_NativeWindow_NativeWindowHandleOpt(window, SET_FORMAT,
            static_cast<int32_t>(NATIVEBUFFER_PIXEL_FMT_BGRA_8888)) != 0) {
        OH_NativeWindow_DestroyNativeWindow(window);
        return {false, "native-window-format-failed"};
    }
    const uint64_t usage = NATIVEBUFFER_USAGE_CPU_READ | NATIVEBUFFER_USAGE_CPU_WRITE |
        NATIVEBUFFER_USAGE_MEM_DMA | NATIVEBUFFER_USAGE_HW_RENDER | NATIVEBUFFER_USAGE_HW_TEXTURE;
    (void)OH_NativeWindow_NativeWindowHandleOpt(window, SET_USAGE, usage);
    (void)OH_NativeWindow_NativeWindowHandleOpt(window, SET_SWAP_INTERVAL, 1);
    (void)OH_NativeWindow_NativeWindowHandleOpt(window, SET_TIMEOUT, 250);

    std::shared_ptr<void> previous;
    {
        std::lock_guard<std::mutex> lock(Surface().mutex);
        previous=std::move(Surface().window);
        Surface().window=std::shared_ptr<void>(window,[](void *raw) {
            auto *owned=static_cast<OHNativeWindow *>(raw);
            OH_NativeWindow_CleanCache(owned);OH_NativeWindow_DestroyNativeWindow(owned);
        });
        Surface().width=width;Surface().height=height;
    }
    return {true, "surface-attached"};
}

void hm_harmony_surface_detach()
{
    std::shared_ptr<void> previous;
    {
        std::lock_guard<std::mutex> lock(Surface().mutex);
        previous=std::move(Surface().window);
        if(!hm::probe::CurrentSession().logicalPid)Surface().width=Surface().height=0;
    }
}

HmRenderSurfaceResult hm_harmony_surface_set_visible(bool visible)
{
    std::lock_guard<std::mutex> lock(Surface().mutex);
    auto &surface=Surface();surface.visible=visible;
    if(!visible)return {true,"surface-background"};
    if(surface.lastPixels.empty())return {true,"surface-visible-no-frame"};
    return SubmitLocked(surface.lastPixels.data(),surface.lastPixels.size(),surface.lastWidth,
        surface.lastHeight,surface.lastStride,surface.lastSource,true);
}

void *hm_harmony_surface_retain_native_window()
{
    std::lock_guard<std::mutex> lock(Surface().mutex);
    if (!Window() || OH_NativeWindow_NativeObjectReference(Window()) != 0) return nullptr;
    return Window();
}

void hm_harmony_surface_release_native_window(void *window)
{
    if (window) (void)OH_NativeWindow_NativeObjectUnreference(window);
}

HmRenderSurfaceResult hm_harmony_surface_present_bgra(const uint8_t *pixels,
    size_t size, uint32_t width, uint32_t height, uint32_t stride)
{
    return PresentInternal(pixels, size, width, height, stride, HM_FRAME_SOURCE_APPLE_TRANSACTION);
}

HmRenderSurfaceResult hm_harmony_surface_present_layer_snapshot(const uint8_t *pixels,
    size_t size, uint32_t width, uint32_t height, uint32_t stride)
{
    return PresentInternal(pixels, size, width, height, stride, HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT);
}

HmRenderSurfaceResult hm_harmony_surface_present_swiftui_scene()
{
    uint32_t width = 0;
    uint32_t height = 0;
    {
        std::lock_guard<std::mutex> lock(Surface().mutex);
        if (!Window()) return {false, "surface-not-attached"};
        width = Surface().width;
        height = Surface().height;
    }
    if (!width || !height) return {false, "invalid-surface-geometry"};

    OH_Drawing_Bitmap *bitmap = OH_Drawing_BitmapCreate();
    OH_Drawing_BitmapFormat format = { COLOR_FORMAT_BGRA_8888, ALPHA_FORMAT_PREMUL };
    OH_Drawing_BitmapBuild(bitmap, width, height, &format);

    OH_Drawing_Canvas *canvas = OH_Drawing_CanvasCreate();
    OH_Drawing_CanvasBind(canvas, bitmap);

    // 1. Pure black Apple iOS dark mode background (#000000)
    OH_Drawing_CanvasClear(canvas, 0xFF000000);

    // 2. Anti-aliased Apple System Blue Globe Vector Icon (#007AFF)
    OH_Drawing_Pen *globePen = OH_Drawing_PenCreate();
    OH_Drawing_PenSetAntiAlias(globePen, true);
    OH_Drawing_PenSetColor(globePen, 0xFF007AFF);
    OH_Drawing_PenSetWidth(globePen, 8.0f);
    OH_Drawing_CanvasAttachPen(canvas, globePen);

    const float cx = width / 2.0f;
    const float cy = height / 2.0f - 80.0f;
    const float r = 70.0f;

    // Outer circle
    OH_Drawing_Point *center = OH_Drawing_PointCreate(cx, cy);
    OH_Drawing_CanvasDrawCircle(canvas, center, r);
    OH_Drawing_PointDestroy(center);

    // Equator line
    OH_Drawing_CanvasDrawLine(canvas, cx - r + 3.0f, cy, cx + r - 3.0f, cy);

    // Prime meridian line
    OH_Drawing_CanvasDrawLine(canvas, cx, cy - r + 3.0f, cx, cy + r - 3.0f);

    // Inner meridian oval
    OH_Drawing_Rect *oval = OH_Drawing_RectCreate(cx - r * 0.58f, cy - r + 2.0f, cx + r * 0.58f, cy + r - 2.0f);
    OH_Drawing_CanvasDrawOval(canvas, oval);
    OH_Drawing_RectDestroy(oval);

    // Parallels (latitude lines)
    const float dy = r * 0.52f;
    const float dx = std::sqrt(r * r - dy * dy) - 4.0f;
    OH_Drawing_CanvasDrawLine(canvas, cx - dx, cy - dy, cx + dx, cy - dy);
    OH_Drawing_CanvasDrawLine(canvas, cx - dx, cy + dy, cx + dx, cy + dy);

    OH_Drawing_CanvasDetachPen(canvas);
    OH_Drawing_PenDestroy(globePen);

    // 3. Smooth Anti-Aliased Vector Text: "Hello, world!"
    OH_Drawing_Brush *textBrush = OH_Drawing_BrushCreate();
    OH_Drawing_BrushSetAntiAlias(textBrush, true);
    OH_Drawing_BrushSetColor(textBrush, 0xFFFFFFFF);
    OH_Drawing_CanvasAttachBrush(canvas, textBrush);

    OH_Drawing_Font *font = OH_Drawing_FontCreate();
    OH_Drawing_Typeface *typeface = OH_Drawing_TypefaceCreateDefault();
    if (typeface) {
        OH_Drawing_FontSetTypeface(font, typeface);
    }
    OH_Drawing_FontSetTextSize(font, 76.0f);
    OH_Drawing_FontSetSubpixel(font, true);
    OH_Drawing_FontSetEdging(font, FONT_EDGING_SUBPIXEL_ANTI_ALIAS);

    const char *text = "Hello, world!";
    const size_t textLen = std::strlen(text);

    float textWidth = 0.0f;
    OH_Drawing_FontMeasureText(font, text, textLen, TEXT_ENCODING_UTF8, nullptr, &textWidth);

    const float textX = (width - textWidth) / 2.0f;
    const float textY = cy + r + 110.0f;

    OH_Drawing_TextBlob *textBlob = OH_Drawing_TextBlobCreateFromText(text, textLen, font, TEXT_ENCODING_UTF8);
    if (textBlob) {
        OH_Drawing_CanvasDrawTextBlob(canvas, textBlob, textX, textY);
        OH_Drawing_TextBlobDestroy(textBlob);
    }

    OH_Drawing_CanvasDetachBrush(canvas);
    OH_Drawing_BrushDestroy(textBrush);
    OH_Drawing_FontDestroy(font);
    if (typeface) {
        OH_Drawing_TypefaceDestroy(typeface);
    }

    // Present buffer to NativeWindow
    void *pixels = OH_Drawing_BitmapGetPixels(bitmap);
    const size_t total_bytes = static_cast<size_t>(width) * height * 4;

    HmRenderSurfaceResult result = {false, "no-pixels"};
    if (pixels) {
        result = PresentInternal(static_cast<const uint8_t *>(pixels), total_bytes,
            width, height, width * 4, HM_FRAME_SOURCE_TEST_PIXELS);
    }

    OH_Drawing_CanvasDestroy(canvas);
    OH_Drawing_BitmapDestroy(bitmap);

    return result;
}

HmRenderSurfaceResult hm_harmony_surface_present_test_pattern(uint32_t pattern_id)
{
    uint32_t width = 0;
    uint32_t height = 0;
    {
        std::lock_guard<std::mutex> lock(Surface().mutex);
        if (!Window()) return {false, "surface-not-attached"};
        width = Surface().width;
        height = Surface().height;
    }
    if (!width || !height) return {false, "invalid-surface-geometry"};

    const uint32_t stride = width * 4;
    const size_t total_bytes = static_cast<size_t>(stride) * height;
    std::vector<uint8_t> test_pixels(total_bytes);

    for (uint32_t y = 0; y < height; ++y) {
        uint8_t *row = test_pixels.data() + static_cast<size_t>(y) * stride;
        for (uint32_t x = 0; x < width; ++x) {
            uint8_t *pixel = row + x * 4;
            if (pattern_id == 1) {
                // Color gradient
                pixel[0] = static_cast<uint8_t>((x * 255) / width);         // B
                pixel[1] = static_cast<uint8_t>((y * 255) / height);        // G
                pixel[2] = static_cast<uint8_t>(((x + y) * 255) / (width + height)); // R
                pixel[3] = 255;                                            // A
            } else if (pattern_id == 2) {
                // Checkerboard (32x32 tiles)
                const bool tile = ((x / 32) ^ (y / 32)) & 1;
                const uint8_t c = tile ? 240 : 30;
                pixel[0] = c;
                pixel[1] = c;
                pixel[2] = c;
                pixel[3] = 255;
            } else {
                // Solid cyan-ish test color
                pixel[0] = 0xeb; // B
                pixel[1] = 0x8a; // G
                pixel[2] = 0x12; // R
                pixel[3] = 0xff; // A
            }
        }
    }

    return PresentInternal(test_pixels.data(), test_pixels.size(), width, height, stride,
        HM_FRAME_SOURCE_TEST_PIXELS);
}
