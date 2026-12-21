#include "iconservices_kit.h"
#include "graphic_icon_table.h"

#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <mutex>
#include <string>
#include <unordered_map>
#include <vector>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

struct IconCGSize {
    double width;
    double height;
};

struct IconCGPoint {
    double x;
    double y;
};

struct IconCGRect {
    IconCGPoint origin;
    IconCGSize size;
};

struct IconRGBA {
    double r, g, b, a;
};

struct IconServicesState {
    bool installed = false;
    GuestSceneCalls calls {};

    // Original IMPs (saved per-selector; guarded against double-swizzle)
    void *origCompositeImage = nullptr;
    void *origImageForDesc = nullptr;
    void *origImageForImageDesc = nullptr;
    void *origPrepareImageForDesc = nullptr;
    void *origPrepareImageForImageDesc = nullptr;
    void *origCGImageForDesc = nullptr;
    void *origCGImageForImageDesc = nullptr;
    void *origPrepareImagesForDescs = nullptr;
    void *origPrepareImagesForImageDescs = nullptr;
    void *origGetImageForImageDescComp = nullptr;
    void *origGetCGImageForImageDescComp = nullptr;

    void *clsISTypeIcon = nullptr;
    void *clsISImage = nullptr;
    void *clsIFImage = nullptr;
    void *clsUIImage = nullptr;
    void *clsUIImageSymbolConfiguration = nullptr;
    void *clsUIColor = nullptr;
    void *clsUIBezierPath = nullptr;

    // Guest C functions
    void (*uiGraphicsBegin)(IconCGSize, uint8_t, double) = nullptr;
    void *(*uiGraphicsGetCtx)() = nullptr;
    void *(*uiGraphicsGetImage)() = nullptr;
    void (*uiGraphicsEnd)() = nullptr;
    void *(*cgColorSpaceCreateRGB)() = nullptr;
    void (*cgColorSpaceRelease)(void *) = nullptr;
    void *(*cgGradientCreate)(void *, const double *, const double *, size_t) = nullptr;
    void (*cgGradientRelease)(void *) = nullptr;
    void (*cgCtxDrawLinearGradient)(void *, void *, IconCGPoint, IconCGPoint, uint32_t) = nullptr;
    void *(*cgBitmapCtxCreate)(void *, size_t, size_t, size_t, size_t, void *, uint32_t) = nullptr;
    void *(*cgBitmapCtxCreateImg)(void *) = nullptr;
    void (*cgCtxDrawImage)(void *, IconCGRect, void *) = nullptr;
    void (*cgCtxRelease)(void *) = nullptr;
    void *(*cgImageRetain)(void *) = nullptr;
    void (*cgImageRelease)(void *) = nullptr;
    void *origFileSysRep = nullptr;

    std::mutex cacheMutex;
    std::unordered_map<std::string, void *> cgImageCache; // retained CGImageRef
    uint32_t resolvedLogCount = 0;
    uint32_t missedLogCount = 0;
};

PerGuestState<IconServicesState> gState;

void *ResolveGuestSym(const char *name)
{
    using DlsymFn = void *(*)(void *, const char *);
    static thread_local DlsymFn guestDlsym = nullptr;
    if (!guestDlsym) {
        const auto addr = hm_pac_strip_instruction(GuestObjcRuntimeSymbol("_dlsym"));
        guestDlsym = reinterpret_cast<DlsymFn>(hm_pac_sign_pointer(addr, 0, 0));
    }
    if (!guestDlsym) return nullptr;
    SyncCurrentGuestX18();
    void *sym = guestDlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), name);
    if (!sym) return nullptr;
    const auto raw = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(sym));
    return reinterpret_cast<void *>(hm_pac_sign_pointer(raw, 0, 0));
}

const GraphicIconSpec *FindGraphicIconSpec(const std::string &uti)
{
    size_t lo = 0;
    size_t hi = kGraphicIconSpecCount;
    while (lo < hi) {
        const size_t mid = lo + (hi - lo) / 2;
        const int cmp = std::strcmp(kGraphicIconSpecs[mid].uti, uti.c_str());
        if (cmp == 0) return &kGraphicIconSpecs[mid];
        if (cmp < 0) lo = mid + 1;
        else hi = mid;
    }
    return nullptr;
}

IconRGBA ParseColorName(const char *name, bool isEnclosure)
{
    if (!name || !*name) {
        return isEnclosure ? IconRGBA{0.0, 0.478, 1.0, 1.0} : IconRGBA{1.0, 1.0, 1.0, 1.0};
    }
    if (std::strcmp(name, "orange") == 0) return {1.0, 0.584, 0.0, 1.0};
    if (std::strcmp(name, "blue") == 0) return {0.0, 0.478, 1.0, 1.0};
    if (std::strcmp(name, "green") == 0) return {0.204, 0.780, 0.349, 1.0};
    if (std::strcmp(name, "red") == 0) return {1.0, 0.231, 0.188, 1.0};
    if (std::strcmp(name, "pink") == 0) return {1.0, 0.176, 0.333, 1.0};
    if (std::strcmp(name, "purple") == 0) return {0.686, 0.322, 0.871, 1.0};
    if (std::strcmp(name, "indigo") == 0) return {0.345, 0.337, 0.839, 1.0};
    if (std::strcmp(name, "cyan") == 0) return {0.196, 0.678, 0.902, 1.0};
    if (std::strcmp(name, "teal") == 0) return {0.188, 0.690, 0.780, 1.0};
    if (std::strcmp(name, "yellow") == 0) return {1.0, 0.800, 0.0, 1.0};
    if (std::strcmp(name, "gray") == 0) return {0.557, 0.557, 0.576, 1.0};
    if (std::strcmp(name, "black") == 0) return {0.110, 0.110, 0.118, 1.0};
    if (std::strcmp(name, "white") == 0) return {1.0, 1.0, 1.0, 1.0};
    double r = 0, g = 0, b = 0, a = 1;
    if (std::sscanf(name, "%lf,%lf,%lf,%lf", &r, &g, &b, &a) >= 3) {
        return {std::clamp(r, 0.0, 1.0), std::clamp(g, 0.0, 1.0),
                std::clamp(b, 0.0, 1.0), std::clamp(a, 0.0, 1.0)};
    }
    return isEnclosure ? IconRGBA{0.0, 0.478, 1.0, 1.0} : IconRGBA{1.0, 1.0, 1.0, 1.0};
}

