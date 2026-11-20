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
    return 0;
    // UIKit's objc_direct hit-test method is outside the selector table.
    if (!std::strcmp(name, "UITouch.rehitTest")) return base + 0x5ea7010ULL;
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
    if (!block || !definition) return;
    void *identity = CallGuestObject(block->identityClass, "identityForIdentifier:", block->uuid);
    CallGuestObject(definition, "setIdentity:", identity);
    CallGuestObject(definition, "setSpecification:", block->specification);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Workspace definition block: definition=%{public}p identity=%{public}p specification=%{public}p",
        definition, identity, block->specification);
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
    if (inspectingUiSnapshot) RestoreExceptionObserver();
    if (previous) {
        using Preprocessor = void *(*)(void *);
        exception = reinterpret_cast<Preprocessor>(hm_pac_auth_function(previous))(exception);
    }
    if (!inspectingUiSnapshot || !exception) return exception;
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
    if (activeProbe && inspectingUiSnapshot) {
        RestoreExceptionObserver();
        siglongjmp(*activeProbe, 1);
    }
    return exception;
}

void InstallExceptionObserver()
{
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
