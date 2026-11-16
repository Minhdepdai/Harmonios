#include "../native/platform/execution_probe/signal_router.h"
#include <atomic>
#include <cassert>
#include <cerrno>
#include <csetjmp>
#include <iostream>
#include <thread>
using namespace hm::probe;
namespace {
std::atomic<unsigned> hostCalls {0};
thread_local sigjmp_buf *destination=nullptr;
void HostTrap(int,siginfo_t *,void *) { hostCalls.fetch_add(1,std::memory_order_relaxed); }
void Other(int,siginfo_t *,void *) {}
void Route(int number,siginfo_t *info,void *raw) {
    if (destination) siglongjmp(*destination,number);
    const auto *previous=PreviousGuestSignalAction(number);
    if(previous&&(previous->sa_flags&SA_SIGINFO))previous->sa_sigaction(number,info,raw);
}
}
int main() {
    static_assert(decltype(hostCalls)::is_always_lock_free);
    assert(EnsureGuestSignalRouter(nullptr)==EINVAL);
    assert(PreviousGuestSignalAction(SIGTRAP)==nullptr);
    struct sigaction host {};host.sa_sigaction=HostTrap;host.sa_flags=SA_SIGINFO;sigemptyset(&host.sa_mask);
    assert(sigaction(SIGTRAP,&host,nullptr)==0);
    std::atomic<unsigned> arrived {0};
    auto run=[&] {
        assert(EnsureGuestSignalRouter(Route)==0);arrived++;
        while(arrived.load()!=2)std::this_thread::yield();
        for(unsigned i=0;i<2000;++i) {
            sigjmp_buf jump;
            if(sigsetjmp(jump,1)==0) {destination=&jump;raise(SIGTRAP);assert(false);}
            destination=nullptr;
            if(i%50==0)assert(EnsureGuestSignalRouter(Route)==0);
        }
    };
    std::thread a(run),b(run);a.join();b.join();
    // The process router outlives both guests and forwards unrelated host traps.
    raise(SIGTRAP);assert(hostCalls.load()==1);
    assert(EnsureGuestSignalRouter(Route)==0);
    assert(EnsureGuestSignalRouter(Other)==EINVAL);
    struct sigaction changed {};changed.sa_sigaction=Other;changed.sa_flags=SA_SIGINFO;sigemptyset(&changed.sa_mask);
    assert(sigaction(SIGTRAP,&changed,nullptr)==0);
    assert(EnsureGuestSignalRouter(Route)==EBUSY);
    struct sigaction check {};assert(sigaction(SIGTRAP,nullptr,&check)==0&&check.sa_sigaction==Other);
    std::cout<<"{\"passed\":true,\"threads\":2,\"signalsPerThread\":2000,\"hostForwarding\":true,\"replacementRejected\":true,\"appleExecution\":false}\n";
}
