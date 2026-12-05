#include "scene.h"
#if defined(__aarch64__)
#ifdef HM_HAS_AOT_TARGET
#include "target_image.h"
#endif
#endif

namespace hm::probe {
#if !defined(__aarch64__) || !defined(HM_HAS_AOT_TARGET)
uint64_t GuestObjcRuntimeSymbol(const char *)
{
    return 0;
}
#endif

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
// objc_setExceptionPreprocessor takes and returns IA/zero function pointers.
// The matching cache implementation authenticates the old slot and re-signs
// the replacement with its address discriminator. Preserve Foundation's own
// preprocessor and the exception it returns; observe only this diagnostic.


uint64_t GuestObjcRuntimeSymbol(const char *name)
{
    const auto *guest = activeGuest ? activeGuest : CurrentSession().g_activeGuest;
    const auto base = guestBegin ? guestBegin : CurrentSession().g_guestBegin;
    if (!guest || !base || std::memcmp(guest->base + 88, HM_TARGET_OBJC_CACHE_UUID, 16)) return 0;
    for (size_t i = 0; i < HM_TARGET_OBJC_RUNTIME_SYMBOL_COUNT; ++i) {
        const auto &symbol = HM_TARGET_OBJC_RUNTIME_SYMBOLS[i];
        if (!std::strcmp(name, symbol.name)) return base + symbol.offset;
    }
    if (!std::strcmp(name, "_method_setImplementation")) return base + 4394028ULL;
    // UIKit's objc_direct hit-test method is outside the selector table.
    if (!std::strcmp(name, "UITouch.rehitTest")) return base + 0x5ea7010ULL;
    if (!std::strcmp(name, "UIGestureEnvironment.update")) return base + 0x565ea70ULL;
    return 0;
}

// Minimal Objective-C call bridge used by the workspace configuration block.
// The block can be invoked after HmProbeUiScene's local lambdas have gone out
// of scope, so it must not capture those lambdas or host-side C++ objects.
void *CallGuestObject(void *receiver, const char *name, void *a0 = nullptr,
    void *a1 = nullptr, void *a2 = nullptr, void *a3 = nullptr, void *a4 = nullptr)
{
    if (!receiver) return nullptr;
    using RegisterSelector = void *(*)(const char *);
    using GetObjectClass = void *(*)(void *);
    using RespondsToSelector = bool (*)(void *, void *);
    using GetImplementation = void *(*)(void *, void *);
    const auto registerSelector = reinterpret_cast<RegisterSelector>(
        hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_sel_registerName"), 0, 0));
    const auto getObjectClass = reinterpret_cast<GetObjectClass>(
        hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_object_getClass"), 0, 0));
    const auto respondsToSelector = reinterpret_cast<RespondsToSelector>(
        hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_class_respondsToSelector"), 0, 0));
    const auto getImplementation = reinterpret_cast<GetImplementation>(
        hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_class_getMethodImplementation"), 0, 0));
    if (!registerSelector || !getObjectClass || !respondsToSelector || !getImplementation) return nullptr;
    void *methodSelector = reinterpret_cast<void *>(hm_pac_strip_data(
        reinterpret_cast<uint64_t>(registerSelector(name))));
    void *cls = getObjectClass(receiver);
    if (!cls || !respondsToSelector(cls, methodSelector)) return nullptr;
    void *implementation = getImplementation(cls, methodSelector);
    if (!implementation) return nullptr;
    implementation = reinterpret_cast<void *>(hm_pac_sign_pointer(
        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(implementation)), 0, 0));
    using ObjectMethod = void *(*)(void *, void *, void *, void *, void *, void *, void *);
    return reinterpret_cast<ObjectMethod>(implementation)(receiver, methodSelector, a0, a1, a2, a3, a4);
}

void WorkspaceDefinitionInvoke(WorkspaceDefinitionBlock *block, void *definition)
{
    GuestX18Guard x18Guard;
    if (!block || !definition) return;
    void *identity = CallGuestObject(block->identityClass, "identityForIdentifier:", block->uuid);
    CallGuestObject(definition, "setIdentity:", identity);
    CallGuestObject(definition, "setSpecification:", block->specification);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Workspace definition block: definition=%{public}p identity=%{public}p specification=%{public}p",
        definition, identity, block->specification);
}


// This method is installed in the managed guest's private Objective-C cache.
static bool GuestRendersLocally(void *, void *)
{
    GuestX18Guard x18Guard;
    return CurrentSession().logicalPid != 0;
}

bool InstallGuestLocalRendering(GuestSceneCalls &calls)
{
    if (!CurrentSession().logicalPid || !hm_guest_pac_is_stripped()) return false;
    void *applicationClass = calls.getClass("UIApplication");
    if (!applicationClass) return false;

    using GetMethod = void *(*)(void *, void *);
    using SetImplementation = void *(*)(void *, void *);
    const auto getMethod = reinterpret_cast<GetMethod>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto setImplementation = reinterpret_cast<SetImplementation>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!getMethod || !setImplementation) return false;

    void *selector = calls.selector("rendersLocally");
    void *method = getMethod(calls.getObjectClass(applicationClass), selector);
    if (!method) return false;
    setImplementation(method, reinterpret_cast<void *>(GuestRendersLocally));
    const bool rendersLocally = calls.callCount(applicationClass, "rendersLocally") != 0;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "UIKit local rendering: guest=%{public}llu rendersLocally=%{public}d",
        (unsigned long long)CurrentSession().logicalPid, rendersLocally);
    return rendersLocally;
}

struct SceneSettingsBlock {
    void *isa;
    uint32_t flags, reserved;
    void (*invoke)(SceneSettingsBlock *, void *, void *);
    WorkspaceBlockDescriptor *descriptor;
    int32_t value;
};

static void SetGuestVisibility(SceneSettingsBlock *block, void *settings, void *)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    using SetBool = void (*)(void *, void *, bool);
    auto set = [&](const char *name, bool value) {
        if (auto imp = calls.lookup(settings, name))
            reinterpret_cast<SetBool>(imp)(settings, calls.selector(name), value);
    };
    set("setForeground:", block->value != 0);
    set("setOccluded:", block->value == 0);
}