std::string ExtractGraphicIconUti(IconServicesState &st, void *iconSelf)
{
    if (!iconSelf) return {};
    if (void *nsType = st.calls.callObject(iconSelf, "type")) {
        return GuestStringToUtf8(st.calls, nsType);
    }
    if (void *nsType = st.calls.callObject(iconSelf, "typeIdentifier")) {
        return GuestStringToUtf8(st.calls, nsType);
    }
    return {};
}

void ReadDescriptorSizeAndScale(IconServicesState &st, void *descriptor, double &outW, double &outH, double &outScale)
{
    outW = 29.0;
    outH = 29.0;
    outScale = 3.0;
    if (!descriptor) return;

    if (void *impSize = st.calls.lookup(descriptor, "size")) {
        SyncCurrentGuestX18();
        using SizeFn = IconCGSize (*)(void *, void *);
        IconCGSize sz = reinterpret_cast<SizeFn>(impSize)(descriptor, st.calls.selector("size"));
        if (std::isfinite(sz.width) && sz.width > 1.0 && sz.width <= 1024.0) outW = sz.width;
        if (std::isfinite(sz.height) && sz.height > 1.0 && sz.height <= 1024.0) outH = sz.height;
    }
    if (void *impScale = st.calls.lookup(descriptor, "scale")) {
        SyncCurrentGuestX18();
        using DoubleFn = double (*)(void *, void *);
        double sc = reinterpret_cast<DoubleFn>(impScale)(descriptor, st.calls.selector("scale"));
        if (std::isfinite(sc) && sc >= 1.0 && sc <= 4.0) outScale = sc;
    }
}

void EnsureGraphicsFunctions(IconServicesState &st)
{
    if (st.uiGraphicsBegin) return;
    st.uiGraphicsBegin = reinterpret_cast<decltype(st.uiGraphicsBegin)>(
        ResolveGuestSym("UIGraphicsBeginImageContextWithOptions"));
    st.uiGraphicsGetCtx = reinterpret_cast<decltype(st.uiGraphicsGetCtx)>(
        ResolveGuestSym("UIGraphicsGetCurrentContext"));
    st.uiGraphicsGetImage = reinterpret_cast<decltype(st.uiGraphicsGetImage)>(
        ResolveGuestSym("UIGraphicsGetImageFromCurrentImageContext"));
    st.uiGraphicsEnd = reinterpret_cast<decltype(st.uiGraphicsEnd)>(
        ResolveGuestSym("UIGraphicsEndImageContext"));
    st.cgColorSpaceCreateRGB = reinterpret_cast<decltype(st.cgColorSpaceCreateRGB)>(
        ResolveGuestSym("CGColorSpaceCreateDeviceRGB"));
    st.cgColorSpaceRelease = reinterpret_cast<decltype(st.cgColorSpaceRelease)>(
        ResolveGuestSym("CGColorSpaceRelease"));
    st.cgGradientCreate = reinterpret_cast<decltype(st.cgGradientCreate)>(
        ResolveGuestSym("CGGradientCreateWithColorComponents"));
    st.cgGradientRelease = reinterpret_cast<decltype(st.cgGradientRelease)>(
        ResolveGuestSym("CGGradientRelease"));
    st.cgCtxDrawLinearGradient = reinterpret_cast<decltype(st.cgCtxDrawLinearGradient)>(
        ResolveGuestSym("CGContextDrawLinearGradient"));
    st.cgBitmapCtxCreate = reinterpret_cast<decltype(st.cgBitmapCtxCreate)>(
        ResolveGuestSym("CGBitmapContextCreate"));
    st.cgBitmapCtxCreateImg = reinterpret_cast<decltype(st.cgBitmapCtxCreateImg)>(
        ResolveGuestSym("CGBitmapContextCreateImage"));
    st.cgCtxDrawImage = reinterpret_cast<decltype(st.cgCtxDrawImage)>(
        ResolveGuestSym("CGContextDrawImage"));
    st.cgCtxRelease = reinterpret_cast<decltype(st.cgCtxRelease)>(
        ResolveGuestSym("CGContextRelease"));
    st.cgImageRetain = reinterpret_cast<decltype(st.cgImageRetain)>(
        ResolveGuestSym("CGImageRetain"));
    st.cgImageRelease = reinterpret_cast<decltype(st.cgImageRelease)>(
        ResolveGuestSym("CGImageRelease"));
}

