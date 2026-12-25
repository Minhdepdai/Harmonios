#include "scene.h"
#include "harmony_surface.h"
#include "ca_renderer_state.h"
#include <cmath>
#include <cstring>
#include <initializer_list>
#if defined(__OHOS__)
#include <window_manager/oh_display_manager.h>
#endif

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe {
namespace {
struct Argument { const void *bytes; size_t size; };
template <class T> Argument Arg(const T &value) { return {&value, sizeof(value)}; }

// Let Apple's invocation machinery marshal its mixed integer/HFA/stack ABI.
// The initializer interfaces are read from the matching device cache.
void *InvokeObject(GuestSceneCalls &calls, void *target, const char *name,
    std::initializer_list<Argument> arguments)
{
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay", "Invoke %{public}s target=%{public}p", name,target);
    void *sel = calls.selector(name);
    void *signature = calls.callObjects(target, "methodSignatureForSelector:", sel);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay", "Signature %{public}s sig=%{public}p count=%{public}lu expected=%{public}zu return=%{public}lu",name,signature,calls.callCount(signature,"numberOfArguments"),arguments.size()+2,calls.callCount(signature,"methodReturnLength"));
    if (!signature || calls.callCount(signature, "numberOfArguments") != arguments.size()+2 ||
            calls.callCount(signature, "methodReturnLength") != sizeof(void *)) return nullptr;
    using Dlsym = void *(*)(void *, const char *);
    auto ds = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
    auto sizeOf = ds ? reinterpret_cast<const char *(*)(const char *,uint64_t *,uint64_t *)>(
        ds(reinterpret_cast<void *>(-2), "NSGetSizeAndAlignment")) : nullptr;
    if (!sizeOf) return nullptr;
    void *invocation = calls.callObjects(calls.getClass("NSInvocation"),
        "invocationWithMethodSignature:", signature);
    auto set = reinterpret_cast<void (*)(void *,void *,const void *,uint64_t)>(
        calls.lookup(invocation, "setArgument:atIndex:"));
    if (!invocation || !set) return nullptr;
    calls.callObjects(invocation, "setTarget:", target);
    calls.callObjects(invocation, "setSelector:", sel);
    uint64_t index = 2;
    for (const auto &argument : arguments) {
        auto encoding = reinterpret_cast<const char *>(calls.callObjects(signature,
            "getArgumentTypeAtIndex:", reinterpret_cast<void *>(index)));
        uint64_t size = 0, alignment = 0;
        if (!encoding || !sizeOf(encoding, &size, &alignment) || size != argument.size) {
            OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosDisplay",
                "Rejected display argument %{public}llu expected=%{public}llu provided=%{public}zu",
                (unsigned long long)index,(unsigned long long)size,argument.size);
            return nullptr;
        }
        set(invocation, calls.selector("setArgument:atIndex:"), argument.bytes, index++);
    }
    calls.callObject(invocation, "invoke");
    void *result = nullptr;
    calls.callObjects(invocation, "getReturnValue:", &result);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay", "Invocation %{public}s result=%{public}p",name,result);
    return result;
}

// Void-method counterpart of InvokeObject: setter-only messages (struct
// arguments, no return value) cannot pass the return-length check above.
bool InvokeVoid(GuestSceneCalls &calls, void *target, const char *name,
    std::initializer_list<Argument> arguments)
{
    void *sel = calls.selector(name);
    void *signature = calls.callObjects(target, "methodSignatureForSelector:", sel);
    if (!signature || calls.callCount(signature, "numberOfArguments") != arguments.size()+2) return false;
    using Dlsym = void *(*)(void *, const char *);
    auto ds = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
    auto sizeOf = ds ? reinterpret_cast<const char *(*)(const char *,uint64_t *,uint64_t *)>(
        ds(reinterpret_cast<void *>(-2), "NSGetSizeAndAlignment")) : nullptr;
    if (!sizeOf) return false;
    void *invocation = calls.callObjects(calls.getClass("NSInvocation"),
        "invocationWithMethodSignature:", signature);
    auto set = reinterpret_cast<void (*)(void *,void *,const void *,uint64_t)>(
        calls.lookup(invocation, "setArgument:atIndex:"));
    if (!invocation || !set) return false;
    calls.callObjects(invocation, "setTarget:", target);
    calls.callObjects(invocation, "setSelector:", sel);
    uint64_t index = 2;
    for (const auto &argument : arguments) {
        auto encoding = reinterpret_cast<const char *>(calls.callObjects(signature,
            "getArgumentTypeAtIndex:", reinterpret_cast<void *>(index)));
        uint64_t size = 0, alignment = 0;
        if (!encoding || !sizeOf(encoding, &size, &alignment) || size != argument.size) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosDisplay",
                "Skip %{public}s argument %{public}llu size mismatch", name,
                (unsigned long long)index);
            return false;
        }
        set(invocation, calls.selector("setArgument:atIndex:"), argument.bytes, index++);
    }
    calls.callObject(invocation, "invoke");
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay", "Invocation %{public}s (void)",name);
    return true;
}

