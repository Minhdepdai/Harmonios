#include "scene.h"
#include "harmony_surface.h"
#include "harmony_surface_state.h"
#include "ca_layer_renderer.h"
#include "ca_renderer_state.h"
#include "frame_diagnostics.h"
#include <cmath>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe {
namespace {
const char preparedImageKey = 0;

bool IsImageViewLayer(GuestSceneCalls &calls, void *layer)
{
    void *delegate = calls.callObject(layer, "delegate");
    void *imageView = calls.getClass("UIImageView");
    return delegate && imageView && calls.callObjects(delegate, "isKindOfClass:", imageView);
}
}

bool RememberPreparedGuestImage(GuestSceneCalls &calls, void *layer, void *image)
{
    if (!IsImageViewLayer(calls, layer)) return true;
    using Dlsym = void *(*)(void *, const char *);
    const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
    const auto set = dlsym ? reinterpret_cast<void (*)(void *, const void *, void *, uintptr_t)>(
        dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "objc_setAssociatedObject")) : nullptr;
    if (!set) return false;
    // The image has no reference back to its layer. The guest ObjC runtime
    // releases this one retained marker when replaced or when the layer dies.
    set(layer, &preparedImageKey, image, 1); // RETAIN_NONATOMIC
    return true;
}

bool PrepareGuestImageLayer(GuestSceneCalls &calls, void *layer)
{
    if (!IsImageViewLayer(calls, layer) || !calls.callCount(layer, "contentsAreFlipped")) return true;
    void *contents = calls.callObject(layer, "contents");
    if (!contents) return RememberPreparedGuestImage(calls, layer, nullptr);
    using Dlsym = void *(*)(void *, const char *);
    const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
    if (!dlsym) return false;
    const auto symbol = [&](const char *name) { return dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), name); };
    const auto get = reinterpret_cast<void *(*)(void *, const void *)>(symbol("objc_getAssociatedObject"));
    if (!get) return false;
    if (get(layer, &preparedImageKey) == contents) return true;
    const auto typeID = reinterpret_cast<uint64_t (*)(void *)>(symbol("CFGetTypeID"));
    const auto imageTypeID = reinterpret_cast<uint64_t (*)()>(symbol("CGImageGetTypeID"));
    if (!typeID || !imageTypeID) return false;
    if (typeID(contents) != imageTypeID()) return true;
    const auto widthFn = reinterpret_cast<size_t (*)(void *)>(symbol("CGImageGetWidth"));
    const auto heightFn = reinterpret_cast<size_t (*)(void *)>(symbol("CGImageGetHeight"));
    const auto bitsFn = reinterpret_cast<size_t (*)(void *)>(symbol("CGImageGetBitsPerComponent"));
    if (!widthFn || !heightFn || !bitsFn) return false;
    // The current UI render target is eight bits per component. Leave HDR
    // image formats outside this compatibility path rather than truncate them.
    if (bitsFn(contents) != 8) return true;
    const size_t width = widthFn(contents), height = heightFn(contents);
    constexpr size_t maxPixels = 64 * 1024 * 1024 / 4;
    if (!width || !height || width > maxPixels || height > maxPixels / width) return false;
    const auto colorSpace = reinterpret_cast<void *(*)()>(symbol("CGColorSpaceCreateDeviceRGB"));
    const auto create = reinterpret_cast<void *(*)(void *, size_t, size_t, size_t, size_t, void *, uint32_t)>(symbol("CGBitmapContextCreate"));
    const auto draw = reinterpret_cast<void (*)(void *, hm::graphics::CGRect, void *)>(symbol("CGContextDrawImage"));
    const auto translate = reinterpret_cast<void (*)(void *, double, double)>(symbol("CGContextTranslateCTM"));
    const auto scale = reinterpret_cast<void (*)(void *, double, double)>(symbol("CGContextScaleCTM"));
    const auto makeImage = reinterpret_cast<void *(*)(void *)>(symbol("CGBitmapContextCreateImage"));
    const auto release = reinterpret_cast<void (*)(void *)>(symbol("CFRelease"));
    if (!colorSpace || !create || !draw || !translate || !scale || !makeImage || !release) return false;
    void *cs = colorSpace();
    void *context = cs ? create(nullptr, width, height, 8, width * 4, cs, 0x2001) : nullptr;
    if (cs) release(cs);
    if (!context) return false;
    // Reflect image rows only. Model geometry, cap insets, contentsRect,
    // contentsCenter and the UIKit-owned flip flags remain untouched.
    translate(context, 0, double(height));
    scale(context, 1, -1);
    draw(context, {{0, 0}, {double(width), double(height)}}, contents);
    void *image = makeImage(context);
    release(context);
    if (!image) return false;
    const bool marked = RememberPreparedGuestImage(calls, layer, image);
    if (marked) {
        calls.callObjects(layer, "setContents:", image);
        const auto n = CurrentSession().renderer->imageOrientationConversions.fetch_add(1, std::memory_order_relaxed) + 1;
        if (n <= 16) OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Prepared UIKit image orientation guest=%{public}llu count=%{public}llu pixels=%{public}zux%{public}zu",
            (unsigned long long)CurrentSession().logicalPid, (unsigned long long)n, width, height);
    }
    release(image);
    return marked;
}