// Returns a retained CGImageRef (cached per UTI+size+scale) or nullptr on failure.
void *RenderGraphicIconCGImage(IconServicesState &st, const GraphicIconSpec &spec, double ptW, double ptH, double scale)
{
    const int pxW = std::max(16, static_cast<int>(std::lround(ptW * scale)));
    const int pxH = std::max(16, static_cast<int>(std::lround(ptH * scale)));
    char keyBuf[256];
    std::snprintf(keyBuf, sizeof(keyBuf), "%s:%dx%d", spec.uti, pxW, pxH);
    const std::string key(keyBuf);

    {
        std::lock_guard<std::mutex> lock(st.cacheMutex);
        auto it = st.cgImageCache.find(key);
        if (it != st.cgImageCache.end() && it->second) {
            return it->second;
        }
    }

    EnsureGraphicsFunctions(st);
    if (!st.uiGraphicsBegin || !st.uiGraphicsGetCtx || !st.uiGraphicsGetImage || !st.uiGraphicsEnd ||
        !st.clsUIImage || !st.clsUIColor || !st.clsUIBezierPath) {
        return nullptr;
    }

    SyncCurrentGuestX18();
    st.uiGraphicsBegin({ptW, ptH}, 0, scale);
    void *ctx = st.uiGraphicsGetCtx();
    if (!ctx) {
        st.uiGraphicsEnd();
        return nullptr;
    }

    const IconCGRect bounds {{0.0, 0.0}, {ptW, ptH}};
    const double cornerRadius = std::min(ptW, ptH) * 0.225;

    // 1. Clip to Apple's continuous rounded rectangle (squircle).
    void *path = nullptr;
    if (void *impBezier = st.calls.lookup(st.clsUIBezierPath, "bezierPathWithRoundedRect:cornerRadius:")) {
        SyncCurrentGuestX18();
        using BezierFn = void *(*)(void *, void *, IconCGRect, double);
        path = reinterpret_cast<BezierFn>(impBezier)(
            st.clsUIBezierPath, st.calls.selector("bezierPathWithRoundedRect:cornerRadius:"),
            bounds, cornerRadius);
        if (path) {
            if (void *impClip = st.calls.lookup(path, "addClip")) {
                SyncCurrentGuestX18();
                using VoidFn = void (*)(void *, void *);
                reinterpret_cast<VoidFn>(impClip)(path, st.calls.selector("addClip"));
            }
        }
    }

    // 2. Fill enclosure with a subtle iOS-style top-to-bottom glossy gradient.
    // Note: ISImage / IconServices displays CGImages with inverted Y relative to
    // UIGraphicsBeginImageContextWithOptions, so we draw bottom-to-top here and
    // flip the symbol CTM vertically below.
    const IconRGBA enc = ParseColorName(spec.enclosureColor, true);
    const bool isWhiteBg = (std::strcmp(spec.enclosureColor, "white") == 0);
    const double topBoost = isWhiteBg ? 0.0 : 0.10;
    const double botShade = isWhiteBg ? 0.04 : 0.08;
    const double topR = std::min(1.0, enc.r + (1.0 - enc.r) * topBoost);
    const double topG = std::min(1.0, enc.g + (1.0 - enc.g) * topBoost);
    const double topB = std::min(1.0, enc.b + (1.0 - enc.b) * topBoost);
    const double botR = std::max(0.0, enc.r * (1.0 - botShade));
    const double botG = std::max(0.0, enc.g * (1.0 - botShade));
    const double botB = std::max(0.0, enc.b * (1.0 - botShade));

    if (st.cgColorSpaceCreateRGB && st.cgGradientCreate && st.cgCtxDrawLinearGradient) {
        SyncCurrentGuestX18();
        void *cs = st.cgColorSpaceCreateRGB();
        if (cs) {
            const double comps[8] = {topR, topG, topB, enc.a, botR, botG, botB, enc.a};
            const double locs[2] = {0.0, 1.0};
            void *grad = st.cgGradientCreate(cs, comps, locs, 2);
            if (grad) {
                st.cgCtxDrawLinearGradient(ctx, grad, {0.0, 0.0}, {0.0, ptH}, 3);
                if (st.cgGradientRelease) st.cgGradientRelease(grad);
            }
            if (st.cgColorSpaceRelease) st.cgColorSpaceRelease(cs);
        }
    } else if (void *impColor = st.calls.lookup(st.clsUIColor, "colorWithRed:green:blue:alpha:")) {
        SyncCurrentGuestX18();
        using ColorFn = void *(*)(void *, void *, double, double, double, double);
        void *bgCol = reinterpret_cast<ColorFn>(impColor)(
            st.clsUIColor, st.calls.selector("colorWithRed:green:blue:alpha:"),
            enc.r, enc.g, enc.b, enc.a);
        if (bgCol && path) {
            if (void *impSetFill = st.calls.lookup(bgCol, "setFill")) {
                using VoidFn = void (*)(void *, void *);
                reinterpret_cast<VoidFn>(impSetFill)(bgCol, st.calls.selector("setFill"));
            }
            if (void *impFill = st.calls.lookup(path, "fill")) {
                using VoidFn = void (*)(void *, void *);
                reinterpret_cast<VoidFn>(impFill)(path, st.calls.selector("fill"));
            }
        }
    }

    // 3. Draw Apple's native iOS 27 SF Symbol centered inside the squircle.
    if (spec.symbolName && *spec.symbolName) {
        void *symCfg = nullptr;
        if (st.clsUIImageSymbolConfiguration) {
            if (void *impCfg = st.calls.lookup(st.clsUIImageSymbolConfiguration,
                                               "configurationWithPointSize:weight:scale:")) {
                const double symPt = std::min(ptW, ptH) * 0.56;
                SyncCurrentGuestX18();
                using SymCfgFn = void *(*)(void *, void *, double, int64_t, int64_t);
                // UIImageSymbolWeightMedium = 5, UIImageSymbolScaleMedium = 2
                symCfg = reinterpret_cast<SymCfgFn>(impCfg)(
                    st.clsUIImageSymbolConfiguration,
                    st.calls.selector("configurationWithPointSize:weight:scale:"),
                    symPt, 5, 2);
                if (symCfg && spec.renderingMode && std::strcmp(spec.renderingMode, "multicolor") == 0) {
                    if (void *mcCfg = st.calls.callObject(st.clsUIImageSymbolConfiguration,
                                                          "configurationPreferringMulticolor")) {
                        if (void *impApply = st.calls.lookup(symCfg, "configurationByApplyingConfiguration:")) {
                            SyncCurrentGuestX18();
                            using ApplyFn = void *(*)(void *, void *, void *);
                            void *combined = reinterpret_cast<ApplyFn>(impApply)(
                                symCfg, st.calls.selector("configurationByApplyingConfiguration:"), mcCfg);
                            if (combined) symCfg = combined;
                        }
                    }
                }
            }
        }

        auto tryLoadSymbol = [&](const char *symName) -> void * {
            if (!symName || !*symName) return nullptr;
            void *nsName = Utf8ToGuestString(st.calls, symName);
            if (!nsName) return nullptr;
            void *img = nullptr;
            if (symCfg) {
                if (void *impPrivCfg = st.calls.lookup(st.clsUIImage, "_systemImageNamed:withConfiguration:")) {
                    SyncCurrentGuestX18();
                    using SymFn = void *(*)(void *, void *, void *, void *);
                    img = reinterpret_cast<SymFn>(impPrivCfg)(
                        st.clsUIImage, st.calls.selector("_systemImageNamed:withConfiguration:"),
                        nsName, symCfg);
                }
                if (!img) {
                    if (void *impSymCfg = st.calls.lookup(st.clsUIImage, "systemImageNamed:withConfiguration:")) {
                        SyncCurrentGuestX18();
                        using SymFn = void *(*)(void *, void *, void *, void *);
                        img = reinterpret_cast<SymFn>(impSymCfg)(
                            st.clsUIImage, st.calls.selector("systemImageNamed:withConfiguration:"),
                            nsName, symCfg);
                    }
                }
            }
            if (!img) {
                if (void *impPriv = st.calls.lookup(st.clsUIImage, "_systemImageNamed:")) {
                    SyncCurrentGuestX18();
                    using SymFn = void *(*)(void *, void *, void *);
                    img = reinterpret_cast<SymFn>(impPriv)(
                        st.clsUIImage, st.calls.selector("_systemImageNamed:"), nsName);
                }
            }
            if (!img) {
                if (void *impSym = st.calls.lookup(st.clsUIImage, "systemImageNamed:")) {
                    SyncCurrentGuestX18();
                    using SymFn = void *(*)(void *, void *, void *);
                    img = reinterpret_cast<SymFn>(impSym)(
                        st.clsUIImage, st.calls.selector("systemImageNamed:"), nsName);
                }
            }
            return img;
        };

        void *symImg = tryLoadSymbol(spec.symbolName);
        if (!symImg) {
            // Public SF Symbol fallbacks if CoreGlyphsPrivate is absent from sysroot.
            const char *fallback = nullptr;
            if (std::strcmp(spec.symbolName, "appearance") == 0) fallback = "circle.lefthalf.filled";
            else if (std::strcmp(spec.symbolName, "photos") == 0) fallback = "photo.on.rectangle.angled";
            else if (std::strcmp(spec.symbolName, "airdrop") == 0) fallback = "antenna.radiowaves.left.and.right";
            else if (std::strcmp(spec.symbolName, "homekit") == 0) fallback = "house.fill";
            else if (std::strcmp(spec.symbolName, "bluetooth") == 0) fallback = "wave.3.right";
            else if (std::strcmp(spec.symbolName, "sensorkit") == 0) fallback = "sensor.tag.radiowaves.forward.fill";
            else if (std::strcmp(spec.symbolName, "appstore.app.dashed") == 0) fallback = "app.dashed";
            if (fallback) symImg = tryLoadSymbol(fallback);
        }

        if (symImg) {
            const bool isMulticolor = (spec.renderingMode && std::strcmp(spec.renderingMode, "multicolor") == 0);
            if (!isMulticolor) {
                const IconRGBA scol = ParseColorName(spec.symbolColor, false);
                if (void *impColor = st.calls.lookup(st.clsUIColor, "colorWithRed:green:blue:alpha:")) {
                    SyncCurrentGuestX18();
                    using ColorFn = void *(*)(void *, void *, double, double, double, double);
                    void *tintCol = reinterpret_cast<ColorFn>(impColor)(
                        st.clsUIColor, st.calls.selector("colorWithRed:green:blue:alpha:"),
                        scol.r, scol.g, scol.b, scol.a);
                    if (tintCol) {
                        if (void *impTint = st.calls.lookup(symImg, "imageWithTintColor:renderingMode:")) {
                            SyncCurrentGuestX18();
                            using TintFn = void *(*)(void *, void *, void *, int64_t);
                            // UIImageRenderingModeAlwaysOriginal = 1
                            void *tinted = reinterpret_cast<TintFn>(impTint)(
                                symImg, st.calls.selector("imageWithTintColor:renderingMode:"),
                                tintCol, 1);
                            if (tinted) symImg = tinted;
                        }
                    }
                }
            }

            double maxDim = std::min(ptW, ptH) * 0.66;
            double drawW = maxDim;
            double drawH = maxDim;
            if (void *impSize = st.calls.lookup(symImg, "size")) {
                SyncCurrentGuestX18();
                using SizeFn = IconCGSize (*)(void *, void *);
                IconCGSize imgSz = reinterpret_cast<SizeFn>(impSize)(symImg, st.calls.selector("size"));
                if (std::isfinite(imgSz.width) && std::isfinite(imgSz.height) &&
                    imgSz.width > 0.5 && imgSz.height > 0.5) {
                    const double aspect = imgSz.width / imgSz.height;
                    if (aspect >= 1.0) {
                        drawW = maxDim;
                        drawH = maxDim / aspect;
                    } else {
                        drawH = maxDim;
                        drawW = maxDim * aspect;
                    }
                }
            }
            if (void *impDraw = st.calls.lookup(symImg, "drawInRect:")) {
                const IconCGRect drawRect {{(ptW - drawW) * 0.5, (ptH - drawH) * 0.5}, {drawW, drawH}};
                SyncCurrentGuestX18();
                using DrawFn = void (*)(void *, void *, IconCGRect);
                reinterpret_cast<DrawFn>(impDraw)(symImg, st.calls.selector("drawInRect:"), drawRect);
            }
        }
    }

    SyncCurrentGuestX18();
    void *renderedUiImg = st.uiGraphicsGetImage();
    st.uiGraphicsEnd();
    if (!renderedUiImg) return nullptr;

    void *cgImg = st.calls.callObject(renderedUiImg, "CGImage");
    if (!cgImg) return nullptr;

    // Standalone mode's custom CPU renderer uses an inverted Y origin, so it
    // needs a vertical row swap. In VPM simulator mode (`logicalPid != 0`),
    // real Apple CARenderServer/backboardd composites ISImage right-side-up
    // directly from UIGraphicsGetImageFromCurrentImageContext().
    void *finalCg = nullptr;
    if (CurrentSession().logicalPid == 0 &&
        st.cgColorSpaceCreateRGB && st.cgBitmapCtxCreate && st.cgBitmapCtxCreateImg && st.cgCtxDrawImage) {
        SyncCurrentGuestX18();
        void *cs = st.cgColorSpaceCreateRGB();
        if (cs) {
            const size_t stride = static_cast<size_t>(pxW) * 4;
            std::vector<uint8_t> pixels(stride * static_cast<size_t>(pxH), 0);
            // kCGImageAlphaPremultipliedLast (1) | kCGBitmapByteOrder32Big (0)
            void *bctx = st.cgBitmapCtxCreate(pixels.data(), pxW, pxH, 8, stride, cs, 1);
            if (bctx) {
                st.cgCtxDrawImage(bctx, {{0.0, 0.0}, {static_cast<double>(pxW), static_cast<double>(pxH)}}, cgImg);
                // Swap rows top <-> bottom in-place.
                std::vector<uint8_t> rowTmp(stride);
                for (int y = 0; y < pxH / 2; ++y) {
                    uint8_t *topRow = pixels.data() + static_cast<size_t>(y) * stride;
                    uint8_t *botRow = pixels.data() + static_cast<size_t>(pxH - 1 - y) * stride;
                    std::memcpy(rowTmp.data(), topRow, stride);
                    std::memcpy(topRow, botRow, stride);
                    std::memcpy(botRow, rowTmp.data(), stride);
                }
                finalCg = st.cgBitmapCtxCreateImg(bctx);
                if (st.cgCtxRelease) st.cgCtxRelease(bctx);
            }
            if (st.cgColorSpaceRelease) st.cgColorSpaceRelease(cs);
        }
    }
    if (finalCg) {
        cgImg = finalCg; // already +1 retained from CGBitmapContextCreateImage
    } else if (st.cgImageRetain) {
        SyncCurrentGuestX18();
        st.cgImageRetain(cgImg);
    }
    {
        std::lock_guard<std::mutex> lock(st.cacheMutex);
        auto &slot = st.cgImageCache[key];
        if (!slot) {
            slot = cgImg;
        } else if (st.cgImageRelease) {
            SyncCurrentGuestX18();
            st.cgImageRelease(cgImg);
            cgImg = slot;
        }
    }
    return cgImg;
}