double Number(GuestSceneCalls &calls, void *object, const char *name)
{
    auto method = reinterpret_cast<double (*)(void *,void *)>(calls.lookup(object,name));
    return method ? method(object,calls.selector(name)) : NAN;
}
hm::graphics::CGSize Size(GuestSceneCalls &calls, void *object, const char *name)
{
    auto method = reinterpret_cast<hm::graphics::CGSize (*)(void *,void *)>(calls.lookup(object,name));
    return method ? method(object,calls.selector(name)) : hm::graphics::CGSize{};
}
hm::graphics::CGRect Rect(GuestSceneCalls &calls, void *object, const char *name)
{
    auto method = reinterpret_cast<hm::graphics::CGRect (*)(void *,void *)>(calls.lookup(object,name));
    return method ? method(object,calls.selector(name)) : hm::graphics::CGRect{};
}
}

double ResolveGuestDisplayScale(HmProcess *process, uint32_t pixelWidth, double fallbackScale)
{
    auto &session = CurrentSession();
    const bool fullSim = session.fullSimulatorProcess.load(std::memory_order_acquire);
    double scale = hm_process_display_scale(process ? process : session.g_activeProcess);
    if ((!std::isfinite(scale) || scale <= 0.5) && std::isfinite(fallbackScale) && fallbackScale > 0.5) {
        scale = fallbackScale;
    }
    if (!fullSim) {
        const double hostRatio = session.hostSurfacePixelRatio.load(std::memory_order_acquire);
        if (std::isfinite(hostRatio) && hostRatio > 1.05 && hostRatio <= 6.0) {
            scale = hostRatio;
        } else if (pixelWidth > 0 && pixelWidth < 1000 && std::isfinite(scale) && scale > 2.0) {
            scale = 2.0;
        }
    }
    if (!std::isfinite(scale) || scale <= 0.5 || scale > 6.0) {
        scale = (!fullSim && pixelWidth > 0 && pixelWidth < 1000) ? 2.0 : 3.0;
    }
    return scale;
}

