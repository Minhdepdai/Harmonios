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
uint64_t previousExceptionPreprocessor = 0;
bool exceptionObserverInstalled = false;
thread_local bool exceptionObservationActive = false;

uint64_t GuestObjcRuntimeSymbol(const char *name)
{
    const auto *guest = activeGuest ? activeGuest : g_activeGuest;
    const auto base = guestBegin ? guestBegin : g_guestBegin;
    if (!guest || !base || std::memcmp(guest->base + 88, HM_TARGET_OBJC_CACHE_UUID, 16)) return 0;
    for (size_t i = 0; i < HM_TARGET_OBJC_RUNTIME_SYMBOL_COUNT; ++i) {
        const auto &symbol = HM_TARGET_OBJC_RUNTIME_SYMBOLS[i];
        if (!std::strcmp(name, symbol.name)) return base + symbol.offset;
    }
    if (!std::strcmp(name, "_method_setImplementation")) return base + 4394028ULL;
    return 0;
}

// Minimal Objective-C call bridge used by the workspace configuration block.
// The block can be invoked after HmProbeUiScene's local lambdas have gone out
// of scope, so it must not capture those lambdas or host-side C++ objects.
void *CallGuestObject(void *receiver, const char *name, void *a0 = nullptr,
    void *a1 = nullptr, void *a2 = nullptr, void *a3 = nullptr, void *a4 = nullptr,
    void *a5 = nullptr, void *a6 = nullptr)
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
    using ObjectMethod = void *(*)(void *, void *, void *, void *, void *, void *, void *, void *, void *);
    return reinterpret_cast<ObjectMethod>(implementation)(receiver, methodSelector, a0, a1, a2, a3, a4, a5, a6);
}

void *CreateCurrentProcessIdentity()
{
    using GetClass = void *(*)(const char *);
    const auto getClass = reinterpret_cast<GetClass>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_objc_getClass"), 0, 0));
    if (!getClass) return nullptr;
    auto *stringClass = getClass("NSString");
    auto *jobLabel = CallGuestObject(stringClass, "stringWithUTF8String:",
        const_cast<char *>("com.apple.SpringBoard"));
    auto *identityClass = getClass("RBSProcessIdentity");
    auto logIdentity = [&](void *value, const char *kind) {
        if (!value) return;
        int32_t pid = 0;
        uint64_t description = 0;
        hm_guest_copy_in(activeGuest, reinterpret_cast<uintptr_t>(value) + 0x28,
            reinterpret_cast<uint8_t *>(&pid), sizeof(pid));
        hm_guest_copy_in(activeGuest, reinterpret_cast<uintptr_t>(value) + 0x10,
            reinterpret_cast<uint8_t *>(&description), sizeof(description));
        const auto *text = description ? reinterpret_cast<const char *>(
            CallGuestObject(reinterpret_cast<void *>(description), "UTF8String")) : nullptr;
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
            "RBS factory %{public}s value=0x%{public}llx pid=%{public}d description=0x%{public}llx text=%{public}s",
            kind, reinterpret_cast<unsigned long long>(value), pid,
            (unsigned long long)description, text ? text : "(null)");
    };
    auto *identity = CallGuestObject(identityClass,
        "identityForLaunchdJobLabel:isMultiInstance:pid:auid:", jobLabel, reinterpret_cast<void *>(1),
        reinterpret_cast<void *>(static_cast<uintptr_t>(getpid())),
        reinterpret_cast<void *>(static_cast<uintptr_t>(501)));
    logIdentity(identity, "launchd");
    if (identity) return identity;
    auto *bundleIdentifier = CallGuestObject(stringClass, "stringWithUTF8String:",
        const_cast<char *>("com.apple.springboard"));
    identity = CallGuestObject(identityClass,
        "identityForEmbeddedApplicationIdentifier:jobLabel:auid:platform:", bundleIdentifier, jobLabel,
        reinterpret_cast<void *>(static_cast<uintptr_t>(501)),
        reinterpret_cast<void *>(static_cast<uintptr_t>(2)));
    logIdentity(identity, "embedded");
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
        "RBS factory arguments jobLabel=0x%{public}llx bundleID=0x%{public}llx",
        reinterpret_cast<unsigned long long>(jobLabel), reinterpret_cast<unsigned long long>(bundleIdentifier));
    return identity;
}

void DumpGuestConnectionClass(const char *name);

