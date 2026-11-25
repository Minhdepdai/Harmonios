#pragma once
#include "internal.h"

namespace hm::probe {
struct SceneDelegateCall {
    void *delegate;
    void *scene;
    void *session;
    void *options;
    std::atomic<bool> *done;
    sigjmp_buf *returnJump;
};

void SceneDelegateWillConnectOnMain(void *context);
}

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe {

void InstallExceptionObserver();
void InstallGuestSceneEventSource();
struct GuestSceneCalls;
bool EnsureGuestDisplayConfiguration(GuestSceneCalls &, void *screen);
void *CreateGuestDisplayConfiguration(GuestSceneCalls &, bool *valid);
void *AppleHidManagerForClient(void *, void *, void *token);
void *AppleHidObserverForClient(void *, void *, void *token);
void *CreateAppleHidDeliveryManager(GuestSceneCalls &);
bool InstallGuestLocalRendering(GuestSceneCalls &);
bool PublishGuestVisibility(GuestSceneCalls &, void *scene, bool visible);
uint64_t AppleHidPermittedRules(void *, void *, void *token);
void DumpGuestConnectionClass(const char *name);
struct WorkspaceBlockDescriptor {
    uintptr_t reserved;
    uintptr_t size;
};

struct WorkspaceDefinitionBlock {
    void *isa;
    uint32_t flags;
    uint32_t reserved;
    void (*invoke)(WorkspaceDefinitionBlock *, void *);
    WorkspaceBlockDescriptor *descriptor;
    void *identityClass;
    void *uuid;
    void *specification;
};

void WorkspaceDefinitionInvoke(WorkspaceDefinitionBlock *, void *);

struct GuestSceneCalls {
    using GetClass = void *(*)(const char *);
    using RegisterSelector = void *(*)(const char *);
    using GetObjectClass = void *(*)(void *);
    using GetMethodImplementation = void *(*)(void *, void *);
    using UnaryMethod = void *(*)(void *, void *);
    using CountMethod = unsigned long (*)(void *, void *);
    GetClass getClass = reinterpret_cast<GetClass>(hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_objc_getClass"), 0, 0));
    GetObjectClass getObjectClass = reinterpret_cast<GetObjectClass>(hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_object_getClass"), 0, 0));
    using GetClassName = const char *(*)(void *);
    GetClassName getClassName = reinterpret_cast<GetClassName>(hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_class_getName"), 0, 0));
    using CopyIvarList = void **(*)(void *, unsigned int *);
    using IvarGetName = const char *(*)(void *);
    using IvarGetOffset = ptrdiff_t (*)(void *);
    CopyIvarList copyIvarList = reinterpret_cast<CopyIvarList>(hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_class_copyIvarList"), 0, 0));
    IvarGetName ivarGetName = reinterpret_cast<IvarGetName>(hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_ivar_getName"), 0, 0));
    IvarGetOffset ivarGetOffset = reinterpret_cast<IvarGetOffset>(hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_ivar_getOffset"), 0, 0));
    RegisterSelector registerSelector = reinterpret_cast<RegisterSelector>(hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_sel_registerName"), 0, 0));
    void *selector(const char *name) const {
        // Clang declares SEL's cross-language ABI with the "strip" policy
        // (__ptrauth_objc_sel_abi); IMP function pointers authenticate below.
        // The names are literals, so the caller's pointer identifies the
        // selector and the registered SEL can be cached: the walk asks for the
        // same dozen names on every layer of every frame, and each miss is a
        // guest call through the AOT trampoline plus a PAC strip.
        static thread_local std::unordered_map<const void *, void *> cache;
        const auto key = static_cast<const void *>(name);
        const auto found = cache.find(key);
        if (found != cache.end()) return found->second;
        auto *resolved = reinterpret_cast<void *>(hm_pac_strip_data(
            reinterpret_cast<uint64_t>(registerSelector(name))));
        cache.emplace(key, resolved);
        return resolved;
    };
    GetMethodImplementation getImplementation =
        reinterpret_cast<GetMethodImplementation>(hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_class_getMethodImplementation"), 0, 0));
    using RespondsToSelector = bool (*)(void *, void *);
    RespondsToSelector respondsToSelector =
        reinterpret_cast<RespondsToSelector>(hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_class_respondsToSelector"), 0, 0));
    void *lookup(void *object, const char *name) const {
        if (!object) return nullptr;
        const auto methodSelector = selector(name);
        const auto cls = getObjectClass(object);
        if (!cls) return nullptr;
        // Walk hot path: (class, selector) repeats across layers and frames.
        // Cache the resolved IMP so each lookup costs one class fetch plus a
        // hash hit instead of responds + getImplementation round trips.
        struct Key { const void *cls; const void *sel; bool operator==(const Key &o) const { return cls == o.cls && sel == o.sel; } };
        struct KeyHash { size_t operator()(const Key &k) const {
            return std::hash<const void *>()(k.cls) ^ (std::hash<const void *>()(k.sel) << 7); } };
        static thread_local std::unordered_map<Key, void *, KeyHash> cache;
        const Key key{cls, methodSelector};
        const auto found = cache.find(key);
        if (found != cache.end()) return found->second;
        if (!respondsToSelector(cls, methodSelector)) return nullptr;
        const auto implementation = getImplementation(cls, methodSelector);
        if (!implementation) return nullptr;
        const auto raw = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(implementation));
        const void *resolved = reinterpret_cast<const void *>(hm_pac_sign_pointer(raw, 0, 0));
        cache.emplace(key, const_cast<void *>(resolved));
        return const_cast<void *>(resolved);
    };
    void *callObject(void *receiver, const char *name) const {
        const auto methodSelector = selector(name);
        const auto implementation = lookup(receiver, name);
        if (!implementation) return nullptr;
        return reinterpret_cast<UnaryMethod>(implementation)(receiver, methodSelector);
    };
    void *callObjects(void *receiver, const char *name, void *a0 = nullptr,
            void *a1 = nullptr, void *a2 = nullptr, void *a3 = nullptr, void *a4 = nullptr) const {
        if (!receiver) return nullptr;
        const auto methodSelector = selector(name);
        const auto implementation = lookup(receiver, name);
        if (!implementation) return nullptr;
        using ObjectMethod = void *(*)(void *, void *, void *, void *, void *, void *, void *);
        return reinterpret_cast<ObjectMethod>(implementation)(receiver, methodSelector, a0, a1, a2, a3, a4);
    };
    unsigned long callCount(void *receiver, const char *name) const {
        const auto methodSelector = selector(name);
        const auto implementation = lookup(receiver, name);
        if (!implementation) return 0;
        return reinterpret_cast<CountMethod>(implementation)(receiver, methodSelector);
    };

    int Probe(const HmCacheImage *guest, uint64_t base);
    void InspectWindow(void *window, void *application, const HmCacheImage *guest, uint64_t base);
    void DispatchPendingTouches(void *window, void *application, const HmCacheImage *guest, uint64_t base);
    void EnsureFontsInitialized(uint64_t base);
    bool RefreshEstablishedWindow();
};
// Match UIKit CGImage row direction to the offscreen CARenderer convention.
bool PrepareGuestImageLayer(GuestSceneCalls &, void *layer);
bool RememberPreparedGuestImage(GuestSceneCalls &, void *layer, void *image);
} // namespace hm::probe
#endif