void *CreateGuestDisplayConfiguration(GuestSceneCalls &calls, bool *validOut)
{
    if (validOut) *validOut=false;
    uint32_t width=0,height=0;
    bool haveGeom = hm_harmony_surface_get_geometry(&width,&height) && width && height;
    double fallbackScale = 0.0;

    uint32_t hz=0;uint64_t displayId=0;
#if defined(__OHOS__)
    void *library=dlopen("libnative_display_manager.so",RTLD_NOW|RTLD_LOCAL);
    if (!haveGeom && library) {
        using GetInt=NativeDisplayManager_ErrorCode (*)(int32_t *);
        using GetFloat=NativeDisplayManager_ErrorCode (*)(float *);
        auto getWidth=reinterpret_cast<GetInt>(dlsym(library,"OH_NativeDisplayManager_GetDefaultDisplayWidth"));
        auto getHeight=reinterpret_cast<GetInt>(dlsym(library,"OH_NativeDisplayManager_GetDefaultDisplayHeight"));
        auto getScale=reinterpret_cast<GetFloat>(dlsym(library,"OH_NativeDisplayManager_GetDefaultDisplayVirtualPixelRatio"));
        int32_t dw=0,dh=0; float ds=0.0f;
        if (getWidth && getHeight && getWidth(&dw)==DISPLAY_MANAGER_OK && getHeight(&dh)==DISPLAY_MANAGER_OK && dw>0 && dh>0) {
            width=static_cast<uint32_t>(dw);
            height=static_cast<uint32_t>(dh);
            haveGeom=true;
        }
        if (getScale && getScale(&ds)==DISPLAY_MANAGER_OK && ds>0.0f) {
            fallbackScale=double(ds);
        }
    }
    double scale = ResolveGuestDisplayScale(CurrentSession().g_activeProcess, width, fallbackScale);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay", "Host geometry %{public}ux%{public}u scale=%{public}.3f library=%{public}p",width,height,scale,library);
    if (!library || !haveGeom || !std::isfinite(scale) || scale<=0) {
        if (library) dlclose(library);
        return nullptr;
    }
    using GetRate=NativeDisplayManager_ErrorCode (*)(uint32_t *);
    using GetId=NativeDisplayManager_ErrorCode (*)(uint64_t *);
    auto getRate=reinterpret_cast<GetRate>(dlsym(library,"OH_NativeDisplayManager_GetDefaultDisplayRefreshRate"));
    auto getId=reinterpret_cast<GetId>(dlsym(library,"OH_NativeDisplayManager_GetDefaultDisplayId"));
    const bool hostReady=getRate && getId && getRate(&hz)==DISPLAY_MANAGER_OK &&
        getId(&displayId)==DISPLAY_MANAGER_OK && hz>0;
    if (hostReady && hz == 60) {
        if (void *solo = dlopen("libnative_display_soloist.so", RTLD_NOW | RTLD_LOCAL)) {
            dlclose(solo);
            hz = 120;
        }
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay", "Host rate=%{public}u id=%{public}llu ready=%{public}d rateFn=%{public}p idFn=%{public}p",hz,(unsigned long long)displayId,hostReady,(void*)getRate,(void*)getId);
    dlclose(library);
    if (!hostReady) return nullptr;
#else
    double scale = ResolveGuestDisplayScale(CurrentSession().g_activeProcess, width, fallbackScale);
    hz = 60;
    displayId = 0;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay", "Host geometry %{public}ux%{public}u scale=%{public}.3f rate=%{public}u",width,height,scale,hz);
#endif

    const std::string identifier="org.harmonios.host-display."+std::to_string(displayId);
    void *name=calls.callObjects(calls.getClass("NSString"),"stringWithUTF8String:",
        const_cast<char *>(identifier.c_str()));
    void *configClass=calls.getClass("FBSDisplayConfiguration");
    // Prefer the real QuartzCore display when the render server handshake
    // produced one: a configuration built from CADisplay carries the screen
    // trait collection UIKit needs, unlike a purely virtual configuration.
    void *caDisplayClass=calls.getClass("CADisplay");
    void *mainDisplay=caDisplayClass?calls.callObjects(caDisplayClass,"mainDisplay"):nullptr;
    OH_LOG_Print(LOG_APP,LOG_INFO,0x484d,"HarmoniosDisplay","CADisplay mainDisplay=%{public}p class=%{public}p",mainDisplay,caDisplayClass);
    if (mainDisplay) {
        // Record the real display's storage so the next step can align its
        // geometry with the host panel instead of guessing offsets.
        using CopyIvars = void **(*)(void *, unsigned int *);
        using IvarName = const char *(*)(void *);
        using IvarType = const char *(*)(void *);
        using IvarOffset = long (*)(void *);
        auto copyIvars = reinterpret_cast<CopyIvars>(GuestObjcRuntimeSymbol("_class_copyIvarList"));
        auto ivarName = reinterpret_cast<IvarName>(GuestObjcRuntimeSymbol("_ivar_getName"));
        auto ivarType = reinterpret_cast<IvarType>(GuestObjcRuntimeSymbol("_ivar_getTypeEncoding"));
        auto ivarOffset = reinterpret_cast<IvarOffset>(GuestObjcRuntimeSymbol("_ivar_getOffset"));
        if (copyIvars && ivarName && ivarOffset) {
            unsigned int count = 0;
            void **ivars = copyIvars(calls.getObjectClass(mainDisplay), &count);
            for (unsigned int i = 0; ivars && i < count && i < 48; ++i) {
                const char *name = ivarName(ivars[i]);
                const char *type = ivarType ? ivarType(ivars[i]) : nullptr;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay",
                    "CADisplay ivar %{public}u %{public}s type=%{public}s offset=%{public}ld",
                    i, name ? name : "null", type ? type : "null", ivarOffset(ivars[i]));
            }
        }
    }
    if (mainDisplay) {
        const bool withMain=calls.lookup(configClass,"initWithCADisplay:isMainDisplay:")!=nullptr;
        const char *initName=withMain?"initWithCADisplay:isMainDisplay:":"initWithCADisplay:";
        void *configuration=withMain?
            InvokeObject(calls,calls.callObject(configClass,"alloc"),initName,{Arg(mainDisplay),Arg(true)}):
            InvokeObject(calls,calls.callObject(configClass,"alloc"),initName,{Arg(mainDisplay)});
        if (configuration) {
            const auto pixels=Size(calls,configuration,"pixelSize");
            const double actualScale=Number(calls,configuration,"pointScale"),actualRate=Number(calls,configuration,"refreshRate");
            const auto equal=[](double a,double b){return std::isfinite(a)&&std::abs(a-b)<0.001;};
            const bool valid=equal(pixels.width,width)&&equal(pixels.height,height)&&
                equal(actualScale,scale)&&equal(actualRate,double(hz));
            OH_LOG_Print(LOG_APP,valid?LOG_INFO:LOG_ERROR,0x484d,"HarmoniosDisplay",
                "Native display config=%{public}p pixels=%{public}.1fx%{public}.1f scale=%{public}.3f rate=%{public}.1f valid=%{public}d CADisplay=%{public}p init=%{public}s",
                configuration,pixels.width,pixels.height,actualScale,actualRate,valid?1:0,
                calls.callObject(configuration,"CADisplay"),initName);
            if (valid) { if (validOut) *validOut=true; return configuration; }
            if (equal(pixels.width,width) && equal(pixels.height,height)) {
                const hm::graphics::CGSize logical{width/scale,height/scale};
                const hm::graphics::CGSize physical{double(width),double(height)};
                // FBS derives the logical bounds from native pixels and mode scale.
                const hm::graphics::CGRect bounds{{0,0},physical};
                // LTPO panels often step between 120Hz (at launcher tap) and 60Hz
                // (seconds later during guest boot). Keep CADisplay's negotiated
                // refresh rate so copyWithOverrideMode preserves the live CADisplay
                // instead of falling back to a virtual configuration with CADisplay=nil.
                const double rate=(std::isfinite(actualRate) && actualRate>0) ? actualRate : double(hz);
                void *mode=InvokeObject(calls,calls.callObject(configuration,"currentMode"),
                    "_copyWithOverrideSize:scale:refreshRate:",{Arg(physical),Arg(scale),Arg(rate)});
                if (mode) {
                    void *copy=InvokeObject(calls,configuration,
                        "copyWithOverrideMode:pixelSize:nativeBounds:",{Arg(mode),Arg(physical),Arg(bounds)});
                    calls.callObject(mode,"release");
                    if (copy) {
                        const auto size=Size(calls,copy,"pixelSize");
                        const auto geometry=Rect(calls,copy,"bounds");
                        auto *display=calls.callObject(copy,"CADisplay");
                        const auto pointScale=Number(calls,copy,"pointScale");
                        const auto copyRate=Number(calls,copy,"refreshRate");
                        const bool usable=display && equal(size.width,width) && equal(size.height,height) &&
                            equal(geometry.size.width,logical.width) && equal(geometry.size.height,logical.height) &&
                            equal(pointScale,scale) && std::isfinite(copyRate) && copyRate>0;
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay",
                            "Native display override usable=%{public}d CADisplay=%{public}p scale=%{public}.3f rate=%{public}.1f hostHz=%{public}u bounds=%{public}.3fx%{public}.3f",
                            int(usable),display,pointScale,copyRate,hz,geometry.size.width,geometry.size.height);
                        if (usable) {
                            calls.callObject(configuration,"release");
                            if (validOut) *validOut=true;
                            return copy;
                        }
                        calls.callObject(copy,"release");
                    }
                }
            }
            if (mainDisplay) {
                // CA::Display carries no geometry until the CAS transport
                // handshakes, so initWithCADisplay: yields a live CADisplay
                // whose pixel data is empty. The virtual fallback has the
                // geometry but its CADisplay property is nil, which leaves
                // spring-animation timing without a display source (the
                // UIViewSpringAnimationBehaviorSettings retry storm). Merge
                // the host geometry into the CADisplay-backed configuration
                // through its mutable copy so both are present at once.
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay",
                    "Hybrid attempt on config=%{public}p mainDisplay=%{public}p",configuration,mainDisplay);
                // FBSDisplayConfiguration does not implement mutableCopy
                // (faults in doesNotRecognizeSelector). Use the same
                // immutability-flag technique that proved out for scene
                // settings: flip the _mutable ivar, call the setters
                // directly, then restore the flag.
                bool patched=false;
                {
                    using CopyIvars = void **(*)(void *, unsigned int *);
                    using IvarName = const char *(*)(void *);
                    using IvarGetOffset = long (*)(void *);
                    auto copyIvars = reinterpret_cast<CopyIvars>(GuestObjcRuntimeSymbol("_class_copyIvarList"));
                    auto ivarName = reinterpret_cast<IvarName>(GuestObjcRuntimeSymbol("_ivar_getName"));
                    auto ivarGetOffset = reinterpret_cast<IvarGetOffset>(GuestObjcRuntimeSymbol("_ivar_getOffset"));
                    unsigned char *flag = nullptr;
                    if (copyIvars && ivarName && ivarGetOffset) {
                        void *searchClass = calls.getObjectClass(configuration);
                        for (int depth = 0; searchClass && !flag && depth < 6; ++depth) {
                            unsigned int count = 0;
                            void **ivars = copyIvars(searchClass, &count);
                            for (unsigned int i = 0; ivars && i < count; ++i) {
                                const char *name = ivarName(ivars[i]);
                                if (name && std::strcmp(name, "_mutable") == 0) {
                                    flag = reinterpret_cast<unsigned char *>(
                                        reinterpret_cast<uintptr_t>(configuration) + ivarGetOffset(ivars[i]));
                                    break;
                                }
                            }
                            searchClass = reinterpret_cast<void *(*)(void *)>(
                                GuestObjcRuntimeSymbol("_class_getSuperclass"))(searchClass);
                        }
                    }
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay",
                        "Hybrid mutable flag=%{public}p",reinterpret_cast<void *>(flag));
                    if (flag) {
                        const unsigned char previous = *flag;
                        *flag = 1;
                        const hm::graphics::CGSize hybridPixels{double(width),double(height)};
                        const hm::graphics::CGSize hybridLogical{width/scale,height/scale};
                        const hm::graphics::CGRect hybridBounds{{0,0},hybridLogical};
                        const double hybridScale=scale, hybridRate=double(hz);
                        struct Setter { const char *name; Argument argument; };
                        const Setter setters[] = {
                            {"_setPixelSize:", Arg(hybridPixels)}, {"setPixelSize:", Arg(hybridPixels)},
                            {"_setNativeBounds:", Arg(hybridBounds)}, {"setNativeBounds:", Arg(hybridBounds)},
                            {"_setBounds:", Arg(hybridBounds)}, {"setBounds:", Arg(hybridBounds)},
                            {"_setPointScale:", Arg(hybridScale)}, {"setPointScale:", Arg(hybridScale)},
                            {"_setRefreshRate:", Arg(hybridRate)}, {"setRefreshRate:", Arg(hybridRate)},
                        };
                        sigjmp_buf patchJump;
                        auto *previousPatchProbe = activeProbe;
                        if (sigsetjmp(patchJump, 1) == 0) {
                            activeProbe = &patchJump;
                            for (const auto &candidate : setters)
                                if (calls.lookup(configuration, candidate.name))
                                    InvokeVoid(calls, configuration, candidate.name, {candidate.argument});
                            activeProbe = previousPatchProbe;
                            patched = true;
                        } else {
                            activeProbe = previousPatchProbe;
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosDisplay",
                                "Hybrid setter faulted pc=0x%{public}llx",
                                (unsigned long long)uiSnapshot.faultPc);
                        }
                        const auto mergedPixels=Size(calls,configuration,"pixelSize");
                        const auto mergedBounds=Rect(calls,configuration,"bounds");
                        const double mergedScale=Number(calls,configuration,"pointScale"),
                            mergedRate=Number(calls,configuration,"refreshRate");
                        const auto close=[](double a,double b){return std::isfinite(a)&&std::abs(a-b)<0.001;};
                        const bool mergedValid=patched&&close(mergedPixels.width,width)&&close(mergedPixels.height,height)&&
                            close(mergedBounds.size.width,hybridLogical.width)&&close(mergedBounds.size.height,hybridLogical.height)&&
                            close(mergedScale,scale)&&close(mergedRate,double(hz));
                        OH_LOG_Print(LOG_APP,mergedValid?LOG_INFO:LOG_WARN,0x484d,"HarmoniosDisplay",
                            "Hybrid config=%{public}p pixels=%{public}.1fx%{public}.1f bounds=%{public}.3fx%{public}.3f scale=%{public}.3f rate=%{public}.1f valid=%{public}d CADisplay=%{public}p",
                            configuration,mergedPixels.width,mergedPixels.height,
                            mergedBounds.size.width,mergedBounds.size.height,mergedScale,mergedRate,
                            mergedValid?1:0,calls.callObject(configuration,"CADisplay"));
                        if (mergedValid) {
                            // Keep the flag flipped only while editing; the
                            // configuration stays an immutable snapshot for
                            // the rest of the scene lifetime.
                            *flag = previous;
                            if (validOut) *validOut=true;
                            return configuration;
                        }
                        *flag = previous;
                    }
                }
            }
            calls.callObject(configuration,"release");
        }
    }
    void *prototype=calls.callObjects(configClass,"_virtualDisplayConfigurationWithIdentifier:",name);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay", "Virtual prototype=%{public}p class=%{public}p",prototype,configClass);
    if (!prototype) return nullptr;
    const hm::graphics::CGSize logical{width/scale,height/scale},pixels{double(width),double(height)},overscan{0,0};
    const hm::graphics::CGRect bounds{{0,0},logical};
    const double rate=hz,latency=Number(calls,prototype,"latency");
    void *originalMode=calls.callObject(prototype,"currentMode");
    void *mode=InvokeObject(calls,originalMode,"_copyWithOverrideSize:scale:refreshRate:",
        {Arg(logical),Arg(scale),Arg(rate)});
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay", "Virtual mode original=%{public}p copied=%{public}p",originalMode,mode);
    if (!mode) return nullptr;
    void *identity=calls.callObject(prototype,"identity");
    void *density=calls.callObject(prototype,"pixelDensity");
    void *otherModes=calls.callObject(calls.getClass("NSSet"),"set");
    const uint32_t seed=1;
    const bool comparable=true,cloning=false,overscanned=false;
    const int64_t tags=calls.callCount(prototype,"tags"),compensation=calls.callCount(prototype,"overscanCompensation"),validityCheck=1;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay", "Prototype tags=%{public}lld description=%{public}s",(long long)tags,(const char*)calls.callObject(calls.callObject(prototype,"description"),"UTF8String"));
    void *configuration=InvokeObject(calls,calls.callObject(configClass,"alloc"),
        "_initWithIdentity:hardwareIdentifier:name:deviceName:seed:comparable:tags:currentMode:preferredMode:otherModes:cloningSupported:overscanned:overscanCompensation:safeOverscanRatio:pixelSize:nativeBounds:bounds:pixelDensity:latency:originatingConfiguration:validityCheck:",
        {Arg(identity),Arg(name),Arg(name),Arg(name),Arg(seed),Arg(comparable),Arg(tags),
         Arg(mode),Arg(mode),Arg(otherModes),Arg(cloning),Arg(overscanned),Arg(compensation),
         Arg(overscan),Arg(pixels),Arg(bounds),Arg(bounds),Arg(density),Arg(latency),Arg(prototype),Arg(validityCheck)});
    calls.callObject(mode,"release");
    if (!configuration) return nullptr;
    const auto actualPixels=Size(calls,configuration,"pixelSize");
    const auto actualBounds=Rect(calls,configuration,"bounds");
    const double actualScale=Number(calls,configuration,"pointScale"),actualRate=Number(calls,configuration,"refreshRate");
    const auto equal=[](double a,double b){return std::isfinite(a)&&std::abs(a-b)<0.001;};
    const bool valid=equal(actualPixels.width,width)&&equal(actualPixels.height,height)&&
        equal(actualBounds.size.width,logical.width)&&equal(actualBounds.size.height,logical.height)&&
        equal(actualScale,scale)&&equal(actualRate,rate);
    OH_LOG_Print(LOG_APP,valid?LOG_INFO:LOG_ERROR,0x484d,"HarmoniosDisplay",
        "Host virtual display id=%{public}llu config=%{public}p pixels=%{public}.1fx%{public}.1f bounds=%{public}.3fx%{public}.3f scale=%{public}.3f rate=%{public}.1f valid=%{public}d CADisplay=%{public}p",
        (unsigned long long)displayId,configuration,actualPixels.width,actualPixels.height,
        actualBounds.size.width,actualBounds.size.height,actualScale,actualRate,valid,
        calls.callObject(configuration,"CADisplay"));
    if (!valid) {
        calls.callObject(configuration,"release");
        return nullptr;
    }
    if (validOut) *validOut=true;
    return configuration;
}

bool EnsureGuestDisplayConfiguration(GuestSceneCalls &calls, void *screen)
{
    void *existing=screen?calls.callObject(screen,"displayConfiguration"):nullptr;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay", "Ensure screen=%{public}p existing=%{public}p",screen,existing);
    if (!screen) return false;
    if (existing) return true;
    bool valid=false;
    void *configuration=CreateGuestDisplayConfiguration(calls,&valid);
    if (!configuration) return false;
    calls.callObjects(screen,"setDisplayConfiguration:",configuration);
    if (!CurrentSession().exceptionObserverInstalled) InstallExceptionObserver();
    calls.callObject(configuration,"release");
    return valid && calls.callObject(screen,"displayConfiguration");
}
}
#endif