void *CreateCurrentProcessHandle()
{
    using GetClass = void *(*)(const char *);
    const auto getClass = reinterpret_cast<GetClass>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_objc_getClass"), 0, 0));
    if (!getClass) return nullptr;
    auto *identity = CreateCurrentProcessIdentity();
    auto *identifier = CallGuestObject(getClass("RBSProcessIdentifier"), "identifierWithPid:",
        reinterpret_cast<void *>(static_cast<uintptr_t>(getpid())));
    auto *instance = CallGuestObject(getClass("RBSProcessInstance"),
        "instanceWithIdentifier:identity:", identifier, identity);
    auto *handle = CallGuestObject(getClass("RBSProcessHandle"), "alloc");
    auto *auditToken = CallGuestObject(getClass("BSAuditToken"), "tokenForCurrentProcess");
    auto *executablePath = CallGuestObject(getClass("NSString"), "stringWithUTF8String:",
        const_cast<char *>("/System/Library/CoreServices/SpringBoard.app/SpringBoard"));
    return CallGuestObject(handle,
        "initWithInstance:auditToken:bundleData:manageFlags:beforeTranslocationBundlePath:executablePath:cache:",
        instance, auditToken, nullptr, nullptr, nullptr, executablePath, nullptr);
}

void DumpGuestConnectionClass(const char *name);

void LogBoardServicesAssertion(const uint64_t *registers)
{
    if (!registers) return;
    using ObjectClass = void *(*)(void *);
    using ClassName = const char *(*)(void *);
    const auto objectClass = reinterpret_cast<ObjectClass>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_object_getClass"), 0, 0));
    const auto className = reinterpret_cast<ClassName>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_class_getName"), 0, 0));
    for (size_t index : {size_t(19), size_t(20), size_t(22), size_t(25)}) {
        auto *object = reinterpret_cast<void *>(registers[index]);
        if (!object) continue;
        auto *description = CallGuestObject(object, "description");
        const auto *text = description ? reinterpret_cast<const char *>(
            CallGuestObject(description, "UTF8String")) : nullptr;
        const auto *name = objectClass && className ? className(objectClass(object)) : nullptr;
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
            "BoardServices assertion x%{public}zu=0x%{public}llx class=%{public}s description=%{public}s",
            index, reinterpret_cast<unsigned long long>(object), name ? name : "(null)",
            text ? text : "(null)");
    }
    uint64_t endpoint[6] {};
    if (registers[25]) {
        hm_guest_copy_in(activeGuest, registers[25], reinterpret_cast<uint8_t *>(endpoint), sizeof(endpoint));
    }
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
        "BoardServices endpoint flags=0x%{public}llx oneshot=0x%{public}llx target=0x%{public}llx pid=0x%{public}llx xpcEndpoint=0x%{public}llx",
        endpoint[0], endpoint[1], endpoint[2], endpoint[4], endpoint[5]);
    using GetClass = void *(*)(const char *);
    using CopyIvars = void **(*)(void *, unsigned *);
    using IvarName = const char *(*)(void *);
    using IvarOffset = intptr_t (*)(void *);
    using GuestFree = void (*)(void *);
    const auto getClass = reinterpret_cast<GetClass>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_objc_getClass"), 0, 0));
    const auto copyIvars = reinterpret_cast<CopyIvars>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_class_copyIvarList"), 0, 0));
    const auto ivarName = reinterpret_cast<IvarName>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_ivar_getName"), 0, 0));
    const auto ivarOffset = reinterpret_cast<IvarOffset>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_ivar_getOffset"), 0, 0));
    const auto freeIvars = reinterpret_cast<GuestFree>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_free"), 0, 0));
    auto readIvar = [&](uint64_t object, void *cls, const char *name) {
        uint64_t value = 0;
        intptr_t offset = -1;
        if (object && copyIvars && ivarName && ivarOffset && freeIvars) {
            unsigned count = 0;
            if (auto **ivars = copyIvars(cls, &count)) {
                for (unsigned index = 0; index < count && index < 64; ++index) {
                    if (std::strcmp(ivarName(ivars[index]), name)) continue;
                    offset = ivarOffset(ivars[index]);
                    hm_guest_copy_in(activeGuest, object + offset,
                        reinterpret_cast<uint8_t *>(&value), sizeof(value));
                    break;
                }
                freeIvars(ivars);
            }
        }
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
            "BoardServices ivar object=0x%{public}llx %{public}s=0x%{public}llx offset=0x%{public}llx",
            object, name, value, static_cast<unsigned long long>(offset));
        return value;
    };
    if (getClass) {
        auto *domainClass = getClass("BSServiceDomain");
        auto *listenerClass = getClass("BSXPCServiceConnectionListener");
        readIvar(registers[20], domainClass, "_lock_activations");
        readIvar(registers[20], domainClass, "_identifierToService");
        readIvar(registers[20], domainClass, "_specification");
        const auto listener = readIvar(registers[20], domainClass, "_xpcListener");
        readIvar(listener, listenerClass, "_eDesc");
        readIvar(listener, listenerClass, "_lock_listener");
        readIvar(listener, listenerClass, "_lock_endpoint");
        readIvar(listener, listenerClass, "_lock_activated");
        readIvar(listener, listenerClass, "_lock_resumed");
        readIvar(listener, listenerClass, "_isAnonymous");
        readIvar(listener, listenerClass, "_isXPCService");
        DumpGuestConnectionClass("BSServiceDomain");
    }
}