static void SetGuestInterfaceStyle(SceneSettingsBlock *block, void *settings, void *)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    constexpr auto name = "setUserInterfaceStyle:";
    if (auto setter = calls.lookup(settings, name)) {
        using Setter = void (*)(void *, void *, int64_t);
        reinterpret_cast<Setter>(setter)(settings, calls.selector(name), block->value);
    }
}

static void *UpdateGuestSceneSettings(GuestSceneCalls &calls, void *scene, int32_t value,
    void (*update)(SceneSettingsBlock *, void *, void *))
{
    using Dlsym = void *(*)(void *, const char *);
    const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
    if (!dlsym || !calls.lookup(scene, "updateSettings:")) return nullptr;
    void *isa = dlsym(reinterpret_cast<void *>(intptr_t(-2)), "_NSConcreteStackBlock");
    if (!isa) return nullptr;
    WorkspaceBlockDescriptor descriptor {0, sizeof(SceneSettingsBlock)};
    SceneSettingsBlock block {isa, 0, 0, update, &descriptor, value};
    calls.callObjects(scene, "updateSettings:", &block);
    return calls.callObject(scene, "settings");
}

bool PublishGuestInterfaceStyle(GuestSceneCalls &calls, void *scene, int32_t style)
{
    void *settings = UpdateGuestSceneSettings(calls, scene, style, SetGuestInterfaceStyle);
    const auto readback = calls.callCount(settings, "userInterfaceStyle");
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Guest scene appearance: guest=%{public}llu requested=%{public}d readback=%{public}lu",
        (unsigned long long)CurrentSession().logicalPid, style, readback);
    return calls.lookup(settings, "userInterfaceStyle") && readback == static_cast<unsigned long>(style);
}

