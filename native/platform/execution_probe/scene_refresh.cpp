#include "scene.h"
#include "../guest_registry.h"
#include "harmony_surface.h"
#include "harmony_surface_state.h"
#include "ca_layer_renderer.h"
#include "ca_renderer_state.h"
#include "bgra_frame.h"
#include "frame_diagnostics.h"
#include "render_performance.h"
#include <cstdio>
#include <algorithm>
#include <chrono>

extern "C" int hm_ca_renderer_render_layer_region(void *rootLayer, void *sceneContext, uint32_t width, uint32_t height,
    double logicalWidth, double logicalHeight, uint8_t *output, size_t outputSize, char *error, size_t errorSize,
    uint32_t regionCount, const uint32_t *regions);
extern "C" int hm_ca_renderer_render_layer_deferred(void *rootLayer, void *sceneContext,
    uint32_t width, uint32_t height, double logicalWidth, double logicalHeight,
    char *error, size_t errorSize, void **outTexture);
extern "C" int hm_ca_renderer_readback_texture(void *texture, uint8_t *output,
    size_t outputSize, uint32_t width, uint32_t height);
extern "C" int hm_ca_renderer_readback_texture_strided(void *texture, uint8_t *output,
    size_t outputSize, uint32_t width, uint32_t height, uint32_t rowStride);
extern "C" void hm_ca_renderer_release_texture(void *texture);
#include <mutex>
#include <unordered_map>
#include <cmath>
#include <cstdlib>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe {
namespace {
using namespace hm::graphics;

RenderPerformanceMode ScenePerformanceMode()
{
    // The tool writes this control in the debug app's shared private files.
    // Read once per process so each cold run uses a single experiment mode.
    static const auto mode = [] {
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-performance", "r");
        if (!file) return RenderPerformanceMode::off;
        char value[32] {};
        const int read = std::fscanf(file, "%31s", value);
        std::fclose(file);
        if (read != 1) return RenderPerformanceMode::off;
        if (std::strcmp(value, "baseline") == 0) return RenderPerformanceMode::baseline;
        if (std::strcmp(value, "skip-layer-layout") == 0) return RenderPerformanceMode::skipLayerLayout;
        if (std::strcmp(value, "skip-layer-display") == 0) return RenderPerformanceMode::skipLayerDisplay;
        return RenderPerformanceMode::off;
    }();
    return mode;
}

struct ScenePerformanceScope {
    RenderPerformanceFrame *previous = activeRenderPerformance;
    RenderPerformanceFrame frame;

    explicit ScenePerformanceScope(const GuestSessionState &session)
        : frame {session.logicalPid, session.g_guestBegin, 0, ScenePerformanceMode()}
    {
        if (frame.mode == RenderPerformanceMode::off) return;
        static std::atomic<unsigned long long> nextId {1};
        frame.id = nextId.fetch_add(1, std::memory_order_relaxed);
        activeRenderPerformance = &frame;
    }

    ~ScenePerformanceScope()
    {
        activeRenderPerformance = previous;
        if (!frame.id) return;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPerf",
            "frame_id=%{public}llu pid=%{public}d tid=%{public}ld guest=%{public}llu cache_base=%{public}llx mode=%{public}d layoutIfNeeded_count=%{public}llu layoutIfNeeded_total_ns=%{public}llu displayIfNeeded_count=%{public}llu displayIfNeeded_total_ns=%{public}llu",
            frame.id, getpid(), syscall(SYS_gettid), (unsigned long long)frame.guest,
            (unsigned long long)frame.cacheBase, static_cast<int>(frame.mode),
            (unsigned long long)frame.layoutCount, (unsigned long long)frame.layoutNs,
            (unsigned long long)frame.displayCount, (unsigned long long)frame.displayNs);
    }
};

const char preparedImageKey = 0;
const char preparedImageHashKey = 0;

void AuditSwitchLayers(GuestSceneCalls &calls, void *root, uint64_t paint)
{
    unsigned visited = 0;
    const auto walk = [&](auto &self, void *layer, unsigned depth, bool inSwitch) -> void {
        if (!layer || depth > 14 || ++visited > 128) return;
        auto *delegate = calls.callObject(layer, "delegate");
        const char *name = delegate ? calls.getClassName(calls.getObjectClass(delegate)) : "nil";
        inSwitch |= name && !std::strcmp(name, "UISwitchModernVisualElement");
        if (inSwitch) {
            const auto record = [&](void *object, const char *kind) {
                using Rect = hm::graphics::CGRect;
                using GetRect = Rect (*)(void *, void *);
                using GetDouble = double (*)(void *, void *);
                const auto frame = reinterpret_cast<GetRect>(calls.lookup(object, "frame"));
                const auto radius = reinterpret_cast<GetDouble>(calls.lookup(object, "cornerRadius"));
                if (!frame || !radius) return;
                const auto f = frame(object, calls.selector("frame"));
                auto *mask = calls.callObject(object, "mask");
                auto *keys = calls.callObject(object, "animationKeys");
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSwitch",
                    "guest=%{public}llu paint=%{public}llu depth=%{public}u layer=%{public}p kind=%{public}s class=%{public}s delegate=%{public}s frame=(%{public}.2f,%{public}.2f,%{public}.2f,%{public}.2f) radius=%{public}.2f clip=%{public}lu mask=%{public}p animations=%{public}lu",
                    (unsigned long long)CurrentSession().logicalPid, (unsigned long long)paint,
                    depth, layer, kind, calls.getClassName(calls.getObjectClass(object)), name ? name : "nil",
                    f.origin.x, f.origin.y, f.size.width, f.size.height,
                    radius(object, calls.selector("cornerRadius")), calls.callCount(object, "masksToBounds"),
                    mask, calls.callCount(keys, "count"));
            };
            record(layer, "model");
            if (auto *presentation = calls.callObject(layer, "presentationLayer"))
                record(presentation, "presentation");
        }
        auto *children = calls.callObject(layer, "sublayers");
        const auto count = calls.callCount(children, "count");
        for (unsigned long i = 0; i < count && visited < 128; ++i)
            self(self, calls.callObjects(children, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i)), depth + 1, inSwitch);
    };
    walk(walk, root, 0, false);
}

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
    // Any layer whose contents is a CGImage, not only a UIImageView's.
    //
    // Limiting this to UIImageView left SwiftUI's Text upside down: a label's
    // backing store is a CGImage on a plain CALayer, so the reflection that
    // makes CGImage rows read the way CARenderer wants never ran for it. The
    // type check below still refuses anything that is not a CGImage, so a layer
    // with other contents is untouched.
    static std::atomic<unsigned> enterLogs {0};
    if (enterLogs.fetch_add(1, std::memory_order_relaxed) < 20)
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosImgPrep",
            "PrepareGuestImageLayer imageView=%{public}d",
            IsImageViewLayer(calls, layer) ? 1 : 0);
    if (!calls.callCount(layer, "contentsAreFlipped")) return true;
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
    // A CABackingStore (type 0x56) is not a CGImage (0x55), yet CARenderer
    // reads its rows the same way; leaving it unreflected is what kept SwiftUI
    // Text upside down. It answers -CGImage with the image it backs, so convert
    // first and then take the ordinary path - the CGImage accessors below would
    // not accept the backing store itself.
    void *source = contents;
    if (typeID(source) != imageTypeID()) {
        const auto responds = calls.callCount(source, "CGImage") != 0;
        if (responds) source = calls.callObject(source, "CGImage");
        if (!source || typeID(source) != imageTypeID()) return true;
        static std::atomic<unsigned> convLogs {0};
        if (convLogs.fetch_add(1, std::memory_order_relaxed) < 8)
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosImgPrep",
                "converted a non-CGImage contents to CGImage for reflection");
    }
    const auto widthFn = reinterpret_cast<size_t (*)(void *)>(symbol("CGImageGetWidth"));
    const auto heightFn = reinterpret_cast<size_t (*)(void *)>(symbol("CGImageGetHeight"));
    const auto bitsFn = reinterpret_cast<size_t (*)(void *)>(symbol("CGImageGetBitsPerComponent"));
    if (!widthFn || !heightFn || !bitsFn) return false;
    // The current UI render target is eight bits per component. Leave HDR
    // image formats outside this compatibility path rather than truncate them.
    if (bitsFn(source) != 8) return true;
    const size_t width = widthFn(source), height = heightFn(source);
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
    //
    // A/B: harmonios-no-image-flip=1 draws without the reflection, which is how
    // to tell whether a layer that arrives upside down was flipped here or
    // upstream.
    static const bool reflectRows = [] {
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-no-image-flip", "r");
        if (!file) return true;
        int value = 1; const bool parsed = std::fscanf(file, "%d", &value) == 1;
        std::fclose(file);
        return !(parsed && value == 1);
    }();
    if (reflectRows) {
        translate(context, 0, double(height));
        scale(context, 1, -1);
    }
    draw(context, {{0, 0}, {double(width), double(height)}}, source);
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
struct LayerFacts {
    void *contents = nullptr;
    bool dirty = false;
    bool boundsValid = false;
    hm::graphics::CGRect bounds {};
    double scale = 0;
    bool scaleValid = false;
};

// Per-session caches for the render path.
//
// These were process-wide statics keyed on layer pointers. Two guests inside the
// host share one address space, so a pointer from guest B could match an entry
// guest A had written, and the two trees collided: guest B faulted within a
// minute of starting whenever A was also running. One cache per session removes
// the shared keys entirely.
struct RenderCache {
    std::mutex mutex;
    struct WalkKey { void *contents; hm::graphics::CGRect bounds; double scale; uint64_t hash; float wx, wy; };
    std::unordered_map<void *, WalkKey> walkCache;
    std::unordered_map<void *, std::pair<void *, uint64_t>> rasterizedHashes;
    struct FrameRecord { std::array<float, 4> rect; uint64_t generation; bool moving; };
    std::unordered_map<void *, FrameRecord> lastWindowFrames;
    /// Whether a layer's contents is a CABackingStore, keyed by the layer with
    /// the class pointer it was decided with. Per session: two guests share an
    /// address space, so a process-wide map would let one guest's layer answer
    /// for the other's.
    std::unordered_map<void *, std::pair<void *, bool>> contentsKind;
    uint64_t frameGeneration = 0;
    void *directContext = nullptr;
    size_t directWidth = 0, directHeight = 0;
    void (*directRelease)(void *) = nullptr;
};

static RenderCache &CacheFor(GuestSessionState &session)
{
    if (!session.renderCache) session.renderCache = new RenderCache();
    return *static_cast<RenderCache *>(session.renderCache);
}