void LogRbsProcessIdentity()
{
    using GetClass = void *(*)(const char *);
    const auto getClass = reinterpret_cast<GetClass>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_objc_getClass"), 0, 0));
    if (!getClass) return;
    DumpGuestConnectionClass("RBSTarget");
    DumpGuestConnectionClass("RBSProcessIdentity");
    DumpGuestConnectionClass("RBSProcessIdentifier");
    uint64_t connection = 0;
    hm_guest_copy_in(activeGuest, guestBegin + 0x66f24e18ULL,
        reinterpret_cast<uint8_t *>(&connection), sizeof(connection));
    uint64_t xpc = 0, handle = 0, handleConnection = 0, state = 0;
    if (connection) {
        hm_guest_copy_in(activeGuest, connection + 0x18, reinterpret_cast<uint8_t *>(&xpc), sizeof(xpc));
        hm_guest_copy_in(activeGuest, connection + 0x38, reinterpret_cast<uint8_t *>(&handle), sizeof(handle));
        hm_guest_copy_in(activeGuest, connection + 0x40, reinterpret_cast<uint8_t *>(&handleConnection), sizeof(handleConnection));
        hm_guest_copy_in(activeGuest, connection + 0x98, reinterpret_cast<uint8_t *>(&state), sizeof(state));
    }
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
        "RBS shared=0x%{public}llx connection=0x%{public}llx handle=0x%{public}llx handleConnection=0x%{public}llx state=0x%{public}llx",
        (unsigned long long)connection, (unsigned long long)xpc, (unsigned long long)handle,
        (unsigned long long)handleConnection, (unsigned long long)state);
    using RegisterSelector = void *(*)(const char *);
    using ObjectClass = void *(*)(void *);
    using GetImplementation = uint64_t (*)(void *, void *);
    const auto registerSelector = reinterpret_cast<RegisterSelector>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_sel_registerName"), 0, 0));
    const auto objectClass = reinterpret_cast<ObjectClass>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_object_getClass"), 0, 0));
    const auto getImplementation = reinterpret_cast<GetImplementation>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_class_getMethodImplementation"), 0, 0));
    auto *identityClass = getClass("RBSProcessIdentity");
    auto *identitySelector = registerSelector("identityOfCurrentProcess");
    const auto identityImplementation = getImplementation(objectClass(identityClass), identitySelector);
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
        "RBS identityOfCurrentProcess class=0x%{public}llx imp=cache+0x%{public}llx",
        reinterpret_cast<unsigned long long>(identityClass),
        (unsigned long long)(hm_pac_strip_instruction(identityImplementation) - guestBegin));
    auto *handleClass = getClass("RBSProcessHandle");
    auto *handleSelector = registerSelector("currentProcess");
    const auto handleImplementation = getImplementation(objectClass(handleClass), handleSelector);
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
        "RBS currentProcess class=0x%{public}llx imp=cache+0x%{public}llx",
        reinterpret_cast<unsigned long long>(handleClass),
        (unsigned long long)(hm_pac_strip_instruction(handleImplementation) - guestBegin));
    auto *targetClass = getClass("RBSTarget");
    const auto targetImplementation = getImplementation(objectClass(targetClass), handleSelector);
    auto *connectionClass = getClass("RBSConnection");
    const auto connectionImplementation = getImplementation(objectClass(connectionClass), registerSelector("sharedInstance"));
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
        "RBS target currentProcess imp=cache+0x%{public}llx connection shared imp=cache+0x%{public}llx",
        (unsigned long long)(hm_pac_strip_instruction(targetImplementation) - guestBegin),
        (unsigned long long)(hm_pac_strip_instruction(connectionImplementation) - guestBegin));
    auto *target = CallGuestObject(targetClass, "currentProcess");
    using ClassName = const char *(*)(void *);
    const auto className = reinterpret_cast<ClassName>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_class_getName"), 0, 0));
    const auto *targetClassName = target ? className(objectClass(target)) : nullptr;
    uint64_t targetWords[10] {};
    if (target) hm_guest_copy_in(activeGuest, reinterpret_cast<uintptr_t>(target),
        reinterpret_cast<uint8_t *>(targetWords), sizeof(targetWords));
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
        "RBS target=0x%{public}llx class=%{public}s +0x38=0x%{public}llx +0x40=0x%{public}llx",
        reinterpret_cast<unsigned long long>(target), targetClassName ? targetClassName : "(null)",
        (unsigned long long)targetWords[7], (unsigned long long)targetWords[8]);
    auto *targetIdentifier = CallGuestObject(target, "processIdentifier");
    auto *targetIdentity = CallGuestObject(target, "processIdentity");
    auto *targetEndpoint = CallGuestObject(target, "endpoint");
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
        "RBS target identifier=0x%{public}llx pid=%{public}d identity=0x%{public}llx endpoint=0x%{public}llx",
        reinterpret_cast<unsigned long long>(targetIdentifier),
        targetIdentifier ? static_cast<int>(reinterpret_cast<uintptr_t>(CallGuestObject(targetIdentifier, "pid"))) : 0,
        reinterpret_cast<unsigned long long>(targetIdentity), reinterpret_cast<unsigned long long>(targetEndpoint));
    auto *currentHandle = CallGuestObject(handleClass, "currentProcess");
    uint64_t identity = 0, legacyHandle = 0, codedHandle = 0;
    int32_t handlePid = 0;
    if (currentHandle) {
        hm_guest_copy_in(activeGuest, reinterpret_cast<uintptr_t>(currentHandle) + 0x38,
            reinterpret_cast<uint8_t *>(&identity), sizeof(identity));
        hm_guest_copy_in(activeGuest, reinterpret_cast<uintptr_t>(currentHandle) + 0x40,
            reinterpret_cast<uint8_t *>(&legacyHandle), sizeof(legacyHandle));
        hm_guest_copy_in(activeGuest, reinterpret_cast<uintptr_t>(currentHandle) + 0x20,
            reinterpret_cast<uint8_t *>(&codedHandle), sizeof(codedHandle));
        hm_guest_copy_in(activeGuest, reinterpret_cast<uintptr_t>(currentHandle) + 0x50,
            reinterpret_cast<uint8_t *>(&handlePid), sizeof(handlePid));
    }
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
        "RBS handleClass=0x%{public}llx current=0x%{public}llx identity=0x%{public}llx legacy=0x%{public}llx coded=0x%{public}llx pid=%{public}d",
        reinterpret_cast<unsigned long long>(handleClass), reinterpret_cast<unsigned long long>(currentHandle),
        (unsigned long long)identity, (unsigned long long)legacyHandle, (unsigned long long)codedHandle, handlePid);
    auto *currentIdentity = CallGuestObject(identityClass, "identityOfCurrentProcess");
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
        "RBS current identity returned 0x%{public}llx", reinterpret_cast<unsigned long long>(currentIdentity));
    auto *identifier = CallGuestObject(getClass("RBSProcessIdentifier"), "identifierForCurrentProcess");
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
        "RBS current identifier returned 0x%{public}llx pid=%{public}d",
        reinterpret_cast<unsigned long long>(identifier),
        identifier ? static_cast<int>(reinterpret_cast<uintptr_t>(CallGuestObject(identifier, "pid"))) : 0);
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