bool PublishGuestVisibility(GuestSceneCalls &calls, void *scene, bool visible)
{
    void *settings = UpdateGuestSceneSettings(calls, scene, visible, SetGuestVisibility);
    if (!settings) return false;
    const auto foreground = calls.callCount(settings, "isForeground");
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Guest scene visibility: guest=%{public}llu requested=%{public}d foreground=%{public}lu",
        (unsigned long long)CurrentSession().logicalPid, visible, foreground);
    return calls.lookup(settings, "isForeground") && bool(foreground) == visible;
}

bool IsLocalHidClient(void *token)
{
    if (!token) return false;
    using ObjectClass = void *(*)(void *);
    using Selector = void *(*)(const char *);
    using GetImp = void *(*)(void *, void *);
    const auto objectClass = reinterpret_cast<ObjectClass>(GuestObjcRuntimeSymbol("_object_getClass"));
    const auto selector = reinterpret_cast<Selector>(GuestObjcRuntimeSymbol("_sel_registerName"))("pid");
    const auto imp = reinterpret_cast<GetImp>(GuestObjcRuntimeSymbol("_class_getMethodImplementation"))(objectClass(token), selector);
    using Pid = int32_t (*)(void *, void *);
    return imp && reinterpret_cast<Pid>(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(imp)))(token, selector) == static_cast<int32_t>(CurrentSession().logicalPid ? CurrentSession().logicalPid : getpid());
}
void *AppleHidManagerForClient(void *, void *, void *token)
{
    return IsLocalHidClient(token) ? reinterpret_cast<void *>(CurrentSession().appleHidDeliveryManager.load(std::memory_order_acquire)) : nullptr;
}
void *AppleHidObserverForClient(void *, void *, void *token)
{
    if (!IsLocalHidClient(token)) return nullptr;
    auto *manager = reinterpret_cast<void *>(CurrentSession().appleHidDeliveryManager.load(std::memory_order_acquire));
    return CallGuestObject(manager,"observerService");
}

// UIKit asks for backboardd's fixed Mach name. Our two services live in a
// guest-owned ManualSession domain, so resolve these names to the real local
// listener endpoints while leaving Apple's client/serialization code intact.
static void *LocalHidEndpoint(void *self, void *cmd, void *mach, void *service, void *instance)
{
    GuestSceneCalls calls;
    const auto *machName = static_cast<const char *>(calls.callObject(mach,"UTF8String"));
    const auto *serviceName = static_cast<const char *>(calls.callObject(service,"UTF8String"));
    auto &session = CurrentSession();
    if (machName && serviceName && !std::strcmp(machName,"com.apple.backboard.hid-services.xpc") && !instance) {
        void *server = nullptr;
        if (!std::strcmp(serviceName,"BKHIDEventDeliveryManager"))
            server = reinterpret_cast<void *>(session.appleHidManagerServer.load(std::memory_order_acquire));
        else if (!std::strcmp(serviceName,"BKHIDEventDeliveryObserver"))
            server = reinterpret_cast<void *>(session.appleHidObserverServer.load(std::memory_order_acquire));
        if (server) {
            auto key = [&](const char *name) { return calls.callObjects(calls.getClass("NSString"),"stringWithUTF8String:",const_cast<char *>(name)); };
            void *domainServer = calls.lookup(server,"domainServiceServer") ? calls.callObject(server,"domainServiceServer") : calls.callObjects(server,"valueForKey:",key("server"));
            void *listener = calls.callObjects(domainServer,"valueForKey:",key("connectionListener"));
            void *endpoint = calls.callObject(listener,"endpoint");
            OH_LOG_Print(LOG_APP,LOG_INFO,0x484d,"HarmoniosScene",
                "Apple HID local endpoint: service=%{public}s server=%{public}p listener=%{public}p endpoint=%{public}p",serviceName,server,listener,endpoint);
            if (endpoint) return endpoint;
        }
    }
    const auto original = session.appleHidOriginalEndpointImp.load(std::memory_order_acquire);
    using Endpoint = void *(*)(void *,void *,void *,void *,void *);
    return original ? reinterpret_cast<Endpoint>(hm_pac_sign_pointer(hm_pac_strip_instruction(original),0,0))(self,cmd,mach,service,instance) : nullptr;
}