void *WrapCGImageAsISImage(IconServicesState &st, void *cgImg, double scale)
{
    if (!cgImg) return nullptr;
    void *imgCls = st.clsISImage ? st.clsISImage : st.clsIFImage;
    if (!imgCls) return nullptr;

    void *alloced = st.calls.callObject(imgCls, "alloc");
    if (!alloced) return nullptr;
    void *impInit = st.calls.lookup(alloced, "initWithCGImage:scale:");
    if (!impInit) return nullptr;
    SyncCurrentGuestX18();
    using InitFn = void *(*)(void *, void *, void *, double);
    void *obj = reinterpret_cast<InitFn>(impInit)(
        alloced, st.calls.selector("initWithCGImage:scale:"), cgImg, scale);
    if (!obj) return nullptr;
    return st.calls.callObject(obj, "autorelease");
}

void *TryResolveGraphicCGImage(IconServicesState &st, void *iconSelf, void *descriptor, double *outScale)
{
    const std::string uti = ExtractGraphicIconUti(st, iconSelf);
    if (uti.empty()) return nullptr;
    const GraphicIconSpec *spec = FindGraphicIconSpec(uti);
    if (!spec) {
        if (uti.rfind("com.apple.graphic-icon", 0) == 0 && st.missedLogCount < 20) {
            ++st.missedLogCount;
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosKits",
                "IconServices: unmapped graphic-icon UTI='%{public}s'", uti.c_str());
        }
        return nullptr;
    }
    double ptW = 29.0, ptH = 29.0, scale = 3.0;
    ReadDescriptorSizeAndScale(st, descriptor, ptW, ptH, scale);
    if (outScale) *outScale = scale;
    void *cgImg = RenderGraphicIconCGImage(st, *spec, ptW, ptH, scale);
    if (cgImg && st.resolvedLogCount < 16) {
        ++st.resolvedLogCount;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosKits",
            "IconServices: rendered UTI='%{public}s' sym='%{public}s' bg='%{public}s' %.0fx%.0f@%.0fx",
            spec->uti, spec->symbolName, spec->enclosureColor, ptW, ptH, scale);
    }
    return cgImg;
}

