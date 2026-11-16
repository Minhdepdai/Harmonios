// No Apple/GPU execution: verify ownership, worker selection and teardown.
#include "../native/graphics/ca_renderer_state.h"
#include "../native/platform/execution_probe/session_state.h"
#include <atomic>
#include <cassert>
#include <iostream>
#include <memory>
#include <thread>
using namespace hm::probe;
using namespace hm::graphics;
static RendererSessionState &Selected() { return *CurrentSession().renderer; }
int main() {
    auto a=std::make_unique<GuestSessionState>();
    GuestSessionState b;
    assert(a->renderer.get()!=b.renderer.get());
    assert(a->renderer.get()!=LegacySession().renderer.get());
    std::atomic<bool> readyA {false},readyB {false};
    auto run=[&](GuestSessionState &session,uintptr_t marker,std::atomic<bool> &ready,std::atomic<bool> &other) {
        GuestSessionScope scope(session);
        GuestWaitEnter();
        auto &state=Selected();
        state.runtimeReady=state.facadesReady=state.entriesReady=true;
        state.scene1Ready=state.scene3Ready=true;
        state.runtimeError=std::to_string(marker);
        state.defaultDevice=state.registeredDevice=reinterpret_cast<void *>(marker);
        state.entries.rendererQueueKey=reinterpret_cast<void *>(marker+8);
        state.facadeClasses[0]=reinterpret_cast<void *>(marker+16);
        state.handles.emplace(state.defaultDevice,HandleEntry {FacadeKind::Device,marker});
        state.seenSelectors.insert(state.runtimeError);
        ready=true;
        while (!other.load()) std::this_thread::yield();
        for(unsigned i=0;i<2000;++i) {
            GuestWaitLeave();std::this_thread::yield();GuestWaitEnter();
            assert(&Selected()==&state);
            assert(state.runtimeError==std::to_string(marker));
            assert(state.defaultDevice==reinterpret_cast<void *>(marker));
            assert(state.entries.rendererQueueKey==reinterpret_cast<void *>(marker+8));
            assert(state.facadeClasses[0]==reinterpret_cast<void *>(marker+16));
            assert(state.handles.size()==1&&state.handles.at(state.defaultDevice).handle==marker);
            assert(state.seenSelectors.size()==1&&state.seenSelectors.count(state.runtimeError));
        }
        GuestWaitLeave();
    };
    std::thread ta([&]{run(*a,0x10000,readyA,readyB);});
    std::thread tb([&]{run(b,0x20000,readyB,readyA);});ta.join();tb.join();
    {GuestSessionScope outer(*a);auto *first=&Selected();
     {GuestSessionScope inner(b);assert(&Selected()==b.renderer.get());}
     assert(&Selected()==first);}
    a.reset();
    {GuestSessionScope scope(b);assert(Selected().handles.at(Selected().defaultDevice).handle==0x20000);}
    assert(&CurrentSession()==&LegacySession());
    assert(Selected().handles.empty()&&!Selected().runtimeReady);
    std::cout<<"{\"passed\":true,\"sessions\":2,\"iterationsPerThread\":2000,\"nestedRestore\":true,\"survivesOtherDestruction\":true,\"appleExecution\":false,\"gpuExecution\":false}\n";
}