namespace {
bool RasterizeBackingStore(GuestSceneCalls &calls, void *layer, bool hasChildren)
{
    auto &raster = CurrentSession().renderer->backingRaster;
    if (!raster.attempted) {
        raster.attempted = true;
        using Dlsym = void *(*)(void *, const char *);
        const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
        if (!dlsym) return false;
        const auto symbol = [&](const char *name) { return dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), name); };
        raster.typeID = reinterpret_cast<decltype(raster.typeID)>(symbol("CFGetTypeID"));
        raster.describeType = reinterpret_cast<decltype(raster.describeType)>(symbol("CFCopyTypeIDDescription"));
        raster.release = reinterpret_cast<decltype(raster.release)>(symbol("CFRelease"));
        raster.createColorSpace = reinterpret_cast<decltype(raster.createColorSpace)>(symbol("CGColorSpaceCreateDeviceRGB"));
        raster.createContext = reinterpret_cast<decltype(raster.createContext)>(symbol("CGBitmapContextCreate"));
        raster.createImage = reinterpret_cast<decltype(raster.createImage)>(symbol("CGBitmapContextCreateImage"));
        raster.data = reinterpret_cast<decltype(raster.data)>(symbol("CGBitmapContextGetData"));
        raster.save = reinterpret_cast<decltype(raster.save)>(symbol("CGContextSaveGState"));
        raster.restore = reinterpret_cast<decltype(raster.restore)>(symbol("CGContextRestoreGState"));
        raster.clear = reinterpret_cast<decltype(raster.clear)>(symbol("CGContextClearRect"));
        raster.scale = reinterpret_cast<decltype(raster.scale)>(symbol("CGContextScaleCTM"));
        raster.translate = reinterpret_cast<decltype(raster.translate)>(symbol("CGContextTranslateCTM"));
        raster.ready = raster.typeID && raster.describeType && raster.release && raster.createColorSpace &&
            raster.createContext && raster.createImage && raster.save && raster.restore && raster.clear &&
            raster.scale && raster.translate;
    }
    if (!raster.ready) return false;
    void *contents = calls.callObject(layer, "contents");
    if (!contents || hasChildren) return true;
    const uint64_t type = raster.typeID(contents);
    if (!raster.backingStoreType) {
        void *description = raster.describeType(type);
        const char *name = description ? reinterpret_cast<const char *>(calls.callObject(description, "UTF8String")) : nullptr;
        if (name && !std::strcmp(name, "CABackingStore")) raster.backingStoreType = type;
        if (description) raster.release(description);
    }
    const char *contentsClass = calls.getClassName(calls.getObjectClass(contents));
    const bool tinted = contentsClass && !std::strcmp(contentsClass, "CATintedImage");
    if ((!raster.backingStoreType || type != raster.backingStoreType) && !tinted) return true;
    using Rect = hm::graphics::CGRect;
    using GetRect = Rect (*)(void *, void *);
    using GetScale = double (*)(void *, void *);
    const auto boundsMethod = reinterpret_cast<GetRect>(calls.lookup(layer, "bounds"));
    const auto scaleMethod = reinterpret_cast<GetScale>(calls.lookup(layer, "contentsScale"));
    if (!boundsMethod || !scaleMethod || !calls.lookup(layer, "renderInContext:")) return false;
    const Rect bounds = boundsMethod(layer, calls.selector("bounds"));
    const double scale = scaleMethod(layer, calls.selector("contentsScale"));
    const double pw = std::ceil(bounds.size.width * scale), ph = std::ceil(bounds.size.height * scale);
    constexpr double maxBytes = 64.0 * 1024 * 1024;
    if (!std::isfinite(pw) || !std::isfinite(ph) || !std::isfinite(scale) || scale <= 0 ||
            pw <= 0 || ph <= 0 || pw > maxBytes / 4 || ph > maxBytes / 4 || pw * ph > maxBytes / 4) return false;
    const size_t width = static_cast<size_t>(pw), height = static_cast<size_t>(ph);
    auto *target = &raster.targets[0];
    for (auto &candidate : raster.targets) {
        if (candidate.context && candidate.width == width && candidate.height == height) {
            target = &candidate; break;
        }
        if (candidate.used < target->used) target = &candidate;
    }
    if (!target->context || target->width != width || target->height != height) {
        if (target->context) raster.release(target->context);
        target->context = nullptr;
        if (!raster.colorSpace) raster.colorSpace = raster.createColorSpace();
        // CoreGraphics owns the bitmap storage. A CGImage snapshot must never
        // reference a temporary host vector that expires after this call.
        if (!raster.colorSpace) return false;
        target->context = raster.createContext(nullptr, width, height, 8, width * 4, raster.colorSpace, 0x2001);
        if (!target->context) return false;
        target->width = width; target->height = height;
        raster.contextCreates.fetch_add(1, std::memory_order_relaxed);
    }
    target->used = ++raster.epoch;
    raster.clear(target->context, {{0, 0}, {double(width), double(height)}});
    raster.save(target->context);
    raster.scale(target->context, scale, scale);
    raster.translate(target->context, -bounds.origin.x, -bounds.origin.y);
    calls.callObjects(layer, "renderInContext:", target->context);
    raster.restore(target->context);
    if (raster.data && raster.conversions.load(std::memory_order_relaxed) < 16) {
        const auto *data = static_cast<const uint8_t *>(raster.data(target->context));
        const uint64_t hash = data ? hm_frame_fnv1a_64(data, width * height * 4) : 0;
        raster.lastPixelHash.store(hash, std::memory_order_relaxed);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Backing pixels audit guest=%{public}llu width=%{public}zu height=%{public}zu hash=0x%{public}llx",
            (unsigned long long)CurrentSession().logicalPid, width, height, (unsigned long long)hash);
    }
    void *image = raster.createImage(target->context);
    if (!image) return false;
    calls.callObjects(layer, "setContents:", image);
    const bool prepared = RememberPreparedGuestImage(calls, layer, image);
    raster.release(image); // CALayer owns the snapshot; context stays reusable.
    raster.conversions.fetch_add(1, std::memory_order_relaxed);
    return prepared;
}
} // namespace