void *HookImageForDesc(void *self, void *sel, void *descriptor)
{
    GuestX18Guard guard;
    auto &st = gState.current();
    double scale = 3.0;
    if (void *cgImg = TryResolveGraphicCGImage(st, self, descriptor, &scale)) {
        if (void *isImg = WrapCGImageAsISImage(st, cgImg, scale)) return isImg;
    }
    if (st.origImageForDesc) {
        using Fn = void *(*)(void *, void *, void *);
        return reinterpret_cast<Fn>(st.origImageForDesc)(self, sel, descriptor);
    }
    return nullptr;
}

void *HookImageForImageDesc(void *self, void *sel, void *descriptor)
{
    GuestX18Guard guard;
    auto &st = gState.current();
    double scale = 3.0;
    if (void *cgImg = TryResolveGraphicCGImage(st, self, descriptor, &scale)) {
        if (void *isImg = WrapCGImageAsISImage(st, cgImg, scale)) return isImg;
    }
    if (st.origImageForImageDesc) {
        using Fn = void *(*)(void *, void *, void *);
        return reinterpret_cast<Fn>(st.origImageForImageDesc)(self, sel, descriptor);
    }
    return nullptr;
}

void *HookPrepareImageForDesc(void *self, void *sel, void *descriptor)
{
    GuestX18Guard guard;
    auto &st = gState.current();
    double scale = 3.0;
    if (void *cgImg = TryResolveGraphicCGImage(st, self, descriptor, &scale)) {
        if (void *isImg = WrapCGImageAsISImage(st, cgImg, scale)) return isImg;
    }
    if (st.origPrepareImageForDesc) {
        using Fn = void *(*)(void *, void *, void *);
        return reinterpret_cast<Fn>(st.origPrepareImageForDesc)(self, sel, descriptor);
    }
    return nullptr;
}