bool RasterizeBackingStore(GuestSceneCalls &calls, void *layer, bool hasChildren,
    bool *didRasterize = nullptr, float windowX = 0, float windowY = 0,
    const LayerFacts *facts = nullptr)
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
    void *contents = facts ? facts->contents : calls.callObject(layer, "contents");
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
    // Skip re-rasterization when UIKit has not redrawn this layer: the
    // backing-store pointer, bounds and contents scale together identify
    // the rendered content. A dirty flag (needsDisplay) always forces a
    // fresh render. This cuts the walk cost for unchanged layers from a
    // full renderInContext to three objc reads.
    auto &cache = CacheFor(CurrentSession());
    const bool dirty = facts ? facts->dirty : calls.callCount(layer, "needsDisplay") != 0;
    if (!dirty) {
        const Rect boundsNow = (facts && facts->boundsValid) ? facts->bounds
            : boundsMethod(layer, calls.selector("bounds"));
        const double scaleNow = (facts && facts->scaleValid) ? facts->scale
            : scaleMethod(layer, calls.selector("contentsScale"));
        std::lock_guard<std::mutex> lock(cache.mutex);
        const auto it = cache.walkCache.find(layer);
        if (it != cache.walkCache.end() && it->second.contents == contents &&
                it->second.scale == scaleNow &&
                it->second.wx == windowX && it->second.wy == windowY &&
                it->second.bounds.origin.x == boundsNow.origin.x &&
                it->second.bounds.origin.y == boundsNow.origin.y &&
                it->second.bounds.size.width == boundsNow.size.width &&
                it->second.bounds.size.height == boundsNow.size.height) {
            if (didRasterize) *didRasterize = false;
            return true;
        }
    }
    if (didRasterize) *didRasterize = false;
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
    // A CGBitmapContext's origin is bottom left, so what it draws lands in the
    // rows CARenderer reads as the bottom of the layer. Image layers were already
    // reflected for that reason in PrepareGuestImageLayer; a rasterized
    // CABackingStore was not, which left the Text of a SwiftUI label upside down
    // while its CGImage-drawn siblings read normally. Reflect here so both
    // content kinds arrive in the same row order.
    //
    // Whether every layer wants this is not yet settled: turning it on for every
    // backing store flipped the labels that had been correct. Until the audit says
    // which class needs it, the choice is a file switch so both readings can be
    // measured on the device without a rebuild.
    //   harmonios-reflect-owner=<substring>  reflect only layers whose delegate
    //                                        class contains this text
    //   harmonios-reflect-owner=none         reflect nothing
    //   harmonios-reflect-owner=nil          reflect only layers with no delegate
    //
    // The file is read once per process, so a change takes effect when the guest
    // is restarted.
    // "all" reflects every rasterised layer, which is the behaviour this path has
    // had since the reflection was added. Any other value reflects only layers
    // whose delegate class name contains it, and "none" reflects nothing - so the
    // three readings can be compared on the device without a rebuild.
    static const std::string reflectOwner = [] {
        std::string value("all");
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-reflect-owner", "r");
        if (!file) return value;
        char buffer[128] {};
        if (std::fgets(buffer, sizeof(buffer), file)) {
            value.assign(buffer);
            while (!value.empty() && (value.back() == '\n' || value.back() == '\r')) value.pop_back();
        }
        std::fclose(file);
        return value;
    }();
    bool reflectThis = reflectOwner == "all";
    if (!reflectThis && !reflectOwner.empty() && reflectOwner != "none") {
        void *delegate = calls.callObject(layer, "delegate");
        const char *owner = delegate ? calls.getClassName(calls.getObjectClass(delegate)) : nullptr;
        if (reflectOwner == "nil" || reflectOwner == "(nil)") {
            // A layer with no delegate at all: SwiftUI builds its layers directly,
            // so this is a real case rather than a degenerate one.
            reflectThis = owner == nullptr;
        } else {
            reflectThis = owner && std::strstr(owner, reflectOwner.c_str()) != nullptr;
        }
    }
    if (reflectThis) {
        raster.translate(target->context, 0, double(height));
        raster.scale(target->context, 1, -1);
    }
    raster.scale(target->context, scale, scale);
    raster.translate(target->context, -bounds.origin.x, -bounds.origin.y);
    calls.callObjects(layer, "renderInContext:", target->context);
    raster.restore(target->context);
    const auto *data = raster.data ? static_cast<const uint8_t *>(raster.data(target->context)) : nullptr;
    const uint64_t hash = data ? hm_frame_fnv1a_64(data, width * height * 4) : 0;
    if (raster.conversions.load(std::memory_order_relaxed) < 16) {
        raster.lastPixelHash.store(hash, std::memory_order_relaxed);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Backing pixels audit guest=%{public}llu width=%{public}zu height=%{public}zu hash=0x%{public}llx",
            (unsigned long long)CurrentSession().logicalPid, width, height, (unsigned long long)hash);
    }

    // Skip setContents when the rasterized pixels are identical to the
    // image already installed on this layer. Writing an equal image still
    // dirties the layer, which drives the next update cycle and keeps the
    // pipeline perpetually busy (self-inflicted repaint churn). The skip
    // requires BOTH the pixel hash and the installed contents pointer to
    // match, so a recycled layer address cannot false-match.
    {
        std::lock_guard<std::mutex> lock(cache.mutex);
        const auto it = cache.rasterizedHashes.find(layer);
        if (it != cache.rasterizedHashes.end() && it->second.first == contents &&
                it->second.second == hash) return true;
        cache.rasterizedHashes[layer] = {contents, hash};
        if (cache.rasterizedHashes.size() > 256) cache.rasterizedHashes.clear();
    }
    void *image = raster.createImage(target->context);
    if (!image) return false;
    calls.callObjects(layer, "setContents:", image);
    const bool prepared = RememberPreparedGuestImage(calls, layer, image);
    raster.release(image); // CALayer owns the snapshot; context stays reusable.
    {
        const Rect boundsNow = (facts && facts->boundsValid) ? facts->bounds
            : boundsMethod(layer, calls.selector("bounds"));
        const double scaleNow = (facts && facts->scaleValid) ? facts->scale
            : scaleMethod(layer, calls.selector("contentsScale"));
        std::lock_guard<std::mutex> lock(cache.mutex);
        cache.walkCache[layer] = {contents, boundsNow, scaleNow, hash, windowX, windowY};
        if (cache.walkCache.size() > 256) cache.walkCache.clear();
    }
    if (didRasterize) *didRasterize = true;
    raster.conversions.fetch_add(1, std::memory_order_relaxed);
    return prepared;
}
} // namespace

namespace {

static void LogPresentedFrame(GuestSessionState &session);

static void LogPresentedFrame(GuestSessionState &session)
{
    char buffer[1400] {};
    const auto frame = hm_frame_diagnostics_for_session(session.logicalPid, 1);
    std::snprintf(buffer, sizeof(buffer),
        "Continuous frame guest=%llu timerReceives=%llu paints=%llu frames=%s",
        (unsigned long long)session.logicalPid,
        (unsigned long long)hm_process_timer_delivery_count(session.g_activeProcess),
        (unsigned long long)session.scenePaints.load(std::memory_order_relaxed),
        frame.c_str());
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "%{public}s", buffer);
}


// Presenter thread: copies the handed-over frame into the HarmonyOS
// graphic buffer and flushes it. Runs without the guest execution gate
// (pure host-side work), so a stalled compositor never blocks the guest
// main thread.
// Host callbacks for the Rust presenter contract (runtime/src/presenter.rs).
//
// The Rust side owns the rule "render only while holding a published recovery
// point"; these functions are the part that can only live in C++, because
// publishing means writing this thread's thread-local signal state through a
// sigsetjmp frame.
// The Rust presenter contract (runtime/src/presenter.rs): it owns the rule that
// guest code may only run while a recovery point is published.
struct HostApiTable {
    void *(*publish)(void *);
    void (*release)(void *, void *);
    void *(*render)(void *, void *);
    bool (*readback)(void *, void *, size_t);
    void (*releaseTexture)(void *);
    bool (*present)(void *, const uint8_t *, size_t, uint32_t, uint32_t);
};
// The Rust walk owns the change decisions: when to ask the guest for
// needsDisplay, what counts as a move, which rects to repaint.
struct WalkHandle;
extern "C" WalkHandle *hm_walk_create(uint64_t needsDisplayFrames);
extern "C" void hm_walk_destroy(WalkHandle *handle);
extern "C" uint64_t hm_walk_begin(WalkHandle *handle);
extern "C" int hm_walk_needs_query(const WalkHandle *handle, size_t layer);
extern "C" void hm_walk_set_needs(WalkHandle *handle, size_t layer, int dirty);
extern "C" int hm_walk_record_layer(WalkHandle *handle, size_t layer, float x, float y,
    float w, float h, int moving, uint32_t *out);
extern "C" int hm_walk_retire(WalkHandle *handle, uint32_t *out);
extern "C" size_t hm_walk_tracked(const WalkHandle *handle);

extern "C" int hm_presenter_render_frame(void *context, const HostApiTable *api, void *root,
    uint8_t *pixels, size_t size, uint32_t width, uint32_t height);

struct PresenterContext {
    GuestSessionState *session;
    void *layer;
    uint32_t width;
    uint32_t height;
    double logicalWidth;
    double logicalHeight;
    char error[256];
    void *texture;
    int renderResult;
    std::vector<uint8_t> pixels;
};

extern "C" __attribute__((visibility("default"))) void *presenter_publish(void *raw)
{
    auto *context = static_cast<PresenterContext *>(raw);
    return context;  // The guard token is the context itself.
}

extern "C" __attribute__((visibility("default"))) void presenter_release(void *, void *) {}

extern "C" __attribute__((visibility("default"))) void *presenter_render(void *raw, void *)
{
    auto *context = static_cast<PresenterContext *>(raw);
    auto &session = *context->session;
    GuestExecutionScope guestScope(session);
    if (guestScope.Faulted()) return nullptr;
    GuestSceneCalls calls;
    void *transaction = calls.getClass("CATransaction");
    if (transaction) calls.callObjects(transaction, "lock", nullptr);
    void *texture = nullptr;
    context->renderResult = hm_ca_renderer_render_layer_deferred(context->layer, nullptr,
        context->width, context->height, context->logicalWidth, context->logicalHeight,
        context->error, sizeof(context->error), &texture);
    if (transaction) calls.callObjects(transaction, "unlock", nullptr);
    if (guestScope.Faulted() || context->renderResult != 0) return nullptr;
    context->texture = texture;
    return texture;
}

extern "C" __attribute__((visibility("default"))) bool presenter_readback(void *texture, void *out, size_t size)
{
    return hm_ca_renderer_readback_texture(texture, static_cast<uint8_t *>(out), size,
        0, 0) == 0;
}

extern "C" __attribute__((visibility("default"))) void presenter_release_texture(void *texture)
{
    if (texture) hm_ca_renderer_release_texture(texture);
}

extern "C" __attribute__((visibility("default"))) bool presenter_present(void *, const uint8_t *pixels, size_t size,
    uint32_t width, uint32_t height)
{
    const auto presented = hm_harmony_surface_present_layer_snapshot(
        pixels, size, width, height, width * 4);
    return presented.success;
}

// Present callback handed to the Rust queue: it presents the rented buffer
// directly, so the frame is never copied out of the queue's memory.
extern "C" __attribute__((visibility("default"))) bool presenter_present_rented(
    void *, const uint8_t *pixels, size_t size, uint32_t width, uint32_t height)
{
    const auto presented = hm_harmony_surface_present_layer_snapshot(
        pixels, size, width, height, width * 4);
    return presented.success;
}