std::atomic<uint64_t> appleHidDeliveryManager {0};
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
    return imp && reinterpret_cast<Pid>(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(imp)))(token, selector) == getpid();
}
void *AppleHidManagerForClient(void *, void *, void *token)
{
    return IsLocalHidClient(token) ? reinterpret_cast<void *>(appleHidDeliveryManager.load(std::memory_order_acquire)) : nullptr;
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
            if (std::strncmp(name, "RBS", 3) && !std::strstr(selector, "onnect") && !std::strstr(selector, "lient") &&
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
    if (!exceptionObserverInstalled) return;
    using SetPreprocessor = uint64_t (*)(uint64_t);
    reinterpret_cast<SetPreprocessor>(GuestObjcRuntimeSymbol("_objc_setExceptionPreprocessor"))(previousExceptionPreprocessor);
    exceptionObserverInstalled = false;
}

void *ObserveSceneException(void *exception)
{
    const auto previous = previousExceptionPreprocessor;
    if (inspectingUiSnapshot) RestoreExceptionObserver();
    if (previous) {
        using Preprocessor = void *(*)(void *);
        exception = reinterpret_cast<Preprocessor>(hm_pac_auth_function(previous))(exception);
    }
    if (!exception) return exception;
    uiSnapshot.exceptionObject = reinterpret_cast<uint64_t>(exception);
    using GetCStringPtr = const char *(*)(const void *, uint32_t);
    using GetCString = bool (*)(const void *, char *, int64_t, uint32_t);
    const auto base = reinterpret_cast<uintptr_t>(activeGuest->base);
    auto copy = [&](const char *property, char *output, size_t capacity) {
        const uint64_t offset = property[0] == 'n' ? 8 : 16;
        uint64_t value = 0;
        if (hm_guest_copy_in(activeGuest, reinterpret_cast<uint64_t>(exception) + offset,
                reinterpret_cast<uint8_t *>(&value), sizeof(value)) || !value) return;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosException",
            "exception ivar %{public}s=0x%{public}llx", property, (unsigned long long)value);
        auto getCStringPtr = reinterpret_cast<GetCStringPtr>(hm_pac_auth_function(base + 0x619980));
        auto text = reinterpret_cast<uint64_t>(getCStringPtr(reinterpret_cast<const void *>(value), 0x08000100));
        uint64_t guestBuffer = 0;
        if (!text) {
            if (hm_guest_vm_map(activeGuest, &guestBuffer, capacity, 0, 1, 3)) return;
            auto getCString = reinterpret_cast<GetCString>(hm_pac_auth_function(base + 0x62d47c));
            if (!getCString(reinterpret_cast<const void *>(value), reinterpret_cast<char *>(guestBuffer), capacity, 0x08000100)) {
                hm_guest_vm_deallocate(activeGuest, guestBuffer, capacity);
                return;
            }
            text = guestBuffer;
        }
        for (size_t n = 0; text && n + 1 < capacity; ++n) {
            uint8_t byte = 0;
            if (hm_guest_copy_in(activeGuest, text + n, &byte, 1) || !byte) break;
            output[n] = byte >= 32 || byte == '\n' ? static_cast<char>(byte) : '?';
        }
        if (guestBuffer) hm_guest_vm_deallocate(activeGuest, guestBuffer, capacity);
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
    uint64_t displays = 0, current = 0, display = 0;
    hm_guest_copy_in(activeGuest, base + 0x670252f8ULL,
        reinterpret_cast<uint8_t *>(&displays), sizeof(displays));
    hm_guest_copy_in(activeGuest, base + 0x67024c10ULL,
        reinterpret_cast<uint8_t *>(&current), sizeof(current));
    hm_guest_copy_in(activeGuest, base + 0x67025308ULL,
        reinterpret_cast<uint8_t *>(&display), sizeof(display));
    uint64_t manager = 0, managerDisplay = 0, managerSource = 0, bookendObserver = 0, mainIdentity = 0;
    uint8_t canPostToBookend = 0;
    hm_guest_copy_in(activeGuest, base + 0x670eb640ULL,
        reinterpret_cast<uint8_t *>(&manager), sizeof(manager));
    hm_guest_copy_in(activeGuest, base + 0x670eb648ULL,
        reinterpret_cast<uint8_t *>(&mainIdentity), sizeof(mainIdentity));
    if (manager) {
        hm_guest_copy_in(activeGuest, manager + 56,
            reinterpret_cast<uint8_t *>(&managerDisplay), sizeof(managerDisplay));
        hm_guest_copy_in(activeGuest, manager + 24,
            reinterpret_cast<uint8_t *>(&managerSource), sizeof(managerSource));
        hm_guest_copy_in(activeGuest, manager + 24,
            reinterpret_cast<uint8_t *>(&bookendObserver), sizeof(bookendObserver));
        hm_guest_copy_in(activeGuest, manager + 32, &canPostToBookend, 1);
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosException",
        "CADisplay globals at exception: base=0x%{public}llx displays=0x%{public}llx current=0x%{public}llx main=0x%{public}llx manager=0x%{public}llx managerDisplay=0x%{public}llx source=0x%{public}llx bookend=0x%{public}llx canPost=%{public}u identity=0x%{public}llx",
        (unsigned long long)base, (unsigned long long)displays, (unsigned long long)current,
        (unsigned long long)display, (unsigned long long)manager,
        (unsigned long long)managerDisplay, (unsigned long long)managerSource,
        (unsigned long long)bookendObserver, canPostToBookend, (unsigned long long)mainIdentity);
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
    previousExceptionPreprocessor = reinterpret_cast<SetPreprocessor>(GuestObjcRuntimeSymbol("_objc_setExceptionPreprocessor"))(observer);
    exceptionObserverInstalled = true;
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