void *HookPrepareImageForImageDesc(void *self, void *sel, void *descriptor)
{
    GuestX18Guard guard;
    auto &st = gState.current();
    double scale = 3.0;
    if (void *cgImg = TryResolveGraphicCGImage(st, self, descriptor, &scale)) {
        if (void *isImg = WrapCGImageAsISImage(st, cgImg, scale)) return isImg;
    }
    if (st.origPrepareImageForImageDesc) {
        using Fn = void *(*)(void *, void *, void *);
        return reinterpret_cast<Fn>(st.origPrepareImageForImageDesc)(self, sel, descriptor);
    }
    return nullptr;
}

void *HookCGImageForDesc(void *self, void *sel, void *descriptor)
{
    GuestX18Guard guard;
    auto &st = gState.current();
    double scale = 3.0;
    if (void *cgImg = TryResolveGraphicCGImage(st, self, descriptor, &scale)) {
        return cgImg;
    }
    if (st.origCGImageForDesc) {
        using Fn = void *(*)(void *, void *, void *);
        return reinterpret_cast<Fn>(st.origCGImageForDesc)(self, sel, descriptor);
    }
    return nullptr;
}

void *HookCGImageForImageDesc(void *self, void *sel, void *descriptor)
{
    GuestX18Guard guard;
    auto &st = gState.current();
    double scale = 3.0;
    if (void *cgImg = TryResolveGraphicCGImage(st, self, descriptor, &scale)) {
        return cgImg;
    }
    if (st.origCGImageForImageDesc) {
        using Fn = void *(*)(void *, void *, void *);
        return reinterpret_cast<Fn>(st.origCGImageForImageDesc)(self, sel, descriptor);
    }
    return nullptr;
}

void HookPrepareImagesForDescs(void *self, void *sel, void *descriptors)
{
    GuestX18Guard guard;
    auto &st = gState.current();
    const std::string uti = ExtractGraphicIconUti(st, self);
    if (!uti.empty() && FindGraphicIconSpec(uti)) {
        return;
    }
    if (st.origPrepareImagesForDescs) {
        using Fn = void (*)(void *, void *, void *);
        reinterpret_cast<Fn>(st.origPrepareImagesForDescs)(self, sel, descriptors);
    }
}

void HookPrepareImagesForImageDescs(void *self, void *sel, void *descriptors)
{
    GuestX18Guard guard;
    auto &st = gState.current();
    const std::string uti = ExtractGraphicIconUti(st, self);
    if (!uti.empty() && FindGraphicIconSpec(uti)) {
        return;
    }
    if (st.origPrepareImagesForImageDescs) {
        using Fn = void (*)(void *, void *, void *);
        reinterpret_cast<Fn>(st.origPrepareImagesForImageDescs)(self, sel, descriptors);
    }
}