// Accessors for the Rust layer traversal (runtime/src/walk.rs, hm_walk_run).
//
// The traversal itself lives in Rust so that the per-layer decisions do not
// each cross the boundary; what cannot move is reading a layer's properties,
// because every read is a guest Objective-C message. These five callbacks are
// that boundary, called once per layer per frame rather than once per decision.
// The Rust frame hand-off (runtime/src/present_queue.rs). Buffers are rented and
// handed back rather than copied: copying measured 14MB per frame on the main
// thread.
struct PresentHandle;
extern "C" void hm_present_release_rented(PresentHandle *handle);
// Returns a rented buffer to the queue unless the frame was handed over. Every
// exit from the render path has to release the buffer: leaving one rented leaks
// it, and the next rent overwrites the slot, so the main thread keeps writing
// through a dangling pointer. That is what faulted guest B in the dual-app run.
struct RentGuard {
    void *queue;
    bool consumed = false;
    ~RentGuard() {
        if (queue && !consumed)
            hm_present_release_rented(static_cast<PresentHandle *>(queue));
    }
};

extern "C" PresentHandle *hm_present_create();
extern "C" void hm_present_destroy(PresentHandle *handle);
extern "C" int hm_present_offer(PresentHandle *handle, void *root, uint32_t width,
    uint32_t height, double logicalWidth, double logicalHeight);
extern "C" uint8_t *hm_present_rent(PresentHandle *handle, size_t size, size_t *outLen);
extern "C" int hm_present_offer_rented(PresentHandle *handle, uint32_t width, uint32_t height);
extern "C" int hm_present_take_and_present(PresentHandle *handle, uint64_t timeoutMs,
    bool (*present)(void *, const uint8_t *, size_t, uint32_t, uint32_t), void *context,
    void **root, uint32_t *width, uint32_t *height, double *logicalWidth, double *logicalHeight);
extern "C" void hm_present_finish(PresentHandle *handle, int ok);
extern "C" void hm_present_stop(PresentHandle *handle);

// Mirrors the Rust structures in runtime/src/walk.rs.
struct WalkApiTable {
    bool (*facts)(void *, void *, void *);
    void *(*child)(void *, void *, uint32_t);
    void (*layout)(void *, void *);
    bool (*rasterize)(void *, void *);
};
struct WalkOutcomeTable {
    uint64_t visited;
    uint64_t dirtyRects;
    uint64_t moved;
    uint64_t rasterized;
    uint64_t presentation;
    bool aborted;
    bool overflow;
    uint64_t area;
};
extern "C" int hm_walk_run(WalkHandle *handle, const WalkApiTable *api, void *context,
    void *root, uint32_t *out, WalkOutcomeTable *outcome);

struct WalkContext {
    GuestSceneCalls *calls;
    GuestSessionState *session;
    uint64_t paintStart;
    bool backingReady;
};

extern "C" bool walk_facts(void *raw, void *layer, void *out)
{
    auto *context = static_cast<WalkContext *>(raw);
    auto &calls = *context->calls;
    struct Facts {
        float window[4];
        bool moving;
        bool dirty;
        bool needsLayout;
        uint32_t children;
    };
    auto *facts = static_cast<Facts *>(out);
    if (!layer) return false;
    using GetRect = hm::graphics::CGRect (*)(void *, void *);
    const auto frameMethod = reinterpret_cast<GetRect>(calls.lookup(layer, "frame"));
    if (!frameMethod) return false;
    const auto frame = frameMethod(layer, calls.selector("frame"));
    facts->window[0] = frame.origin.x;
    facts->window[1] = frame.origin.y;
    facts->window[2] = frame.size.width;
    facts->window[3] = frame.size.height;
    using NeedsDisplay = bool (*)(void *, void *);
    const auto needs = reinterpret_cast<NeedsDisplay>(calls.lookup(layer, "needsDisplay"));
    facts->dirty = needs && needs(layer, calls.selector("needsDisplay"));
    // What the guest itself asked for, kept before this function forces a repaint
    // below: a layer forced dirty for its row order has no pending layout, so
    // layoutIfNeeded must not run for it (about six microseconds a layer).
    const bool guestDirty = facts->dirty;
    // A CABackingStore's rows arrive the opposite way round from a CGImage's.
    // The rasterising path reflects them, but it only runs for a dirty layer, and
    // a SwiftUI label whose text has not changed never marks itself dirty: its
    // mirrored image is installed once and kept. Reporting these layers dirty is
    // what routes them through the reflection. A handful of text layers costs far
    // less than shipping upside-down text.
    if (!facts->dirty) {
        // Asking each layer for its contents and class costs two guest messages,
        // and the walk sees well over a hundred layers a frame. A layer's class
        // does not change, so the answer is remembered per layer once and reused;
        // a recycled address is caught because the record also keeps the class
        // pointer it was decided with.
        auto &kindCache = CacheFor(*context->session);
        void *contentsNow = calls.callObject(layer, "contents");
        if (contentsNow) {
            void *kind = calls.getObjectClass(contentsNow);
            bool backingStore = false;
            bool known = false;
            {
                std::lock_guard<std::mutex> lock(kindCache.mutex);
                const auto it = kindCache.contentsKind.find(layer);
                if (it != kindCache.contentsKind.end() && it->second.first == kind) {
                    backingStore = it->second.second;
                    known = true;
                }
                if (!known && kindCache.contentsKind.size() > 4096) kindCache.contentsKind.clear();
            }
            if (!known) {
                const char *name = calls.getClassName(kind);
                backingStore = name && !std::strcmp(name, "CABackingStore");
                std::lock_guard<std::mutex> lock(kindCache.mutex);
                kindCache.contentsKind[layer] = {kind, backingStore};
            }
            if (backingStore) facts->dirty = true;
        }
    }
    // Layout and repaint are separate decisions: only the guest's own dirty flag
    // means there is layout to do.
    facts->needsLayout = guestDirty;
    // SwiftUI animates by moving the presentation layer while the model layer
    // stays put, so the on-screen rect has to come from the presentation copy.
    // Without this the walk reports the model position and the transition never
    // shows - the first Rust traversal failed every check for exactly that
    // reason.
    facts->moving = false;
    if (auto *presentation = calls.callObject(layer, "presentationLayer")) {
        const auto pFrameMethod = reinterpret_cast<GetRect>(calls.lookup(presentation, "frame"));
        if (pFrameMethod) {
            const auto pf = pFrameMethod(presentation, calls.selector("frame"));
            if (std::isfinite(pf.origin.x) && std::isfinite(pf.origin.y) &&
                    pf.size.width > 0 && pf.size.height > 0) {
                facts->moving = std::fabs(pf.origin.x - frame.origin.x) > 0.5f ||
                    std::fabs(pf.origin.y - frame.origin.y) > 0.5f ||
                    std::fabs(pf.size.width - frame.size.width) > 0.5f ||
                    std::fabs(pf.size.height - frame.size.height) > 0.5f;
                facts->window[0] = pf.origin.x;
                facts->window[1] = pf.origin.y;
                facts->window[2] = pf.size.width;
                facts->window[3] = pf.size.height;
            }
        }
    }
    auto *children = static_cast<void *>(calls.callObject(layer, "sublayers"));
    facts->children = children ? static_cast<uint32_t>(calls.callCount(children, "count")) : 0;
    return true;
}

extern "C" void *walk_child(void *raw, void *layer, uint32_t index)
{
    auto *context = static_cast<WalkContext *>(raw);
    auto &calls = *context->calls;
    auto *children = static_cast<void *>(calls.callObject(layer, "sublayers"));
    if (!children) return nullptr;
    return calls.callObjects(children, "objectAtIndexedSubscript:",
        reinterpret_cast<void *>(static_cast<uintptr_t>(index)));
}

extern "C" void walk_layout(void *raw, void *layer)
{
    auto *context = static_cast<WalkContext *>(raw);
    auto &calls = *context->calls;
    calls.callObject(layer, "layoutIfNeeded");
}

extern "C" bool walk_rasterize(void *raw, void *layer)
{
    auto *context = static_cast<WalkContext *>(raw);
    auto &calls = *context->calls;
    bool didRasterize = false;
    if (!PrepareGuestImageLayer(calls, layer)) { context->backingReady = false; return false; }
    if (!RasterizeBackingStore(calls, layer, false, &didRasterize, 0.0f, 0.0f, nullptr)) {
        context->backingReady = false;
        return false;
    }
    if (didRasterize) context->session->walkRasterized.fetch_add(1, std::memory_order_relaxed);
    return true;
}

void *PresentWorkerMain(void *argument)
{
    auto *session = static_cast<GuestSessionState *>(argument);
    GuestSessionScope scope(*session);
    auto &slot = session->presentSlot;
    std::vector<uint8_t> frame;
    for (;;) {
        uint32_t width = 0, height = 0;
        void *texture = nullptr;
        void *renderLayer = nullptr;
        double logicalWidth = 0, logicalHeight = 0;
        bool renderJob = false;
        // Ask the Rust queue for the next job. A job that already carries pixels
        // is presented inside that call, straight out of the queue's own buffer,
        // so nothing is copied on this thread.
        texture = nullptr;
        void *takenRoot = nullptr;
        const int kind = session->presentQueue
            ? hm_present_take_and_present(static_cast<PresentHandle *>(session->presentQueue), 50,
                &presenter_present_rented, nullptr, &takenRoot, &width, &height,
                &logicalWidth, &logicalHeight)
            : 0;
        if (kind == 0) {
            if (slot.stop) break;
            continue;
        }
        if (kind == 1) {
            // Already presented by the call above.
            slot.completed.fetch_add(1, std::memory_order_relaxed);
            LogPresentedFrame(*session);
            continue;
        }
        renderLayer = takenRoot;
        renderJob = true;
        if (renderJob && renderLayer) {
            // Render through the Rust presenter contract. It publishes this
            // thread's recovery point before any guest call and releases it on
            // both the success and the fault path, which is the guarantee the
            // worker was missing when it used to fault the whole process here.
            static const HostApiTable hostApi {
                &presenter_publish, &presenter_release, &presenter_render,
                &presenter_readback, &presenter_release_texture, &presenter_present };
            PresenterContext context {session, renderLayer, width, height,
                logicalWidth, logicalHeight, {}, nullptr, 0, {}};
            const size_t need = static_cast<size_t>(width) * height * 4;
            if (frame.size() != need) frame.resize(need);
            const auto renderStart = std::chrono::steady_clock::now();
            const int rustResult = hm_presenter_render_frame(&context, &hostApi, renderLayer,
                frame.data(), frame.size(), width, height);
            const auto renderDone = std::chrono::steady_clock::now();
            slot.textureBusy.store(false, std::memory_order_release);
            bool ok = rustResult == 0;
            {
                using Ms = std::chrono::duration<double, std::milli>;
                static unsigned jobLogs = 0;
                if (jobLogs < 12) {
                    ++jobLogs;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                        "async render job guest=%{public}llu carender=%{public}.1fms ok=%{public}d total=%{public}.1fms",
                        (unsigned long long)session->logicalPid, Ms(renderDone - renderStart).count(),
                        ok ? 1 : 0,
                        Ms(std::chrono::steady_clock::now() - renderStart).count());
                }
            }
            if (ok) {
                slot.completed.fetch_add(1, std::memory_order_relaxed);
                LogPresentedFrame(*session);
            } else {
                slot.failures.fetch_add(1, std::memory_order_relaxed);
            }
            continue;
        }
        // Align each readback row to 64 bytes: the tight 5088-byte rows are
        // not word aligned, and the backend copies row by row.
        static const bool alignRows = [] {
            FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-no-align-rows", "r");
            if (!file) return true;
            int value = 1; const bool parsed = std::fscanf(file, "%d", &value) == 1;
            std::fclose(file); return parsed ? value == 1 : true;
        }();
        const uint32_t tightStride = width * 4;
        const uint32_t readStride = alignRows ? ((tightStride + 63u) & ~63u) : tightStride;
        const size_t size = static_cast<size_t>(readStride) * (height - 1) + tightStride;
        bool ok = false;
        if (texture) {
            // Deferred readback: getBytes on the worker thread, then present.
            if (frame.size() != size) frame.resize(size);
            const auto readStart = std::chrono::steady_clock::now();
            ok = hm_ca_renderer_readback_texture_strided(texture, frame.data(), size, width, height,
                readStride) == 0;
            const auto readDone = std::chrono::steady_clock::now();
            {
                static unsigned readLogs = 0;
                if (readLogs < 10) {
                    ++readLogs;
                    using Ms = std::chrono::duration<double, std::milli>;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                        "async readback guest=%{public}llu ok=%{public}d getBytes=%{public}.1fms",
                        (unsigned long long)session->logicalPid, ok ? 1 : 0,
                        Ms(readDone - readStart).count());
                }
            }
            if (ok) {
                const auto presented = hm_harmony_surface_present_layer_snapshot(
                    frame.data(), size, width, height, readStride);
                ok = presented.success;
            }
            // Release the tenant keep and free the target texture for the
            // next render pass.
            hm_ca_renderer_release_texture(texture);
            slot.textureBusy.store(false, std::memory_order_release);
            slot.inFlight.fetch_sub(1, std::memory_order_acq_rel);
        } else {
            if (frame.size() != size) { slot.failures.fetch_add(1, std::memory_order_relaxed); continue; }
            const auto presented = hm_harmony_surface_present_layer_snapshot(
                frame.data(), size, width, height, width * 4);
            ok = presented.success;
        }
        if (ok) {
            slot.completed.fetch_add(1, std::memory_order_relaxed);
            LogPresentedFrame(*session);
        } else {
            slot.failures.fetch_add(1, std::memory_order_relaxed);
        }
    }
    return nullptr;
}