void *CreateAppleHidDeliveryManager(GuestSceneCalls &calls)
{
    auto &session = CurrentSession();
    if (auto existing = session.appleHidDeliveryManager.load(std::memory_order_acquire))
        return reinterpret_cast<void *>(existing);
    if (!session.appleHidDomainRegistration.load(std::memory_order_acquire)) {
        // The host application is not backboardd. Declare only the two local
        // services implemented below, using BoardServices' own domain parser
        // and registration lifetime. Never alter the guest's Info.plist.
        // Dynamic domains use BoardServices' in-process registration rather
        // than claiming backboardd's fixed system Mach service name.
        static constexpr char domains[] = R"({"BKSHIDServices":{"Start":"ManualSession","Services":{"BKHIDEventDeliveryManager":{},"BKHIDEventDeliveryObserver":{}}}})";
        void *text=calls.callObjects(calls.getClass("NSString"),"stringWithUTF8String:",const_cast<char *>(domains));
        void *data=calls.callObjects(text,"dataUsingEncoding:",reinterpret_cast<void *>(4));
        void *plist=calls.callObjects(calls.getClass("NSJSONSerialization"),"JSONObjectWithData:options:error:",data);
        void *registration=calls.callObjects(calls.getClass("BSServicesConfiguration"),"registerDynamicDomainsFromPlist:",plist);
        void *configuration=calls.callObject(registration,"configuration");
        void *identifier=calls.callObjects(calls.getClass("NSString"),"stringWithUTF8String:",const_cast<char *>("BKSHIDServices"));
        void *domain=calls.callObjects(configuration,"domainForIdentifier:",identifier);
        OH_LOG_Print(LOG_APP,LOG_INFO,0x484d,"HarmoniosScene",
            "Apple HID local domain: registration=%{public}p configuration=%{public}p domain=%{public}p",registration,configuration,domain);
        if(!registration || !domain) {
            calls.callObject(registration,"invalidate");
            return nullptr;
        }
        calls.callObject(registration,"retain");
        session.appleHidDomainRegistration.store(reinterpret_cast<uint64_t>(registration),std::memory_order_release);
        void *activation=calls.callObjects(calls.getClass("BSServicesConfiguration"),"activateManualDomain:",identifier);
        if(!activation) {
            calls.callObject(registration,"invalidate");
            calls.callObject(registration,"release");
            session.appleHidDomainRegistration.store(0,std::memory_order_release);
            return nullptr;
        }
        calls.callObject(activation,"retain");
        session.appleHidDomainActivation.store(reinterpret_cast<uint64_t>(activation),std::memory_order_release);
    }
    // This cache explicitly traps in BKHIDEventDeliveryManager's default init.
    // Use Apple's observer server/service and its designated manager initializer;
    // do not skip that assertion and later poison the client singleton lock.
    using AllocateClass = void *(*)(void *, const char *, size_t);
    using RegisterClass = void (*)(void *);
    using AddMethod = bool (*)(void *, void *, void *, const char *);
    void *providerClass = calls.getClass("HarmoniosHIDLocalClientProvider");
    if (!providerClass) {
        providerClass = reinterpret_cast<AllocateClass>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"))(
            calls.getClass("NSObject"),"HarmoniosHIDLocalClientProvider",0);
        const auto add = reinterpret_cast<AddMethod>(GuestObjcRuntimeSymbol("_class_addMethod"));
        if (!providerClass || !add(providerClass,calls.selector("deliveryManagerForAuditToken:"),
                reinterpret_cast<void *>(AppleHidManagerForClient),"@24@0:8@16") ||
            !add(providerClass,calls.selector("permittedRuleChangeMaskForAuditToken:"),
                reinterpret_cast<void *>(AppleHidPermittedRules),"Q24@0:8@16") ||
            !add(providerClass,calls.selector("deliveryObserverServiceForAuditToken:"),
                reinterpret_cast<void *>(AppleHidObserverForClient),"@24@0:8@16")) return nullptr;
        reinterpret_cast<RegisterClass>(GuestObjcRuntimeSymbol("_objc_registerClassPair"))(providerClass);
    }
    void *provider = calls.callObject(calls.callObject(providerClass,"alloc"),"init");
    void *server = calls.callObjects(calls.callObject(calls.getClass("BKHIDEventDeliveryObserverServer"),"alloc"),
        "initWithDeliveryObserverServiceProvider:",provider);
    void *observer = server ? calls.callObjects(calls.callObject(calls.getClass("BKHIDEventDeliveryObserverService"),"alloc"),
        "initWithServer:",server) : nullptr;
    void *manager = observer ? calls.callObjects(calls.callObject(calls.getClass("BKHIDEventDeliveryManager"),"alloc"),
        "initWithObserverService:",observer) : nullptr;
    OH_LOG_Print(LOG_APP,LOG_INFO,0x484d,"HarmoniosScene",
        "Apple HID designated init: provider=%{public}p observerServer=%{public}p observer=%{public}p manager=%{public}p",
        provider,server,observer,manager);
    if (!manager) return nullptr;
    // The provider is weakly referenced by Apple's incoming handler. Keep all
    // published endpoints with their guest owner, not in a process-wide slot.
    session.appleHidObserverProvider.store(reinterpret_cast<uint64_t>(provider),std::memory_order_release);
    session.appleHidObserverServer.store(reinterpret_cast<uint64_t>(server),std::memory_order_release);
    session.appleHidDeliveryManager.store(reinterpret_cast<uint64_t>(manager),std::memory_order_release);
    calls.callObject(server,"activate");
    if (!session.appleHidOriginalEndpointImp.load(std::memory_order_acquire)) {
        using GetMethod = void *(*)(void *,void *);
        using SetImp = void *(*)(void *,void *);
        const auto getMethod = reinterpret_cast<GetMethod>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
        const auto setImp = reinterpret_cast<SetImp>(GuestObjcRuntimeSymbol("_method_setImplementation"));
        void *method = getMethod(calls.getObjectClass(calls.getClass("BSServiceConnectionEndpoint")),calls.selector("endpointForMachName:service:instance:"));
        if (method) session.appleHidOriginalEndpointImp.store(reinterpret_cast<uint64_t>(setImp(method,reinterpret_cast<void *>(LocalHidEndpoint))),std::memory_order_release);
    }
    return manager;
}
uint64_t AppleHidPermittedRules(void *, void *, void *token)
{
    // iOS 27 submitRuleChanges: consumes bits 0..8. The in-process server
    // accepts only this guest's audit identity; other clients get no rules.
    return IsLocalHidClient(token) ? 0x1ff : 0;
}