void HookGetImageForImageDescComp(void *self, void *sel, void *descriptor, void *completion)
{
    GuestX18Guard guard;
    auto &st = gState.current();
    double scale = 3.0;
    if (void *cgImg = TryResolveGraphicCGImage(st, self, descriptor, &scale)) {
        if (void *isImg = WrapCGImageAsISImage(st, cgImg, scale)) {
            if (completion) InvokeBlockVoidPtr(completion, isImg);
            return;
        }
    }
    if (st.origGetImageForImageDescComp) {
        using Fn = void (*)(void *, void *, void *, void *);
        reinterpret_cast<Fn>(st.origGetImageForImageDescComp)(self, sel, descriptor, completion);
    }
}

void HookGetCGImageForImageDescComp(void *self, void *sel, void *descriptor, void *completion)
{
    GuestX18Guard guard;
    auto &st = gState.current();
    double scale = 3.0;
    if (void *cgImg = TryResolveGraphicCGImage(st, self, descriptor, &scale)) {
        if (completion) InvokeBlockVoidPtr(completion, cgImg);
        return;
    }
    if (st.origGetCGImageForImageDescComp) {
        using Fn = void (*)(void *, void *, void *, void *);
        reinterpret_cast<Fn>(st.origGetCGImageForImageDescComp)(self, sel, descriptor, completion);
    }
}

// On iOS 27 the CPU compositor still adds a bright chiclet highlight to
// system-glass requests after ISDefaults has disabled Solarium. Static stacks
// already have rounded artwork. Dynamic stacks need the original mask.
bool IsStaticAppIcon(const GuestSceneCalls &calls, void *compositor, void *descriptor)
{
    constexpr unsigned long kSystemGlass = 1;
    constexpr unsigned long kIOS = 4;
    return calls.callCount(descriptor, "background") == kSystemGlass &&
           (calls.callCount(descriptor, "shouldApplyMask") & 1) &&
           calls.callCount(descriptor, "platform") == kIOS &&
           calls.callCount(descriptor, "shape") == 0 &&
           calls.callCount(descriptor, "appearance") <= 1 &&
           calls.callCount(descriptor, "appearanceVariant") == 0 &&
           !calls.callObject(descriptor, "tintColor") &&
           GuestStringToUtf8(calls, calls.callObject(compositor, "assetDescription")) ==
               "MultisizeImageCompositeStack";
}

void *HookCompositeImage(void *self, void *sel, void *descriptor)
{
    GuestX18Guard guard;
    auto &st = gState.current();
    const auto &calls = st.calls;
    using Draw = void *(*)(void *, void *, void *);
    const auto draw = reinterpret_cast<Draw>(st.origCompositeImage);
    if (!draw) return nullptr;

    if (IsStaticAppIcon(calls, self, descriptor)) {
        // Keep the caller's descriptor and its cache key intact. In IconServices
        // background=0 + mask=false selects full bleed without chiclet specular.
        if (void *copy = calls.callObject(descriptor, "copy")) {
            void *image = nullptr;
            if (copy != descriptor) {
                using SetBackground = void (*)(void *, void *, unsigned long);
                using SetMask = void (*)(void *, void *, bool);
                auto setBackground = reinterpret_cast<SetBackground>(calls.lookup(copy, "setBackground:"));
                auto setMask = reinterpret_cast<SetMask>(calls.lookup(copy, "setShouldApplyMask:"));
                if (setBackground && setMask) {
                    SyncCurrentGuestX18();
                    setBackground(copy, calls.selector("setBackground:"), 0);
                    SyncCurrentGuestX18();
                    setMask(copy, calls.selector("setShouldApplyMask:"), false);
                    SyncCurrentGuestX18();
                    image = draw(self, sel, copy);
                }
            }
            calls.callObject(copy, "release");
            if (image) return image;
        }
    }
    SyncCurrentGuestX18();
    return draw(self, sel, descriptor);
}

const char *HookFileSystemRepresentationWithPath(void *self, void *sel, void *path)
{
    GuestX18Guard guard;
    if (!path) return "";
    auto &st = gState.current();
    if (st.origFileSysRep) {
        using Fn = const char *(*)(void *, void *, void *);
        return reinterpret_cast<Fn>(st.origFileSysRep)(self, sel, path);
    }
    return "";
}

} // namespace

void ResetIconServicesKit() { gState.eraseCurrent(); }

bool InstallStaticIconCompositor(GuestSceneCalls &calls)
{
    auto &st = gState.current();
    if (st.origCompositeImage) return true;
    void *compositor = calls.getClass("ISICRCompositor");
    void *descriptor = calls.getClass("ISCompositingDescriptor");
    void *icon = calls.getClass("ICRFinalizedIcon");
    if (!compositor || !descriptor || !icon ||
        !calls.lookupClassSelector(compositor, calls.selector("assetDescription")) ||
        !calls.lookupClassSelector(icon, calls.selector(
            "renderedFullBleedIconWithConfiguration:excludeChicletSpecularHighlights:"))) return false;
    for (const char *name : {"background", "shouldApplyMask", "platform", "shape",
                             "appearance", "appearanceVariant", "tintColor", "copy",
                             "setBackground:", "setShouldApplyMask:"}) {
        if (!calls.lookupClassSelector(descriptor, calls.selector(name))) return false;
    }
    st.calls = calls;
    st.origCompositeImage = SwizzleInstanceMethod(calls, compositor, "imageForCompositingDescriptor:",
                                                 reinterpret_cast<void *>(HookCompositeImage));
    return st.origCompositeImage != nullptr;
}

