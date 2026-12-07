#include "opengles_kit.h"

#include <mutex>
#include <unordered_map>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

bool gInstalled = false;


std::mutex gEaglMutex;
std::unordered_map<void *, uint64_t> gEaglApis;
std::unordered_map<void *, void *> gGlkViewContexts;
thread_local void *gCurrentEaglContext = nullptr;
void *gCachedEaglSharegroup = nullptr;

void *HookEaglInitWithApi(void *self, void *, uint64_t api)
{
    GuestX18Guard guard;
    if (!self) return nullptr;
    {
        std::lock_guard<std::mutex> lock(gEaglMutex);
        gEaglApis[self] = api ? api : 2;
    }
    static std::atomic<unsigned> logs {0};
    if (logs.fetch_add(1, std::memory_order_relaxed) < 8) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosKits",
            "EAGLContext initWithAPI:%{public}llu bridged self=%{public}p",
            (unsigned long long)api, self);
    }
    return self;
}

void *HookEaglInitWithApiSharegroup(void *self, void *, uint64_t api, void *)
{
    return HookEaglInitWithApi(self, nullptr, api);
}

uint64_t HookEaglApi(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gEaglMutex);
    auto it = gEaglApis.find(self);
    return it != gEaglApis.end() ? it->second : 2;
}

void *HookEaglSharegroup(void *, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gEaglMutex);
    if (!gCachedEaglSharegroup) {
        GuestSceneCalls calls;
        if (void *sgCls = calls.getClass("EAGLSharegroup")) {
            gCachedEaglSharegroup = calls.callObject(sgCls, "alloc");
        } else if (void *objCls = calls.getClass("NSObject")) {
            gCachedEaglSharegroup = calls.callObject(calls.callObject(objCls, "alloc"), "init");
        }
    }
    return gCachedEaglSharegroup;
}

bool HookEaglSetCurrentContext(void *, void *, void *ctx)
{
    GuestX18Guard guard;
    gCurrentEaglContext = ctx;
    return true;
}

void *HookEaglCurrentContext(void *, void *)
{
    GuestX18Guard guard;
    return gCurrentEaglContext;
}

bool HookEaglReturnYes1(void *, void *, uint64_t)
{
    GuestX18Guard guard;
    return true;
}

bool HookEaglReturnYes2(void *, void *, uint64_t, void *)
{
    GuestX18Guard guard;
    return true;
}

bool HookEaglReturnNo(void *, void *)
{
    GuestX18Guard guard;
    return false;
}

void HookEaglSetBoolNoop(void *, void *, bool)
{
    GuestX18Guard guard;
}

void HookEaglDealloc(void *self, void *)
{
    GuestX18Guard guard;
    if (self) {
        std::lock_guard<std::mutex> lock(gEaglMutex);
        gEaglApis.erase(self);
        if (gCurrentEaglContext == self) gCurrentEaglContext = nullptr;
    }
    using FreeFn = void (*)(void *);
    if (const auto dispose = reinterpret_cast<FreeFn>(HmGuestObjcRuntimeSymbol("_object_dispose"))) {
        dispose(self);
    }
}

void HookGlkViewSetContext(void *self, void *, void *ctx)
{
    GuestX18Guard guard;
    if (!self) return;
    GuestSceneCalls calls;
    void *prev = nullptr;
    {
        std::lock_guard<std::mutex> lock(gEaglMutex);
        auto it = gGlkViewContexts.find(self);
        if (it != gGlkViewContexts.end()) prev = it->second;
        if (ctx) {
            calls.callObject(ctx, "retain");
            gGlkViewContexts[self] = ctx;
        } else {
            gGlkViewContexts.erase(self);
        }
    }
    if (prev) calls.callObject(prev, "release");
}

void *HookGlkViewContext(void *self, void *)
{
    GuestX18Guard guard;
    std::lock_guard<std::mutex> lock(gEaglMutex);
    auto it = gGlkViewContexts.find(self);
    return it != gGlkViewContexts.end() ? it->second : nullptr;
}



} // namespace

void ResetOpenGLESKit()
{
    gInstalled = false;
    std::lock_guard<std::mutex> lock(gEaglMutex);
    gEaglApis.clear();
    gGlkViewContexts.clear();
    gCachedEaglSharegroup = nullptr;
}

bool InstallOpenGLESKit(GuestSceneCalls &calls)
{
    if (gInstalled) return false;
    void *eaglCls = calls.getClass("EAGLContext");
    if (!eaglCls) return false;
    SwizzleInstanceMethod(calls, eaglCls, "initWithAPI:", reinterpret_cast<void *>(HookEaglInitWithApi));
    SwizzleInstanceMethod(calls, eaglCls, "initWithAPI:sharegroup:", reinterpret_cast<void *>(HookEaglInitWithApiSharegroup));
    SwizzleInstanceMethod(calls, eaglCls, "API", reinterpret_cast<void *>(HookEaglApi));
    SwizzleInstanceMethod(calls, eaglCls, "sharegroup", reinterpret_cast<void *>(HookEaglSharegroup));
    SwizzleInstanceMethod(calls, eaglCls, "renderbufferStorage:fromDrawable:", reinterpret_cast<void *>(HookEaglReturnYes2));
    SwizzleInstanceMethod(calls, eaglCls, "presentRenderbuffer:", reinterpret_cast<void *>(HookEaglReturnYes1));
    SwizzleInstanceMethod(calls, eaglCls, "isMultiThreaded", reinterpret_cast<void *>(HookEaglReturnNo));
    SwizzleInstanceMethod(calls, eaglCls, "setMultiThreaded:", reinterpret_cast<void *>(HookEaglSetBoolNoop));
    SwizzleInstanceMethod(calls, eaglCls, "dealloc", reinterpret_cast<void *>(HookEaglDealloc));
    SwizzleClassMethod(calls, eaglCls, "setCurrentContext:", reinterpret_cast<void *>(HookEaglSetCurrentContext));
    SwizzleClassMethod(calls, eaglCls, "currentContext", reinterpret_cast<void *>(HookEaglCurrentContext));
    if (void *glkCls = calls.getClass("GLKView")) {
        SwizzleInstanceMethod(calls, glkCls, "setContext:", reinterpret_cast<void *>(HookGlkViewSetContext));
        SwizzleInstanceMethod(calls, glkCls, "context", reinterpret_cast<void *>(HookGlkViewContext));
        SwizzleInstanceMethod(calls, glkCls, "display", reinterpret_cast<void *>(HookNoopVoid));
        SwizzleInstanceMethod(calls, glkCls, "bindDrawable", reinterpret_cast<void *>(HookNoopVoid));
        SwizzleInstanceMethod(calls, glkCls, "deleteDrawable", reinterpret_cast<void *>(HookNoopVoid));
    }
    gInstalled = true;
    return true;
}

} // namespace hm::probe::kits
#endif