// Create the Rust queue without starting the worker. The main thread needs the
// queue as soon as it wants to rent a buffer, which is before the first submit
// would have created it.
static bool EnsurePresentQueue(GuestSessionState &session)
{
    if (session.presentQueue) return true;
    session.presentQueue = hm_present_create();
    return session.presentQueue != nullptr;
}

bool EnsurePresentWorker(GuestSessionState &session)
{
    auto &slot = session.presentSlot;
    if (slot.started) return true;
    slot.stop = false;
    if (!EnsurePresentQueue(session)) return false;
    if (pthread_create(&slot.thread, nullptr, PresentWorkerMain, &session) != 0) return false;
    slot.started = true;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Async presenter started guest=%{public}llu", (unsigned long long)session.logicalPid);
    return true;
}

// Hands an owned host backend texture handle to the presenter. The caller
// retains ownership on failure and releases it after synchronous fallback.
bool SubmitTextureToPresenter(GuestSessionState &session, void *texture, uint32_t width, uint32_t height)
{
    if (!texture) return false;
    auto &slot = session.presentSlot;
    if (!EnsurePresentWorker(session)) return false;
    {
        std::lock_guard<std::mutex> lock(slot.mutex);
        if (slot.pending) slot.dropped.fetch_add(1, std::memory_order_relaxed);
        slot.texture = texture;
        slot.width = width;
        slot.height = height;
        slot.pending = true;
    }
    slot.submitted.fetch_add(1, std::memory_order_relaxed);
    slot.ready.notify_one();
    return true;
}

// Hands a RETAINED root layer to the worker, which renders it (under a
// CATransaction lock), reads the texture back and presents. Returns false
// when the worker is still busy with the previous frame.
bool SubmitRenderJob(GuestSessionState &session, void *layer, uint32_t width, uint32_t height,
    double logicalWidth, double logicalHeight)
{
    if (!layer) return false;
    auto &slot = session.presentSlot;
    if (!EnsurePresentWorker(session)) return false;
    GuestSceneCalls calls;
    void *retained = calls.callObjects(layer, "retain", nullptr);
    if (!retained) return false;
    {
        std::lock_guard<std::mutex> lock(slot.mutex);
        if (slot.pending) slot.dropped.fetch_add(1, std::memory_order_relaxed);
        slot.renderLayer = retained;
        slot.renderJob = true;
        slot.width = width;
        slot.height = height;
        slot.renderLogicalWidth = logicalWidth;
        slot.renderLogicalHeight = logicalHeight;
        slot.pending = true;
    }
    slot.submitted.fetch_add(1, std::memory_order_relaxed);
    slot.renderJobs.fetch_add(1, std::memory_order_relaxed);
    slot.ready.notify_one();
    return true;
}

// Returns true when the frame was handed to the worker. When the worker
// has not consumed the previous frame yet, the new one replaces it.
bool SubmitFrameToPresenter(GuestSessionState &session, uint32_t width, uint32_t height)
{
    auto &slot = session.presentSlot;
    const size_t size = static_cast<size_t>(width) * height * 4;
    if (session.sceneFramePixels.size() != size) return false;
    if (!EnsurePresentWorker(session)) return false;
    {
        std::lock_guard<std::mutex> lock(slot.mutex);
        if (slot.pending) slot.dropped.fetch_add(1, std::memory_order_relaxed);
        if (slot.buffer.size() != size) slot.buffer.resize(size);
        std::memcpy(slot.buffer.data(), session.sceneFramePixels.data(), size);
        slot.width = width;
        slot.height = height;
        slot.pending = true;
    }
    slot.submitted.fetch_add(1, std::memory_order_relaxed);
    slot.ready.notify_one();
    return true;
}

} // namespace

// Emits the same "Continuous frame" record the synchronous path prints, so
// verification tools see frames produced off the guest main thread.

void StopPresentWorker(GuestSessionState &session)
{
    auto &slot = session.presentSlot;
    if (!slot.started) return;
    {
        std::lock_guard<std::mutex> lock(slot.mutex);
        slot.stop = true;
    }
    slot.ready.notify_all();
    pthread_join(slot.thread, nullptr);
    if (slot.texture) {
        hm_ca_renderer_release_texture(slot.texture);
        slot.texture = nullptr;
        slot.textureBusy.store(false, std::memory_order_release);
    }
    slot.started = false;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Async presenter stopped guest=%{public}llu submitted=%{public}llu completed=%{public}llu dropped=%{public}llu failures=%{public}llu",
        (unsigned long long)session.logicalPid,
        (unsigned long long)slot.submitted.load(), (unsigned long long)slot.completed.load(),
        (unsigned long long)slot.dropped.load(), (unsigned long long)slot.failures.load());
}