bool InstallIconServicesKit(GuestSceneCalls &calls)
{
    auto &st = gState.current();
    if (st.installed) return false;

    void *clsISConcreteIcon = calls.getClass("ISConcreteIcon");
    void *clsISIcon = calls.getClass("ISIcon");
    void *targetCls = clsISConcreteIcon ? clsISConcreteIcon : clsISIcon;
    if (!targetCls) return false;

    st.calls = calls;
    st.clsISTypeIcon = calls.getClass("ISTypeIcon");
    st.clsISImage = calls.getClass("ISImage");
    st.clsIFImage = calls.getClass("IFImage");
    st.clsUIImage = calls.getClass("UIImage");
    st.clsUIImageSymbolConfiguration = calls.getClass("UIImageSymbolConfiguration");
    st.clsUIColor = calls.getClass("UIColor");
    st.clsUIBezierPath = calls.getClass("UIBezierPath");

    auto swizzleSafe = [&](void *cls, const char *selName, void *newImp, void *&origSlot) {
        if (!cls || origSlot) return;
        void *orig = SwizzleInstanceMethod(calls, cls, selName, newImp);
        if (orig && orig != newImp) origSlot = orig;
    };

    swizzleSafe(targetCls, "imageForDescriptor:", reinterpret_cast<void *>(HookImageForDesc), st.origImageForDesc);
    swizzleSafe(targetCls, "imageForImageDescriptor:", reinterpret_cast<void *>(HookImageForImageDesc), st.origImageForImageDesc);
    swizzleSafe(targetCls, "prepareImageForDescriptor:", reinterpret_cast<void *>(HookPrepareImageForDesc), st.origPrepareImageForDesc);
    swizzleSafe(targetCls, "prepareImageForImageDescriptor:", reinterpret_cast<void *>(HookPrepareImageForImageDesc), st.origPrepareImageForImageDesc);
    swizzleSafe(targetCls, "CGImageForDescriptor:", reinterpret_cast<void *>(HookCGImageForDesc), st.origCGImageForDesc);
    swizzleSafe(targetCls, "CGImageForImageDescriptor:", reinterpret_cast<void *>(HookCGImageForImageDesc), st.origCGImageForImageDesc);
    swizzleSafe(targetCls, "prepareImagesForDescriptors:", reinterpret_cast<void *>(HookPrepareImagesForDescs), st.origPrepareImagesForDescs);
    swizzleSafe(targetCls, "prepareImagesForImageDescriptors:", reinterpret_cast<void *>(HookPrepareImagesForImageDescs), st.origPrepareImagesForImageDescs);
    swizzleSafe(targetCls, "getImageForImageDescriptor:completion:", reinterpret_cast<void *>(HookGetImageForImageDescComp), st.origGetImageForImageDescComp);
    swizzleSafe(targetCls, "getCGImageForImageDescriptor:completion:", reinterpret_cast<void *>(HookGetCGImageForImageDescComp), st.origGetCGImageForImageDescComp);

    if (clsISIcon && clsISIcon != targetCls) {
        swizzleSafe(clsISIcon, "imageForDescriptor:", reinterpret_cast<void *>(HookImageForDesc), st.origImageForDesc);
        swizzleSafe(clsISIcon, "imageForImageDescriptor:", reinterpret_cast<void *>(HookImageForImageDesc), st.origImageForImageDesc);
        swizzleSafe(clsISIcon, "prepareImageForDescriptor:", reinterpret_cast<void *>(HookPrepareImageForDesc), st.origPrepareImageForDesc);
        swizzleSafe(clsISIcon, "prepareImageForImageDescriptor:", reinterpret_cast<void *>(HookPrepareImageForImageDesc), st.origPrepareImageForImageDesc);
        swizzleSafe(clsISIcon, "CGImageForDescriptor:", reinterpret_cast<void *>(HookCGImageForDesc), st.origCGImageForDesc);
        swizzleSafe(clsISIcon, "CGImageForImageDescriptor:", reinterpret_cast<void *>(HookCGImageForImageDesc), st.origCGImageForImageDesc);
        swizzleSafe(clsISIcon, "prepareImagesForDescriptors:", reinterpret_cast<void *>(HookPrepareImagesForDescs), st.origPrepareImagesForDescs);
        swizzleSafe(clsISIcon, "prepareImagesForImageDescriptors:", reinterpret_cast<void *>(HookPrepareImagesForImageDescs), st.origPrepareImagesForImageDescs);
        swizzleSafe(clsISIcon, "getImageForImageDescriptor:completion:", reinterpret_cast<void *>(HookGetImageForImageDescComp), st.origGetImageForImageDescComp);
        swizzleSafe(clsISIcon, "getCGImageForImageDescriptor:completion:", reinterpret_cast<void *>(HookGetCGImageForImageDescComp), st.origGetCGImageForImageDescComp);
    }

    if (void *clsNSFileManager = calls.getClass("NSFileManager")) {
        swizzleSafe(clsNSFileManager, "fileSystemRepresentationWithPath:",
                    reinterpret_cast<void *>(HookFileSystemRepresentationWithPath), st.origFileSysRep);
    }

    st.installed = true;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosKits",
        "Installed IconServices kit (table=%{public}zu img=%{public}p/%{public}p prep=%{public}p/%{public}p cg=%{public}p/%{public}p async=%{public}p)",
        kGraphicIconSpecCount,
        st.origImageForDesc, st.origImageForImageDesc,
        st.origPrepareImageForDesc, st.origPrepareImageForImageDesc,
        st.origCGImageForDesc, st.origCGImageForImageDesc,
        st.origGetImageForImageDescComp);
    return true;
}

} // namespace hm::probe::kits
#endif
