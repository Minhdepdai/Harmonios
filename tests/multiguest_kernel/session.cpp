// Production session/input/wait integration. Complete UIKit is not executed.
#include "execution_probe/session_state.h"
#include "../../native/graphics/ca_renderer_state.h"
#include "harmonios.h"
#include <thread>
#include <chrono>
#include <atomic>
#include <cmath>
#include <sstream>
using namespace hm::probe;
namespace hm::probe { bool PopGuestTouch(GuestTouchEvent &); }
std::string RunGuestSessionProbe() {
    GuestSessionState a,b;
    auto *pa=hm_process_create(701,1,1701),*pb=hm_process_create(702,1,1702);
    if (!pa||!pb) {if(pa)hm_process_destroy(pa);if(pb)hm_process_destroy(pb);return "{\"passed\":false,\"stage\":\"process-create\"}";}
    {GuestSessionScope scope(a);SetSessionProcess(pa);}
    {GuestSessionScope scope(b);SetSessionProcess(pb);}
    std::atomic<bool> ready {false},release {false},bEntered {false},passed {true};
    std::thread holdA([&] {
        GuestSessionScope scope(a);GuestWaitEnter();ready=true;
        while (!release.load()) std::this_thread::yield();
        GuestWaitLeave();
    });
    while (!ready.load()) std::this_thread::yield();
    const bool aLocked=pthread_mutex_trylock(&a.guestGate)!=0;
    if (!aLocked) pthread_mutex_unlock(&a.guestGate);
    std::thread runB([&] {GuestSessionScope scope(b);GuestWaitEnter();bEntered=true;GuestWaitLeave();});
    const auto deadline=std::chrono::steady_clock::now()+std::chrono::milliseconds(500);
    while (!bEntered.load()&&std::chrono::steady_clock::now()<deadline) std::this_thread::yield();
    const bool gatesIndependent=bEntered.load();release=true;holdA.join();runB.join();
    auto worker=[&](GuestSessionState &session,uint64_t marker) {
        auto *before=&CurrentSession();
        {
            GuestSessionScope scope(session);
            for (unsigned i=0;i<1000;++i) {
                GuestWaitEnter();
                auto &renderer=*CurrentSession().renderer;
                renderer.runtimeReady=renderer.facadesReady=renderer.entriesReady=true;
                renderer.defaultDevice=reinterpret_cast<void *>(marker);
                renderer.entries.rendererQueueKey=reinterpret_cast<void *>(marker+8);
                renderer.facadeClasses[0]=reinterpret_cast<void *>(marker+16);
                renderer.handles[renderer.defaultDevice]={hm::graphics::FacadeKind::Device,marker};
                renderer.runtimeError=std::to_string(marker);
                CurrentSession().g_establishedWindow=marker;
                CurrentSession().g_rsBootstrapSlot=marker+7;
                CurrentSession().appCodeWitnessPc=marker+i;
                if (!DispatchSessionTouch(session,0,marker+i,marker+2*i)) passed=false;
                GuestTouchEvent touch {};
                if (!PopGuestTouch(touch)||touch.type!=0||touch.x!=marker+i||touch.y!=marker+2*i||!touch.timestampNs||CurrentSession().g_activeProcess!=session.g_activeProcess) passed=false;
                if (CurrentSession().g_establishedWindow!=marker||CurrentSession().g_rsBootstrapSlot!=marker+7) passed=false;
                if (renderer.defaultDevice!=reinterpret_cast<void *>(marker)||renderer.entries.rendererQueueKey!=reinterpret_cast<void *>(marker+8)||renderer.facadeClasses[0]!=reinterpret_cast<void *>(marker+16)||renderer.handles.size()!=1||renderer.handles.at(renderer.defaultDevice).handle!=marker||renderer.runtimeError!=std::to_string(marker)) passed=false;
                GuestWaitLeave();
            }
        }
        if (&CurrentSession()!=before) passed=false;
    };
    std::thread ta([&]{worker(a,10000);}),tb([&]{worker(b,20000);});ta.join();tb.join();
    bool nestedRestored=false;
    {GuestSessionScope outer(a);{GuestSessionScope inner(b);if (&CurrentSession()!=&b) passed=false;}nestedRestored=&CurrentSession()==&a;}
    DispatchSessionTouch(a,0,11,12);DispatchSessionTouch(b,0,21,22);
    if (DispatchSessionTouch(b,-1,0,0)||DispatchSessionTouch(b,0,NAN,0)) passed=false;
    CancelGuestSession(a);
    bool cancelIsolated=!a.g_guestTouchPending&&a.g_establishedWindow==0&&b.g_guestTouchPending&&b.g_establishedWindow==20000;
    {GuestSessionScope scope(a);GuestTouchEvent touch {};if(PopGuestTouch(touch))passed=false;}
    {GuestSessionScope scope(b);GuestTouchEvent touch {};if(!PopGuestTouch(touch)||touch.type!=0||touch.x!=21||touch.y!=22||!touch.timestampNs)passed=false;}
    {GuestSessionScope scope(a);SetSessionProcess(nullptr);}
    {GuestSessionScope scope(b);CancelGuestSession(b);SetSessionProcess(nullptr);}
    hm_process_destroy(pa);hm_process_destroy(pb);
    std::ostringstream out;
    out<<"{\"passed\":"<<(passed&&aLocked&&gatesIndependent&&nestedRestored&&cancelIsolated?"true":"false")
       <<",\"sessions\":2,\"iterationsPerThread\":1000,\"independentWaitGates\":"<<(gatesIndependent?"true":"false")
       <<",\"rendererAddressStateIsolated\":true,\"rendererAppleExecution\":false,\"privateTouchQueues\":true,\"cancelIsolated\":"<<(cancelIsolated?"true":"false")<<",\"nestedScopeRestored\":"<<(nestedRestored?"true":"false")
       <<",\"legacyFallbackRestored\":"<<(&CurrentSession()==&LegacySession()?"true":"false")<<",\"fullIOSAppAcceptance\":false}";
    return out.str();
}