void DumpGuestConnectionClass(const char *name)
{
    using GetClass = void *(*)(const char *);
    using ObjectClass = void *(*)(void *);
    using CopyMethods = void **(*)(void *, unsigned *);
    using MethodName = void *(*)(void *);
    using MethodImp = uint64_t (*)(void *);
    using GuestFree = void (*)(void *);
    const auto getClass = reinterpret_cast<GetClass>(GuestObjcRuntimeSymbol("_objc_getClass"));
    const auto objectClass = reinterpret_cast<ObjectClass>(GuestObjcRuntimeSymbol("_object_getClass"));
    const auto copyMethods = reinterpret_cast<CopyMethods>(GuestObjcRuntimeSymbol("_class_copyMethodList"));
    const auto methodName = reinterpret_cast<MethodName>(GuestObjcRuntimeSymbol("_method_getName"));
    const auto methodImp = reinterpret_cast<MethodImp>(GuestObjcRuntimeSymbol("_method_getImplementation"));
    const auto freeMethods = reinterpret_cast<GuestFree>(GuestObjcRuntimeSymbol("_free"));
    void *cls = getClass(name);
    if (!cls) return;
    for (unsigned meta = 0; meta < 2; ++meta) {
        unsigned count = 0;
        auto **methods = copyMethods(meta ? objectClass(cls) : cls, &count);
        if (!methods) continue;
        for (unsigned i = 0; i < count && i < 2048; ++i) {
            char selector[192] {};
            const auto address = hm_pac_strip_data(reinterpret_cast<uint64_t>(methodName(methods[i])));
            for (size_t n = 0; n + 1 < sizeof(selector); ++n) {
                if (hm_guest_copy_in(activeGuest, address + n,
                        reinterpret_cast<uint8_t *>(selector + n), 1) || !selector[n]) break;
            }
            if (!std::strstr(selector, "onnect") && !std::strstr(selector, "lient") &&
                !std::strstr(selector, "ervice") && !std::strstr(selector, "ndpoint") &&
                !std::strstr(selector, "nitialize") && !std::strstr(selector, "init") &&
                !std::strstr(selector, "ontext") && !std::strstr(selector, "actory") &&
                !std::strstr(selector, "shared") && !std::strstr(selector, "ctiv") &&
                !std::strstr(selector, "oreground")) continue;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosConnection",
                "%{public}s %{public}s%{public}s cache+0x%{public}llx", name, meta ? "+" : "-", selector,
                (unsigned long long)(hm_pac_strip_instruction(methodImp(methods[i])) - guestBegin));
        }
        freeMethods(methods);
    }
}