bool GuestSceneCalls::RefreshEstablishedWindow()
{
    auto &session = CurrentSession();
    void *window = reinterpret_cast<void *>(session.g_establishedWindow.load(std::memory_order_acquire));
    if (!window || guestWorker || session.stopRequested.load(std::memory_order_acquire)) return false;
    uint32_t width = 0, height = 0;
    {
        std::lock_guard<std::mutex> lock(session.surface->mutex);
        if (!session.surface->visible || !session.surface->window) return true;
        width = session.surface->width; height = session.surface->height;
    }
    constexpr uint64_t maxPixels = (64ULL * 1024 * 1024) / 4;
    if (!width || !height || uint64_t(width) * height > maxPixels) return false;
    const double scale = hm_process_display_scale(session.g_activeProcess);
    if (!std::isfinite(scale) || scale <= 0) return false;
    const double logicalWidth = width / scale, logicalHeight = height / scale;
    struct InspectionScope {
        bool previous;
        ~InspectionScope() { inspectingUiSnapshot = previous; }
    } inspection {inspectingUiSnapshot};
    inspectingUiSnapshot = true;
    struct Pool {
        GuestSceneCalls &calls;
        void *object;
        ~Pool() { if (object) calls.callObject(object, "drain"); }
    } pool {*this, callObject(callObject(getClass("NSAutoreleasePool"), "alloc"), "init")};
    if (!pool.object) return false;
    void *controller = callObject(window, "rootViewController");
    void *view = controller ? callObject(controller, "view") : nullptr;
    void *layer = callObject(view ? view : window, "layer");
    if (!layer) return false;
    if (session.guestSurfaceGeometryChanged.exchange(false, std::memory_order_acq_rel)) {
        const auto assign = [&](void *object, const char *name) {
            void *implementation = lookup(object, name);
            if (implementation) {
                using SetRect = void (*)(void *, void *, double, double, double, double);
                reinterpret_cast<SetRect>(implementation)(object, selector(name), 0, 0, logicalWidth, logicalHeight);
            }
        };
        assign(window, "setFrame:"); assign(window, "setBounds:");
        if (view) { assign(view, "setFrame:"); assign(view, "setBounds:"); }
        assign(layer, "setFrame:"); assign(layer, "setBounds:");
    }
    callObject(window, "layoutIfNeeded");
    if (view) callObject(view, "layoutIfNeeded");
    bool backingReady = true;
    const auto displayTree = [&](auto &self, void *current) -> void {
        if (!current || !backingReady) return;
        void *delegate = callObject(current, "delegate");
        void *text = delegate && lookup(delegate, "text") ? callObject(delegate, "text") : nullptr;
        using NeedsDisplay = bool (*)(void *, void *);
        const auto needs = reinterpret_cast<NeedsDisplay>(lookup(current, "needsDisplay"));
        const bool dirty = needs && needs(current, selector("needsDisplay"));
        callObject(current, "layoutIfNeeded");
        callObject(current, "displayIfNeeded");
        if (text && session.sceneLayerAudits.fetch_add(1, std::memory_order_relaxed) < 16) {
            using Dlsym = void *(*)(void *, const char *);
            const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
            const auto symbol = [&](const char *name) { return dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), name); };
            const auto typeID = reinterpret_cast<uint64_t (*)(void *)>(symbol("CFGetTypeID"));
            const auto describe = reinterpret_cast<void *(*)(uint64_t)>(symbol("CFCopyTypeIDDescription"));
            const auto release = reinterpret_cast<void (*)(void *)>(symbol("CFRelease"));
            void *contents = callObject(current, "contents");
            void *description = contents && typeID && describe ? describe(typeID(contents)) : nullptr;
            const char *kind = description ? reinterpret_cast<const char *>(callObject(description, "UTF8String")) : "nil";
            const char *value = reinterpret_cast<const char *>(callObject(text, "UTF8String"));
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Layer text audit guest=%{public}llu dirtyBefore=%{public}d dirtyAfter=%{public}d contents=%{public}s text=%{public}.160s",
                (unsigned long long)session.logicalPid, dirty ? 1 : 0,
                needs && needs(current, selector("needsDisplay")) ? 1 : 0, kind ? kind : "unknown", value ? value : "nil");
            if (description && release) release(description);
        }
        void *children = callObject(current, "sublayers");
        const auto count = children ? callCount(children, "count") : 0;
        if (!PrepareGuestImageLayer(*this, current) || !RasterizeBackingStore(*this, current, count != 0)) {
            backingReady = false; return;
        }
        for (unsigned long index = 0; index < count; ++index)
            self(self, callObjects(children, "objectAtIndexedSubscript:", reinterpret_cast<void *>(index)));
    };
    displayTree(displayTree, layer);
    if (!backingReady) return false;
    callObject(getClass("CATransaction"), "flush");
    const size_t size = static_cast<size_t>(width) * height * 4;
    session.sceneFramePixels.resize(size);
    char error[512] {};
    if (hm_ca_renderer_render_layer(layer, nullptr, width, height, logicalWidth, logicalHeight,
            session.sceneFramePixels.data(), size, error, sizeof(error)) != 0) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
            "Continuous render failed guest=%{public}llu error=%{public}s",
            (unsigned long long)session.logicalPid, error);
        return false;
    }
    const auto presented = hm_harmony_surface_present_layer_snapshot(
        session.sceneFramePixels.data(), size, width, height, width * 4);
    if (!presented.success) return false;
    const uint64_t paints = session.scenePaints.fetch_add(1, std::memory_order_relaxed) + 1;
    // One native record fits hilog and binds identity/hash/sequence to the
    // actual submitted frame. This also preserves presented/replayed flags.
    const auto frame = hm_frame_diagnostics_for_session(session.logicalPid, 1);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Continuous frame guest=%{public}llu timerReceives=%{public}llu paints=%{public}llu frames=%{public}s",
        (unsigned long long)session.logicalPid,
        (unsigned long long)hm_process_timer_delivery_count(session.g_activeProcess),
        (unsigned long long)paints, frame.c_str());
    return true;
}
} // namespace hm::probe
#endif