bool GuestSceneCalls::RefreshEstablishedWindow()
{
    auto &session = CurrentSession();
    // Whole-paint wall time, accumulated rather than logged: the per-frame log
    // line is rate limited to the first samples, so it cannot answer "how long
    // does one frame take" once the run is warm.
    struct PaintClock {
        std::chrono::steady_clock::time_point start = std::chrono::steady_clock::now();
        GuestSessionState &s;
        ~PaintClock() {
            using Ms = std::chrono::duration<double, std::milli>;
            s.paintSpanUs.fetch_add(
                uint64_t(Ms(std::chrono::steady_clock::now() - start).count() * 1000.0),
                std::memory_order_relaxed);
            s.paintSpanN.fetch_add(1, std::memory_order_relaxed);
        }
    } paintClock {std::chrono::steady_clock::now(), session};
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
    ScenePerformanceScope performance(session);
    const auto updateLayer = [&](void *target, bool layout) {
        if (!target) return;
        const char *method = layout ? "layoutIfNeeded" : "displayIfNeeded";
        auto &frame = performance.frame;
        if (!frame.id) {
            callObject(target, method);
            return;
        }
        const auto start = RenderPerformanceNow();
        callObject(target, method);
        const auto elapsed = RenderPerformanceNow() - start;
        if (layout) {
            ++frame.layoutCount;
            frame.layoutNs += elapsed;
        } else {
            ++frame.displayCount;
            frame.displayNs += elapsed;
        }
    };
    RenderPerformancePhase prep("prepare");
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
    // Experiment: does CARenderer's per-frame cost scale with pixels? Lower
    // the root layer's contentsScale so it renders into a smaller texture;
    // GPU draw is already under a millisecond, so if beginFrame and carender
    // do not move, their cost is layer-tree work rather than raster.
    static const float renderScalePercent = [] {
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-render-scale", "r");
        // Default 100: full resolution. Halving it did take a frame from
        // 122.7ms to 86.8ms, but the dual-app fixture then lost guest A to a
        // signal 11 after four minutes where full resolution had survived six,
        // and a working dual-app pair outranks 29 percent on frame time.
        // harmonios-render-scale can still be set below 100 for single-guest
        // work, where the faster frames were measured.
        if (!file) return 100.0f;
        float value = 100.0f; const bool parsed = std::fscanf(file, "%f", &value) == 1;
        std::fclose(file); return (parsed && value >= 10.0f && value <= 100.0f) ? value : 100.0f;
    }();
    static bool scaleApplied = false;
    if (!scaleApplied && renderScalePercent < 100.0f && layer) {
        scaleApplied = true;
        using GetScaleD = double (*)(void *, void *);
        using SetScaleD = void (*)(void *, void *, double);
        const auto getScale = reinterpret_cast<GetScaleD>(lookup(layer, "contentsScale"));
        const auto setScale = reinterpret_cast<SetScaleD>(lookup(layer, "setContentsScale:"));
        if (getScale && setScale) {
            const double current = getScale(layer, selector("contentsScale"));
            setScale(layer, selector("setContentsScale:"), current * renderScalePercent / 100.0);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScale",
                "render scale %{public}.0f%% applied: contentsScale %{public}.2f", renderScalePercent, current);
        }
    }
    updateLayer(window, true);
    updateLayer(view, true);
    // A guest tap may have mutated SwiftUI state through a control callback.
    // Drag the changed host view and its SwiftUI children through layout once,
    // otherwise the layer snapshot replays the pre-tap display list.
    const bool postInput = session.guestTapCompleted.exchange(false, std::memory_order_acq_rel);
    if (postInput && controller) {
        const auto relayout = [&](void *target) {
            if (!target) return 0;
            callObject(target, "setNeedsLayout");
            callObject(target, "setNeedsDisplay");
            return 1;
        };
        const int rootTouched = relayout(view);
        void *children = callObject(controller, "childViewControllers");
        const auto childCount = children ? callCount(children, "count") : 0;
        int childTouched = 0;
        for (unsigned long index = 0; index < childCount; ++index) {
            void *child = callObjects(children, "objectAtIndexedSubscript:", reinterpret_cast<void *>(index));
            childTouched += relayout(child ? callObject(child, "view") : nullptr);
        }
        updateLayer(window, true);
        updateLayer(view, true);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Post-tap layout guest=%{public}llu root=%{public}d children=%{public}d/%{public}lu",
            (unsigned long long)session.logicalPid, rootTouched, childTouched, childCount);
    }
    prep.finish();
    // ---- CG-direct fast path (opt-in: HM_CA_CG_DIRECT=1) -------------
    // Rasterizes the whole layer tree once into a CGBitmapContext instead
    // of walking per-layer, letting CARenderer encode the tree, reading the
    // GPU target back and flushing a CATransaction. That chain measured
    // 45-80 (carender) + 25-30 (getBytes) + 18-39ms (flush) per frame on
    // the guest main thread. CoreGraphics produces the pixels directly.
    // Default OFF: enabling this path on the toggle guest ended in
    // "dyld-returned-unexpectedly" at first frame (renderInContext without
    // a CA transaction context unsettles the guest). Kept for future work
    // behind an explicit opt-in so the shipping path stays the verified
    // CARenderer route.
    static const bool cgDirect = [] {
        const char *flag = getenv("HM_CA_CG_DIRECT");
        return flag && flag[0] == '1';
    }();
    if (cgDirect && !postInput) {
        auto &raster = session.renderer->backingRaster;
        if (!raster.attempted) {
            raster.attempted = true;
            using Dlsym = void *(*)(void *, const char *);
            const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
            if (dlsym) {
                const auto symbol = [&](const char *name) {
                    return dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), name);
                };
                raster.createColorSpace = reinterpret_cast<decltype(raster.createColorSpace)>(symbol("CGColorSpaceCreateDeviceRGB"));
                raster.createContext = reinterpret_cast<decltype(raster.createContext)>(symbol("CGBitmapContextCreate"));
                raster.data = reinterpret_cast<decltype(raster.data)>(symbol("CGBitmapContextGetData"));
                raster.scale = reinterpret_cast<decltype(raster.scale)>(symbol("CGContextScaleCTM"));
                raster.save = reinterpret_cast<decltype(raster.save)>(symbol("CGContextSaveGState"));
                raster.restore = reinterpret_cast<decltype(raster.restore)>(symbol("CGContextRestoreGState"));
                raster.ready = raster.createColorSpace && raster.createContext && raster.data &&
                    raster.scale && raster.save && raster.restore;
                if (!raster.colorSpace) raster.colorSpace = raster.createColorSpace();
            }
        }
        // Per-session: a shared CGContext had two guests drawing into one
        // bitmap, which is exactly the kind of cross-session collision that
        // faulted the second guest.
        auto &cache = CacheFor(session);
        void *&directContext = cache.directContext;
        size_t &directWidth = cache.directWidth;
        size_t &directHeight = cache.directHeight;
        if (raster.ready && raster.colorSpace) {
            if (!directContext || directWidth != width || directHeight != height) {
                if (directContext) raster.release(directContext);
                directContext = raster.createContext(nullptr, width, height, 8, width * 4,
                    raster.colorSpace, 0x2001);
                directWidth = width; directHeight = height;
            }
            const auto cgStart = std::chrono::steady_clock::now();
            bool cgOk = false;
            if (directContext) {
                raster.save(directContext);
                raster.scale(directContext, width / logicalWidth, height / logicalHeight);
                const auto layerStart = std::chrono::steady_clock::now();
                cgOk = callObjects(layer, "renderInContext:", directContext) != nullptr;
                const auto layerDone = std::chrono::steady_clock::now();
                raster.restore(directContext);
                const size_t size = static_cast<size_t>(width) * height * 4;
                session.sceneFramePixels.resize(size);
                auto *data = static_cast<uint8_t *>(raster.data(directContext));
                if (cgOk && data) {
                    std::memcpy(session.sceneFramePixels.data(), data, size);
                    cgOk = hm_rgba_to_bgra_bottom_up(session.sceneFramePixels.data(), size,
                        width, height, width * 4);
                } else {
                    cgOk = false;
                }
                if (cgOk) {
                    const auto presented = hm_harmony_surface_present_layer_snapshot(
                        session.sceneFramePixels.data(), size, width, height, width * 4);
                    const auto cgDone = std::chrono::steady_clock::now();
                    using Ms = std::chrono::duration<double, std::milli>;
                    const auto paints = session.scenePaints.load(std::memory_order_relaxed) + 1;
                    static unsigned cgLogs = 0;
                    if (cgLogs < 12 || (paints & 0xF) == 2) {
                        ++cgLogs;
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                            "CG direct guest=%{public}llu paint=%{public}llu renderInContext=%{public}.1fms total=%{public}.1fms success=%{public}d",
                            (unsigned long long)session.logicalPid, (unsigned long long)paints,
                            Ms(layerDone - layerStart).count(), Ms(cgDone - cgStart).count(),
                            presented.success ? 1 : 0);
                    }
                    if (presented.success) {
                        session.scenePaints.fetch_add(1, std::memory_order_relaxed);
                        return true;
                    }
                }
            }
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                "CG direct path failed guest=%{public}llu; falling back to CARenderer",
                (unsigned long long)session.logicalPid);
        }
    }
    // ---- end CG-direct fast path ------------------------------------

    // Walk skip: when the previous pass found nothing dirty and nothing
    // has requested a repaint since (no tap in flight, no post-tap
    // countdown, no geometry change, no external frame request), the layer
    // tree cannot have changed on its own — skip the 20-34ms walk too.
    static const bool walkSkipDisabled = [] {
        const char *flag = getenv("HM_CA_NO_WALK_SKIP");
        return flag && flag[0] == '1';
    }();
    if (!walkSkipDisabled && !postInput && !session.sceneUpdatePaintCountdown &&
            !session.sceneNeedsFrame.load(std::memory_order_acquire) &&
            !session.guestSurfaceGeometryChanged.load(std::memory_order_acquire) &&
            !session.sceneLastWalkHadDirty.load(std::memory_order_acquire) &&
            session.scenePaints.load(std::memory_order_relaxed) > 0) {
        session.sceneWalkSkips.fetch_add(1, std::memory_order_relaxed);
        {
            static std::atomic<unsigned> skipLogs {0};
            if (skipLogs.fetch_add(1, std::memory_order_relaxed) < 6)
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosRefresh",
                    "walk skip: postInput=%{public}d countdown=%{public}u needsFrame=%{public}d geom=%{public}d lastDirty=%{public}d",
                    int(postInput), unsigned(session.sceneUpdatePaintCountdown),
                    int(session.sceneNeedsFrame.load(std::memory_order_acquire)),
                    int(session.guestSurfaceGeometryChanged.load(std::memory_order_acquire)),
                    int(session.sceneLastWalkHadDirty.load(std::memory_order_acquire)));
        }
        return true;
    }
    RenderPerformancePhase walk("walk");
    bool backingReady = true;
    const auto paintStageStart = std::chrono::steady_clock::now();
    // Dirty-rect collection: physical-pixel rects of layers that moved or
    // re-rasterized this paint. The renderer limits both the CARenderer
    // update rects and the GPU readback to them; untouched output bytes
    // keep the previous frame. Empty set = nothing changed = skip paint.
    std::vector<std::array<uint32_t, 4>> dirtyRects;
    // Per-session: these were process-wide and keyed on layer pointers, so two
    // guests shared one map of per-layer records.
    auto &cache = CacheFor(session);
    std::mutex &frameDiffMutex = cache.mutex;
    auto &lastWindowFrames = cache.lastWindowFrames;
    const uint64_t thisGeneration = ++cache.frameGeneration;
    // One Rust walk per session. It was a process-wide static, which mixed the
    // two guests' layer trees because they share an address space: guest B
    // faulted within a minute of starting whenever A was also running.
    if (!session.walkHandle) session.walkHandle = hm_walk_create(4);
    WalkHandle *const walkHandle = static_cast<WalkHandle *>(session.walkHandle);
    hm_walk_begin(walkHandle);
    const auto markDirty = [&](float wx, float wy, float w, float h) {
        if (w <= 0 || h <= 0) return;
        const uint32_t x0 = static_cast<uint32_t>(std::max(0.0, std::floor(wx * scale) - 4));
        const uint32_t y0 = static_cast<uint32_t>(std::max(0.0, std::floor(wy * scale) - 4));
        const uint32_t x1 = static_cast<uint32_t>(std::min(static_cast<double>(width), std::ceil((wx + w) * scale) + 4));
        const uint32_t y1 = static_cast<uint32_t>(std::min(static_cast<double>(height), std::ceil((wy + h) * scale) + 4));
        if (x1 <= x0 || y1 <= y0) return;
        dirtyRects.push_back({x0, y0, x1 - x0, y1 - y0});
    };
    const auto displayTree = [&](auto &self, void *current, float ox, float oy) -> void {
        if (!current || !backingReady) return;
        // Liquid Glass opt-out (host Settings tab, default OFF). QuartzCore
        // only builds the multi-pass backdrop/displacement/blur chain for
        // layers carrying filter arrays, so strip them before rendering.
        // Check-before-set: writing nil when already nil would dirty the
        // layer tree every frame and cause an update storm.
        if (!hm_liquidGlassEnabled.load(std::memory_order_relaxed) &&
                !session.designCompatActive.load(std::memory_order_relaxed)) {
            static const struct { const char *get; const char *set; } glassProps[] = {
                {"filters", "setFilters:"},
                {"backgroundFilters", "setBackgroundFilters:"},
                {"compositingFilter", "setCompositingFilter:"},
            };
            for (const auto &prop : glassProps) {
                if (callObject(current, prop.get))
                    callObjects(current, prop.set, nullptr);
            }
            // The lens view composites the glass thumb. With its filters
            // stripped the backdrop shows whatever the facade sampled — on
            // the toggle that is a solid-blue block (the state indicator
            // behind it), not the thumb. Hiding the lens subtree lets the
            // UISwitch sprite strip below provide the full flat appearance.
            void *delegate = callObject(current, "delegate");
            if (delegate) {
                const char *delegateClass = getClassName(getObjectClass(delegate));
                if (delegateClass && std::strcmp(delegateClass, "_UILiquidLensView") == 0 &&
                        callCount(current, "isHidden") == 0) {
                    callObjects(current, "setHidden:", reinterpret_cast<void *>(1));
                }
            }
        }
        // delegate/text are only used by the rate-limited text audit below;
        // reading them unconditionally cost 2-3 objc round trips per layer
        // per frame (~0.2ms each) for a 16-shot diagnostic.
        const bool auditThisLayer = session.sceneLayerAudits.load(std::memory_order_relaxed) < 16;
        void *delegate = auditThisLayer ? callObject(current, "delegate") : nullptr;
        void *text = (auditThisLayer && delegate && lookup(delegate, "text"))
            ? callObject(delegate, "text") : nullptr;
        using NeedsDisplay = bool (*)(void *, void *);
        // needsDisplay costs about 254us, six times a plain property read,
        // because the guest computes whether the layer, or something below it,
        // needs redrawing. A layer that was clean last frame and whose backing
        // store is unchanged is clean again unless the guest touched it, so the
        // answer can be cached per layer for a short window. A dirty result is
        // never cached, so a real change still repaints immediately.
        static const unsigned ndCacheFrames = [] {
            FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-no-nd-cache", "r");
            if (!file) return 4u;
            int value = 1; const bool parsed = std::fscanf(file, "%d", &value) == 1;
            std::fclose(file); return (parsed ? value == 1 : true) ? 0u : 4u;
        }();
        const auto needs = reinterpret_cast<NeedsDisplay>(lookup(current, "needsDisplay"));
        // Whether to ask the guest at all is the Rust walk's decision: it owns
        // the cache, the window and the never-cache-a-dirty-answer rule.
        const auto layerKey = reinterpret_cast<size_t>(current);
        bool dirty = false;
        if (hm_walk_needs_query(walkHandle, layerKey)) {
            dirty = needs && needs(current, selector("needsDisplay"));
            hm_walk_set_needs(walkHandle, layerKey, dirty ? 1 : 0);
        }
        // This path must agree with walk_facts: a CABackingStore's rows arrive the
        // opposite way round and only the rasterising path reflects them, so it has
        // to be treated as dirty here too. Without this the two traversals render
        // differently, and switching to the C++ one would bring the mirrored text
        // back - which is exactly how this was missed before.
        if (!dirty) {
            void *contentsNow = callObject(current, "contents");
            if (contentsNow) {
                const char *name = getClassName(getObjectClass(contentsNow));
                if (name && !std::strcmp(name, "CABackingStore")) dirty = true;
            }
        }

        // Read the per-layer facts ONCE and hand them to the rasterizer:
        // each of these objc round trips costs ~0.2ms through the AOT
        // trampoline, and the walk used to read them 2-3 times per layer.
        LayerFacts facts;
        facts.contents = callObject(current, "contents");
        facts.dirty = dirty;
        using FactRect = hm::graphics::CGRect (*)(void *, void *);
        using FactScale = double (*)(void *, void *);
        if (const auto boundsMethod = reinterpret_cast<FactRect>(lookup(current, "bounds"))) {
            facts.bounds = boundsMethod(current, selector("bounds"));
            facts.boundsValid = true;
        }
        if (const auto scaleMethod = reinterpret_cast<FactScale>(lookup(current, "contentsScale"))) {
            facts.scale = scaleMethod(current, selector("contentsScale"));
            facts.scaleValid = true;
        }
        // layoutIfNeeded costs about 6us per layer and does nothing for a
        // clean one, but the walk calls it on all 1042 of them: 6.4ms of the
        // 23.5ms walk. Only a layer the guest marked dirty can have pending
        // layout, so the rest can be skipped. Off by default so the change can
        // be A/B'd with the same build.
        static const bool layoutAllLayers = [] {
            FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-layout-all", "r");
            if (!file) return false;
            int value = 0; const bool parsed = std::fscanf(file, "%d", &value) == 1;
            std::fclose(file); return parsed ? value == 1 : false;
        }();
        if (performance.frame.mode != RenderPerformanceMode::skipLayerLayout &&
                (layoutAllLayers || dirty))
            updateLayer(current, true);
        // displayIfNeeded redraws backing stores; the deferred renderer reads
        // the committed tree, so skip it here and let the encode see the same
        // content. Layout (geometry) stays.
        static const bool skipDisplayDeferred = [] {
            FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-skip-display", "r");
            if (!file) return true;
            int value = 1; const bool parsed = std::fscanf(file, "%d", &value) == 1;
            std::fclose(file); return parsed ? value == 1 : true;
        }();
        if (!skipDisplayDeferred &&
                performance.frame.mode != RenderPerformanceMode::skipLayerDisplay)
            updateLayer(current, false);
        if (text && session.sceneLayerAudits.fetch_add(1, std::memory_order_relaxed) < 16) {
            using Dlsym = void *(*)(void *, const char *);
            const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
            const auto symbol = [&](const char *name) { return dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), name); };
            const auto typeID = reinterpret_cast<uint64_t (*)(void *)>(symbol("CFGetTypeID"));
            const auto describe = reinterpret_cast<void *(*)(uint64_t)>(symbol("CFCopyTypeIDDescription"));
            const auto release = reinterpret_cast<void (*)(void *)>(symbol("CFRelease"));
            // The facts above already read contents; a second round trip per
            // audited layer buys nothing.
            void *contents = facts.contents;
            void *description = contents && typeID && describe ? describe(typeID(contents)) : nullptr;
            const char *kind = description ? reinterpret_cast<const char *>(callObject(description, "UTF8String")) : "nil";
            const char *value = reinterpret_cast<const char *>(callObject(text, "UTF8String"));
            // The extra facts separate a label that renders the right way up
            // from one that comes out mirrored: both carry a CABackingStore, so
            // the difference has to be in how the layer is configured rather than
            // in the content type. Reading them here costs nothing extra once a
            // frame is being audited.
            const auto readDouble = [&](const char *sel) -> double {
                using Fn = double (*)(void *, void *);
                const auto fn = reinterpret_cast<Fn>(lookup(current, sel));
                return fn ? fn(current, selector(sel)) : -1.0;
            };
            const auto readBool = [&](const char *sel) -> int {
                using Fn = bool (*)(void *, void *);
                const auto fn = reinterpret_cast<Fn>(lookup(current, sel));
                return fn && fn(current, selector(sel)) ? 1 : 0;
            };
            const double fl = readDouble("contentsFormat");
            const double cs = readDouble("contentsScale");
            const auto *gravity = reinterpret_cast<const char *>(callObject(
                callObject(current, "contentsGravity"), "UTF8String"));
            const int flipped = readBool("contentsAreFlipped");
            const int geo = readBool("geometryFlipped");
            const int opaque = readBool("isOpaque");
            // Which UIKit class owns the layer is the other candidate: a label
            // drawn by UIKit and a label drawn by SwiftUI reach the renderer by
            // different routes, and one of them comes out mirrored.
            void *delegate = callObject(current, "delegate");
            const char *owner = delegate
                ? getClassName(getObjectClass(delegate)) : "nil";
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosLayerAudit",
                "guest=%{public}llu owner=%{public}s contents=%{public}s text=%{public}.40s contentsFormat=%{public}.0f contentsScale=%{public}.2f gravity=%{public}s contentsAreFlipped=%{public}d geometryFlipped=%{public}d opaque=%{public}d",
                (unsigned long long)session.logicalPid, owner ? owner : "nil", kind ? kind : "unknown",
                value ? value : "nil", fl, cs, gravity ? gravity : "nil", flipped, geo, opaque);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Layer text audit guest=%{public}llu dirtyBefore=%{public}d dirtyAfter=%{public}d contents=%{public}s text=%{public}.160s",
                (unsigned long long)session.logicalPid, dirty ? 1 : 0,
                needs && needs(current, selector("needsDisplay")) ? 1 : 0, kind ? kind : "unknown", value ? value : "nil");
            if (description && release) release(description);
        }
        void *children = callObject(current, "sublayers");
        const auto count = children ? callCount(children, "count") : 0;
        // Window-space frame of this layer (parent origin + frame origin)
        // and a movement diff: a layer whose window frame changed dirties
        // its old and new area even when its backing store is unchanged
        // (the switch sprite strip slides by frame origin alone).
        using GetRect = hm::graphics::CGRect (*)(void *, void *);
        float wx = ox, wy = oy, ww = 0, wh = 0;
        bool haveFrame = false;
        if (const auto frameMethod = reinterpret_cast<GetRect>(lookup(current, "frame"))) {
            const auto f = frameMethod(current, selector("frame"));
            wx = ox + f.origin.x; wy = oy + f.origin.y;
            ww = f.size.width; wh = f.size.height;
            haveFrame = std::isfinite(wx) && std::isfinite(wy) && ww > 0 && wh > 0;
        }
        // The ON-screen rect comes from the presentation layer: during a
        // UIKit animation the model frame stays put while the presentation
        // moves, and the update rect must follow the pixels.
        float px = wx, py = wy, pw = ww, ph = wh;
        bool havePresentation = haveFrame;
        static const bool presentationAlways = [] {
            const char *flag = getenv("HM_CA_ALWAYS_PRESENTATION");
            return flag && flag[0] == '1';
        }();
        static const unsigned bootstrapFrames = [] {
            // Default 0: asking a layer for its presentationLayer makes
            // CoreAnimation build the presentation copy, which costs about
            // 0.94ms for the layers that carry one. Bootstrapping did that on
            // nine layers per frame and measured 8.5ms of a 32ms walk; with it
            // off the walk is 23.2ms and every functional check still passes.
            FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-bootstrap-frames", "r");
            if (!file) return 0u;
            unsigned value = 0; const bool parsed = std::fscanf(file, "%u", &value) == 1;
            std::fclose(file); return parsed ? value : 0u;
        }();
        // Both places that arm the countdown (scene_events.cpp dispatch and
        // scene_render.cpp) set it to 12; keep this in step with them.
        const auto countdown = session.sceneUpdatePaintCountdown;
        const unsigned totalCountdown = 12;
        const bool bootstrapping = countdown != 0 && (totalCountdown - countdown) < bootstrapFrames;
        bool wereMoving = false;
        if (!presentationAlways && !bootstrapping) {
            std::lock_guard<std::mutex> lock(frameDiffMutex);
            const auto previousRecord = lastWindowFrames.find(current);
            wereMoving = previousRecord != lastWindowFrames.end() && previousRecord->second.moving;
        }
        const bool queryPresentation = presentationAlways || bootstrapping || dirty || wereMoving;
        bool frameDiffersFromModel = false;
        if (queryPresentation)
        if (const auto presentation = callObject(current, "presentationLayer")) {
            if (const auto pFrameMethod = reinterpret_cast<GetRect>(lookup(presentation, "frame"))) {
                const auto pf = pFrameMethod(presentation, selector("frame"));
                const float cx = ox + pf.origin.x, cy = oy + pf.origin.y;
                if (std::isfinite(cx) && std::isfinite(cy) && pf.size.width > 0 && pf.size.height > 0) {
                    frameDiffersFromModel = std::abs(cx - wx) > 0.5f || std::abs(cy - wy) > 0.5f ||
                        std::abs(pf.size.width - ww) > 0.5f || std::abs(pf.size.height - wh) > 0.5f;
                    px = cx; py = cy; pw = pf.size.width; ph = pf.size.height;
                }
            }
        } else {
            havePresentation = false;
        }
        bool moved = false, appeared = false;
        std::array<float, 4> previous {px, py, pw, ph};
        const bool trackable = haveFrame || havePresentation;
        if (trackable) {
            std::array<float, 4> key {px, py, pw, ph};
            {
                std::lock_guard<std::mutex> lock(frameDiffMutex);
                const auto it = lastWindowFrames.find(current);
                if (it != lastWindowFrames.end()) {
                    moved = std::abs(it->second.rect[0] - px) > 0.5f ||
                        std::abs(it->second.rect[1] - py) > 0.5f ||
                        std::abs(it->second.rect[2] - pw) > 0.5f ||
                        std::abs(it->second.rect[3] - ph) > 0.5f;
                    previous = it->second.rect;
                    it->second = {key, thisGeneration, frameDiffersFromModel};
                } else {
                    if (lastWindowFrames.size() > 512) lastWindowFrames.clear();
                    lastWindowFrames.emplace(current, RenderCache::FrameRecord {key, thisGeneration, frameDiffersFromModel});
                    // A layer seen for the first time (SwiftUI inserted it,
                    // e.g. the tap that grows the tree 16 -> 32 layers) must
                    // repaint its area; without this the region render was
                    // bypassed for the whole transition.
                    appeared = true;
                }
            }
        }
        session.walkVisited.fetch_add(1, std::memory_order_relaxed);
        if (havePresentation) session.walkPresentation.fetch_add(1, std::memory_order_relaxed);
        bool didRasterize = false;
        if (!PrepareGuestImageLayer(*this, current) ||
                !RasterizeBackingStore(*this, current, count != 0, &didRasterize, wx, wy, &facts)) {
            backingReady = false; return;
        }
        if (didRasterize) session.walkRasterized.fetch_add(1, std::memory_order_relaxed);
        if (moved) {
            // Both the previous and the new on-screen area must repaint:
            // CA fills the update rects with current content, and the old
            // thumb position in the retained buffer would keep stale pixels
            // otherwise.
            session.walkMoved.fetch_add(1, std::memory_order_relaxed);
            markDirty(previous[0], previous[1], previous[2], previous[3]);
            markDirty(px, py, pw, ph);
        } else if ((appeared && trackable) || didRasterize) {
            markDirty(px, py, pw, ph);
        }
        for (unsigned long index = 0; index < count; ++index)
            self(self, callObjects(children, "objectAtIndexedSubscript:", reinterpret_cast<void *>(index)), wx, wy);
    };
    // Rust traversal, on by default. The C++ one stays as the fallback while
    // the two are compared: harmonios-no-rust-walk=1 selects it.
    static const bool rustWalk = [] {
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-no-rust-walk", "r");
        if (!file) return true;
        int value = 1; const bool parsed = std::fscanf(file, "%d", &value) == 1;
        std::fclose(file); return !(parsed ? value == 1 : true);
    }();
    if (rustWalk) {
        static const WalkApiTable api {
            &walk_facts, &walk_child, &walk_layout, &walk_rasterize };
        WalkContext context { this, &session,
            static_cast<uint64_t>(paintStageStart.time_since_epoch().count()), true };
        uint32_t rects[16] {};
        WalkOutcomeTable outcome {};
        const int produced = hm_walk_run(walkHandle, &api, &context, layer, rects, &outcome);
        if (produced == -2 || !context.backingReady) return false;
        if (produced < 0) {
            // -1 means more rectangles than the array holds: the walk saw more
            // changes than it could report. Drawing nothing because the list was
            // truncated would leave those changes on screen never updated, so the
            // whole frame is repainted instead.
            dirtyRects.push_back({0, 0, width, height});
        } else {
            for (int i = 0; i < produced; ++i)
                dirtyRects.push_back({rects[i * 4], rects[i * 4 + 1], rects[i * 4 + 2], rects[i * 4 + 3]});
        }
        session.walkVisited.fetch_add(static_cast<uint32_t>(outcome.visited), std::memory_order_relaxed);
        if (outcome.moved) session.walkMoved.fetch_add(static_cast<uint32_t>(outcome.moved), std::memory_order_relaxed);
    } else {
        displayTree(displayTree, layer, 0, 0);
        if (!backingReady) return false;
    }
    {
        // Layers that disappeared this pass (SwiftUI tore them down) leave
        // their pixels behind in the retained buffer, so repaint the area
        // they used to cover before dropping the record.
        std::lock_guard<std::mutex> lock(frameDiffMutex);
        for (auto it = lastWindowFrames.begin(); it != lastWindowFrames.end();) {
            if (it->second.generation == thisGeneration) { ++it; continue; }
            markDirty(it->second.rect[0], it->second.rect[1], it->second.rect[2], it->second.rect[3]);
            it = lastWindowFrames.erase(it);
        }
    }
    const auto walkDone = std::chrono::steady_clock::now();

    {
        using Ms = std::chrono::duration<double, std::milli>;
        session.walkMicroseconds.fetch_add(uint64_t(Ms(walkDone - paintStageStart).count() * 1000.0),
            std::memory_order_relaxed);
        session.walkPaintCount.fetch_add(1, std::memory_order_relaxed);
        session.walkLayersTotal.fetch_add(session.walkVisited.load(std::memory_order_relaxed),
            std::memory_order_relaxed);
    }
    walk.finish();

    // Idle skip: when the walk found no changed layer (frame diff, rasterize
    // or dirty rect) and the surface already holds a frame, the entire
    // flush/render/readback/present sequence would reproduce the identical
    // image at ~140ms per pass. Skip it. A tap in flight (postInput) or an
    // active post-tap countdown always paints, and any real UI change makes
    // the walk produce a dirty rect, so this cannot freeze live content.
    static const bool skipIdleDisabled = [] {
        const char *flag = getenv("HM_CA_NO_IDLE_SKIP");
        return flag && flag[0] == '1';
    }();
    // Countdown convergence: the post-tap countdown (60 updates) keeps
    // painting to cover the shortest possible transition. A SwiftUI toggle
    // settles in 2-3 updates, after which every forced paint is a full
    // ~75-190ms pass reproducing an identical image (measured: paint 4-6).
    // After two consecutive dirty-free passes the transition is over, so
    // end the countdown early and let the idle skip take over.
    // Eight dirty-free passes: the switch thumb settles against the
    // published animation, and cutting too early froze it at the previous
    // position (four passes gave about 6-7 of 10 correct once publish-all
    // was in; eight gives 10/10 on two cold starts). Override with
    // harmonios-cut-streak for experiments.
    static const unsigned cutStreak = [] {
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-cut-streak", "r");
        if (!file) return 8u;
        unsigned value = 8; const bool parsed = std::fscanf(file, "%u", &value) == 1;
        std::fclose(file); return parsed ? value : 8u;
    }();
    if (!postInput && dirtyRects.empty()) {
        const auto idleStreak = session.sceneIdleDirtyStreak.fetch_add(1, std::memory_order_relaxed) + 1;
        if (idleStreak >= cutStreak && session.sceneUpdatePaintCountdown) {
            session.sceneUpdatePaintCountdown = 0;
            session.sceneCountdownCutEarly.fetch_add(1, std::memory_order_relaxed);
        }
    } else {
        session.sceneIdleDirtyStreak.store(0, std::memory_order_relaxed);
    }
    if (!skipIdleDisabled && !postInput && !session.sceneUpdatePaintCountdown &&
            !session.guestSurfaceGeometryChanged.load(std::memory_order_acquire) &&
            dirtyRects.empty() && session.scenePaints.load(std::memory_order_relaxed) > 0 &&
            session.sceneFramePixels.size() == static_cast<size_t>(width) * height * 4) {
        session.sceneIdleSkips.fetch_add(1, std::memory_order_relaxed);
        session.sceneLastWalkHadDirty.store(false, std::memory_order_release);
        return true;
    }
    // CATransaction flush commits the dirty layer tree to the render
    // server (18-39ms on the guest main thread). Measured with the switch
    // ON: flush dropped to 0.0ms but CARenderer's own beginFrame absorbed
    // the work (render 170-1000ms), so the cost merely moved. Flush must
    // stay; the opt-in is kept only to re-check on other fixtures.
    static const bool asyncReadback = [] {
        const char *flag = getenv("HM_CA_SYNC_READBACK");
        return !(flag && flag[0] == '1');
    }();
    static const unsigned inFlightCap = [] {
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-inflight", "r");
        if (!file) return 2u;
        unsigned value = 2; const bool parsed = std::fscanf(file, "%u", &value) == 1;
        std::fclose(file); return parsed && value >= 1 ? value : 2u;
    }();
    static const bool skipFlush = [] {
        const char *flag = getenv("HM_CA_SKIP_FLUSH");
        return flag && flag[0] == '1';
    }();
    // In deferred mode the worker renders the retained layer directly, so
    // the transaction commit is not what feeds it; skip the flush there and
    // see whether beginFrame absorbs the cost as before.
    static const bool skipFlushDeferred = [] {
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-skip-flush-deferred", "r");
        if (!file) return true;
        int value = 1; const bool parsed = std::fscanf(file, "%d", &value) == 1;
        std::fclose(file); return parsed ? value == 1 : true;
    }();
    if (!skipFlush && !(skipFlushDeferred && asyncReadback &&
            session.presentSlot.inFlight.load(std::memory_order_acquire) < inFlightCap)) {
        RenderPerformancePhase flush("flush");
        callObject(getClass("CATransaction"), "flush");
    }
    const auto flushDone = std::chrono::steady_clock::now();
    const auto priorPaints = session.scenePaints.load(std::memory_order_relaxed);
    // Diagnostics must be explicitly enabled: scenePainting is true during
    // normal refresh and cannot be used as a signal to run this tree walk.
    static const bool auditSwitch = [] {
        const char *flag = std::getenv("HM_CA_SWITCH_AUDIT");
        return flag && flag[0] == '1';
    }();
    if (auditSwitch && (!priorPaints || (postInput && priorPaints % 16 == 1))) {
        AuditSwitchLayers(*this, layer, priorPaints + 1);
    }
    const size_t size = static_cast<size_t>(width) * height * 4;
    session.sceneFramePixels.resize(size);
    char error[512] {};

    // Dirty-region decision: merge the collected rects, cap the count,
    // and fall back to a full frame when the union is most of the screen
    // or no previous full frame exists to compose onto.
    const bool havePreviousFrame = session.scenePaints.load(std::memory_order_relaxed) > 0 &&
        session.sceneFramePixels.size() == size;
    static const bool forceFullReadback = [] {
        const char *flag = getenv("HM_CA_FULL_READBACK");
        return flag && flag[0] == '1';
    }();
    std::vector<uint32_t> regions;
    if (havePreviousFrame && !forceFullReadback) {
        // Merge overlapping rects and keep the union bounded.
        std::sort(dirtyRects.begin(), dirtyRects.end());
        std::vector<std::array<uint32_t, 4>> merged;
        for (const auto &r : dirtyRects) {
            bool absorbed = false;
            for (auto &m : merged) {
                const int64_t mx0 = m[0], my0 = m[1], mx1 = m[0] + m[2], my1 = m[1] + m[3];
                const int64_t rx0 = r[0], ry0 = r[1], rx1 = r[0] + r[2], ry1 = r[1] + r[3];
                if (rx0 < mx1 + 8 && ry0 < my1 + 8 && mx0 < rx1 + 8 && my0 < ry1 + 8) {
                    const uint32_t nx0 = std::min(m[0], r[0]), ny0 = std::min(m[1], r[1]);
                    const uint32_t nx1 = std::max(mx1, rx1), ny1 = std::max(my1, ry1);
                    m = {nx0, ny0, nx1 - nx0, ny1 - ny0};
                    absorbed = true;
                    break;
                }
            }
            if (!absorbed) merged.push_back(r);
            if (merged.size() > 4) break;
        }
        uint64_t dirtyArea = 0;
        for (const auto &m : merged) dirtyArea += static_cast<uint64_t>(m[2]) * m[3];
        session.dirtyRectsCollected.store(static_cast<uint32_t>(dirtyRects.size()), std::memory_order_relaxed);
        session.dirtyRectsMerged.store(static_cast<uint32_t>(merged.size()), std::memory_order_relaxed);
        session.dirtyAreaPixels.store(dirtyArea, std::memory_order_relaxed);
        const bool areaOk = dirtyArea * 2 < static_cast<uint64_t>(width) * height;
        session.dirtyVerdict.store(!merged.empty() && merged.size() <= 4 && areaOk ? 2 :
            (!merged.empty() && !areaOk ? 1 : 0), std::memory_order_relaxed);
        if (!merged.empty() && merged.size() <= 4 && areaOk) {
            for (const auto &m : merged) regions.insert(regions.end(), m.begin(), m.end());
        }
        session.sceneLastWalkHadDirty.store(!dirtyRects.empty(), std::memory_order_release);
    }
    const bool regionRender = !regions.empty();
    const auto regionsStart = std::chrono::steady_clock::now();
    // Async render: when the worker is idle, hand it the retained root
    // layer and let it run beginFrame/render/endFrame under a
    // CATransaction lock, then readback and present. The guest main thread
    // keeps only walk + flush (33-63ms), so its cadence is no longer bound
    // by carender or readback.
    // Default OFF: rendering on the worker while holding CATransaction lock
    // blocks the guest main thread's own CA calls (layoutIfNeeded, event
    // dispatch), so touches stopped being delivered (sceneEventPosted=0).
    // The lock is global, so this design cannot overlap with the main
    // thread's CA use; kept as opt-in for future work with a different
    // synchronisation scheme.
    static const bool asyncRender = [] {
        const char *flag = getenv("HM_CA_ASYNC_RENDER");
        return flag && flag[0] == '1';
    }();
    if (asyncRender && !session.presentSlot.textureBusy.exchange(true, std::memory_order_acq_rel)) {
        if (SubmitRenderJob(session, layer, width, height, logicalWidth, logicalHeight)) {
            using Ms = std::chrono::duration<double, std::milli>;
            const auto paints = session.scenePaints.fetch_add(1, std::memory_order_relaxed) + 1;
            static unsigned asyncRenderLogs = 0;
            if (asyncRenderLogs < 12 || (paints & 0xF) == 2) {
                ++asyncRenderLogs;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                    "Paint stages guest=%{public}llu paint=%{public}llu walk=%{public}.1fms flush=%{public}.1fms render=async regions=%{public}zu present=async success=1",
                    (unsigned long long)session.logicalPid, (unsigned long long)paints,
                    Ms(walkDone - paintStageStart).count(),
                    Ms(flushDone - walkDone).count(), regions.size() / 4);
                session.walkVisited.store(0, std::memory_order_relaxed);
                session.walkPresentation.store(0, std::memory_order_relaxed);
                session.walkMoved.store(0, std::memory_order_relaxed);
                session.walkRasterized.store(0, std::memory_order_relaxed);
                session.dirtyRectsCollected.store(0, std::memory_order_relaxed);
                session.dirtyRectsMerged.store(0, std::memory_order_relaxed);
                session.dirtyAreaPixels.store(0, std::memory_order_relaxed);
            }
            session.sceneLastWalkHadDirty.store(!dirtyRects.empty(), std::memory_order_release);
            return true;
        }
        session.presentSlot.textureBusy.store(false, std::memory_order_release);
    }
    // Deferred readback: when the presenter worker is idle, render without
    // copying pixels out and let the worker do getBytes + present. This
    // takes the 25-30ms synchronous readback off the guest main thread.
    // Two concurrent targets: hand frame N's texture to the worker while
    // frame N+1 renders into the second CARenderer target. inFlight caps
    // the pipeline at two so a slow readback cannot back up the main
    // thread behind three frames of stale animation.
    if (asyncReadback && session.presentSlot.inFlight.load(std::memory_order_acquire) < inFlightCap &&
            !session.presentSlot.textureBusy.exchange(true, std::memory_order_acq_rel)) {
        session.presentSlot.inFlight.fetch_add(1, std::memory_order_acq_rel);
        void *renderedTexture = nullptr;
        const int deferredResult = hm_ca_renderer_render_layer_deferred(layer, nullptr, width, height,
            logicalWidth, logicalHeight, error, sizeof(error), &renderedTexture);
        if (deferredResult == 0 && renderedTexture &&
                SubmitTextureToPresenter(session, renderedTexture, width, height)) {
            const auto renderDoneDeferred = std::chrono::steady_clock::now();
            using Ms = std::chrono::duration<double, std::milli>;
            const auto paints = session.scenePaints.fetch_add(1, std::memory_order_relaxed) + 1;
            static unsigned deferredLogs = 0;
            if (deferredLogs < 12 || (paints & 0xF) == 2) {
                ++deferredLogs;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                    "Paint stages guest=%{public}llu paint=%{public}llu walk=%{public}.1fms flush=%{public}.1fms render=%{public}.1fms regions=%{public}zu present=async success=1",
                    (unsigned long long)session.logicalPid, (unsigned long long)paints,
                    Ms(walkDone - paintStageStart).count(),
                    Ms(flushDone - walkDone).count(),
                    Ms(renderDoneDeferred - flushDone).count(), regions.size() / 4);
                session.walkVisited.store(0, std::memory_order_relaxed);
                session.walkPresentation.store(0, std::memory_order_relaxed);
                session.walkMoved.store(0, std::memory_order_relaxed);
                session.walkRasterized.store(0, std::memory_order_relaxed);
                session.dirtyRectsCollected.store(0, std::memory_order_relaxed);
                session.dirtyRectsMerged.store(0, std::memory_order_relaxed);
                session.dirtyAreaPixels.store(0, std::memory_order_relaxed);
            }
            return true;
        }
        // Deferred path failed: release the guard and fall through to the
        // synchronous render below.
        if (renderedTexture) hm_ca_renderer_release_texture(renderedTexture);
        session.presentSlot.textureBusy.store(false, std::memory_order_release);
        session.presentSlot.inFlight.fetch_sub(1, std::memory_order_acq_rel);
    }
    // Render straight into a buffer rented from the Rust queue so the frame
    // reaches the presenter without a copy.
    uint8_t *renderTarget = session.sceneFramePixels.data();
    bool rentedFrame = false;
    // Create the queue (not the worker) so a frame can be rented into directly.
    EnsurePresentQueue(session);
    // The guard returns the buffer on any path that does not hand it over.
    RentGuard rentGuard {session.presentQueue};
    // Zero-copy rental is the default: measured 65.5ms of render against 76.9ms
    // for the copy path on the same build, and it keeps the frame out of a
    // memcpy on the main thread entirely.
    if (session.presentQueue) {
        size_t rentedSize = 0;
        auto *rented = hm_present_rent(static_cast<PresentHandle *>(session.presentQueue),
            size, &rentedSize);
        if (rented && rentedSize >= size) {
            renderTarget = rented;
            rentedFrame = true;
        }
    }
    const auto syncRenderStart = std::chrono::steady_clock::now();
    const int renderResult = regionRender
        ? hm_ca_renderer_render_layer_region(layer, nullptr, width, height, logicalWidth, logicalHeight,
            renderTarget, size, error, sizeof(error),
            static_cast<uint32_t>(regions.size() / 4), regions.data())
        : hm_ca_renderer_render_layer(layer, nullptr, width, height, logicalWidth, logicalHeight,
            renderTarget, size, error, sizeof(error));
    { using Ms = std::chrono::duration<double, std::milli>;
      session.syncRenderUs.fetch_add(
          uint64_t(Ms(std::chrono::steady_clock::now() - syncRenderStart).count() * 1000.0),
          std::memory_order_relaxed);
      session.syncRenderN.fetch_add(1, std::memory_order_relaxed); }
    if (renderResult != 0) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
            "Continuous render failed guest=%{public}llu regions=%{public}zu error=%{public}s",
            (unsigned long long)session.logicalPid, regions.size() / 4, error);
        return false;
    }
    const auto renderDone = std::chrono::steady_clock::now();
    { using Ms = std::chrono::duration<double, std::milli>;
      session.renderSegUs.fetch_add(
          uint64_t(Ms(renderDone - syncRenderStart).count() * 1000.0), std::memory_order_relaxed); }
    static const bool syncPresent = [] {
        const char *flag = getenv("HM_CA_SYNC_PRESENT");
        return flag && flag[0] == '1';
    }();
    HmRenderSurfaceResult presented {true, "present-queued"};
    if (syncPresent) {
        presented = hm_harmony_surface_present_layer_snapshot(
            renderTarget, size, width, height, width * 4);
        if (rentedFrame) rentGuard.consumed = true;
    } else if (rentedFrame) {
        // The frame already sits in the queue's buffer: hand it over as is, so the
        // worker presents it without anything copying it again.
        rentGuard.consumed = true;
        if (!hm_present_offer_rented(static_cast<PresentHandle *>(session.presentQueue),
                width, height)) {
            presented = hm_harmony_surface_present_layer_snapshot(
                renderTarget, size, width, height, width * 4);
        }
    } else if (!SubmitFrameToPresenter(session, width, height)) {
        presented = hm_harmony_surface_present_layer_snapshot(
            session.sceneFramePixels.data(), size, width, height, width * 4);
    }
    const auto presentDone = std::chrono::steady_clock::now();
    { using Ms = std::chrono::duration<double, std::milli>;
      session.presentSegUs.fetch_add(
          uint64_t(Ms(presentDone - renderDone).count() * 1000.0), std::memory_order_relaxed);
      session.segN.fetch_add(1, std::memory_order_relaxed); }
    {
        using Ms = std::chrono::duration<double, std::milli>;
        const auto paints = session.scenePaints.load(std::memory_order_relaxed) + 1;
        static unsigned stageLogs = 0;
        if (stageLogs < 10 || (paints & 0xF) == 2) {
            ++stageLogs;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                "Paint stages guest=%{public}llu paint=%{public}llu walk=%{public}.1fms vis=%{public}u pres=%{public}u moved=%{public}u rast=%{public}u dirty=%{public}u/%{public}u/%{public}llu verdict=%{public}d flush=%{public}.1fms render=%{public}.1fms regions=%{public}zu present=%{public}.1fms success=%{public}d",
                (unsigned long long)session.logicalPid, (unsigned long long)paints,
                Ms(walkDone - paintStageStart).count(),
                session.walkVisited.load(std::memory_order_relaxed),
                session.walkPresentation.load(std::memory_order_relaxed),
                session.walkMoved.load(std::memory_order_relaxed),
                session.walkRasterized.load(std::memory_order_relaxed),
                session.dirtyRectsCollected.load(std::memory_order_relaxed),
                session.dirtyRectsMerged.load(std::memory_order_relaxed),
                (unsigned long long)session.dirtyAreaPixels.load(std::memory_order_relaxed),
                session.dirtyVerdict.load(std::memory_order_relaxed),
                Ms(flushDone - walkDone).count(),
                Ms(renderDone - flushDone).count(),
                regions.size() / 4,
                Ms(presentDone - renderDone).count(), presented.success ? 1 : 0);
        }
        session.walkVisited.store(0, std::memory_order_relaxed);
        session.walkPresentation.store(0, std::memory_order_relaxed);
        session.walkMoved.store(0, std::memory_order_relaxed);
        session.walkRasterized.store(0, std::memory_order_relaxed);
        session.dirtyRectsCollected.store(0, std::memory_order_relaxed);
        session.dirtyRectsMerged.store(0, std::memory_order_relaxed);
        session.dirtyAreaPixels.store(0, std::memory_order_relaxed);
    }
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