void RestoreExceptionObserver()
{
    if (!CurrentSession().exceptionObserverInstalled) return;
    using SetPreprocessor = uint64_t (*)(uint64_t);
    reinterpret_cast<SetPreprocessor>(GuestObjcRuntimeSymbol("_objc_setExceptionPreprocessor"))(CurrentSession().previousExceptionPreprocessor);
    CurrentSession().exceptionObserverInstalled = false;
}

void *ObserveSceneException(void *exception)
{
    const auto previous = CurrentSession().previousExceptionPreprocessor;
    RestoreExceptionObserver();
    if (previous && hm_pac_strip_instruction(previous) !=
            hm_pac_strip_instruction(reinterpret_cast<uint64_t>(ObserveSceneException))) {
        using Preprocessor = void *(*)(void *);
        exception = reinterpret_cast<Preprocessor>(hm_pac_auth_function(previous))(exception);
    }
    if (!exception) return exception;
    uiSnapshot.exceptionObject = reinterpret_cast<uint64_t>(exception);
    using RegisterSelector = void *(*)(const char *);
    using GetClass = void *(*)(void *);
    using GetImp = uint64_t (*)(void *, void *);
    using Unary = void *(*)(void *, void *);
    auto call = [](void *object, const char *name) -> void * {
        if (!object) return nullptr;
        auto selector = reinterpret_cast<void *>(hm_pac_strip_data(reinterpret_cast<uint64_t>(
            reinterpret_cast<RegisterSelector>(GuestObjcRuntimeSymbol("_sel_registerName"))(name))));
        auto cls = reinterpret_cast<GetClass>(GuestObjcRuntimeSymbol("_object_getClass"))(object);
        auto imp = reinterpret_cast<GetImp>(GuestObjcRuntimeSymbol("_class_getMethodImplementation"))(cls, selector);
        return imp ? reinterpret_cast<Unary>(hm_pac_auth_function(imp))(object, selector) : nullptr;
    };
    auto copy = [&](const char *property, char *output, size_t capacity) {
        const auto text = reinterpret_cast<uint64_t>(call(call(exception, property), "UTF8String"));
        for (size_t n = 0; text && n + 1 < capacity; ++n) {
            uint8_t byte = 0;
            if (hm_guest_copy_in(activeGuest, text + n, &byte, 1) || !byte) break;
            output[n] = byte >= 32 || byte == '\n' ? static_cast<char>(byte) : '?';
        }
    };
    uint64_t frame = reinterpret_cast<uint64_t>(__builtin_frame_address(0));
    while (uiSnapshot.exceptionFrameCount < std::size(uiSnapshot.exceptionFrames)) {
        uint64_t record[2];
        if ((frame & 15) || hm_guest_copy_in(activeGuest, frame,
                reinterpret_cast<uint8_t *>(record), sizeof(record))) break;
        uiSnapshot.exceptionFrames[uiSnapshot.exceptionFrameCount++] = hm_pac_strip_instruction(record[1]);
        const auto next = hm_pac_strip_data(record[0]);
        if (next <= frame) break;
        frame = next;
    }
    copy("name", uiSnapshot.exceptionName, sizeof(uiSnapshot.exceptionName));
    copy("reason", uiSnapshot.exceptionReason, sizeof(uiSnapshot.exceptionReason));
    OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosException",
        "ObserveSceneException: name=%{public}s reason=%{public}s",
        uiSnapshot.exceptionName, uiSnapshot.exceptionReason);
    std::ostringstream observedFrames;
    for (size_t index=0;index<uiSnapshot.exceptionFrameCount;++index)
        observedFrames << " 0x" << std::hex << uiSnapshot.exceptionFrames[index];
    OH_LOG_Print(LOG_APP,LOG_ERROR,0x484d,"HarmoniosException",
        "Exception frames:%{public}s",observedFrames.str().c_str());

    if (activeProbe && inspectingUiSnapshot && CurrentSession().sceneEventCallbacks.load()==0) {
        RestoreExceptionObserver();
        siglongjmp(*activeProbe, 1);
    }
    return exception;
}

void InstallExceptionObserver()
{
    if (CurrentSession().exceptionObserverInstalled) return;
    using SetPreprocessor = uint64_t (*)(uint64_t);
    const auto observer = hm_pac_sign_pointer(reinterpret_cast<uint64_t>(ObserveSceneException), 0, 0);
    CurrentSession().previousExceptionPreprocessor = reinterpret_cast<SetPreprocessor>(GuestObjcRuntimeSymbol("_objc_setExceptionPreprocessor"))(observer);
    CurrentSession().exceptionObserverInstalled = true;
}
#endif

extern "C" uint32_t hm_process_core_animation_port(void *process);

void SceneDelegateWillConnectOnMain(void *context)
{
#if defined(__aarch64__)
    auto *call = static_cast<SceneDelegateCall *>(context);
    using RegisterSelector = void *(*)(const char *);
    using GetObjectClass = void *(*)(void *);
    using GetMethodImplementation = void *(*)(void *, void *);
    const auto registerSelector = reinterpret_cast<RegisterSelector>(GuestObjcRuntimeSymbol("_sel_registerName"));
    const auto getObjectClass = reinterpret_cast<GetObjectClass>(GuestObjcRuntimeSymbol("_object_getClass"));
    const auto getImplementation = reinterpret_cast<GetMethodImplementation>(GuestObjcRuntimeSymbol("_class_getMethodImplementation"));
    void *selector = registerSelector("scene:willConnectToSession:options:");
    selector = reinterpret_cast<void *>(hm_pac_strip_data(reinterpret_cast<uint64_t>(selector)));
    void *implementation = getImplementation(getObjectClass(call->delegate), selector);
    if (!implementation) return;
    implementation = reinterpret_cast<void *>(hm_pac_sign_pointer(
        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(implementation)), 0, 0));
    using Method = void (*)(void *, void *, void *, void *, void *);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "SceneDelegateWillConnectOnMain entry");
    reinterpret_cast<Method>(implementation)(call->delegate, selector, call->scene, call->session, call->options);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "SceneDelegateWillConnectOnMain returned");
    if (call->done) call->done->store(true, std::memory_order_release);
    if (call->returnJump) siglongjmp(*call->returnJump, 1);
#endif
}

} // namespace hm::probe
