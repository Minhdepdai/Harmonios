// Experimental execution harness for our no-import iOS Mach-O probe.
// No dyld/Foundation/UIKit. Uses the production signal registration lifetime,
// with a minimal fixture trap decoder rather than production ProbeSignal.
#include "../multiguest_kernel/signed_probe_mapping.h"
#include "harmonios.h"
#include "execution_probe/session_state.h"
#include "execution_probe/signal_router.h"
using namespace hm::probe;
#include "guest_network.h"
#include "guest_files.h"
#include <array>
#include <atomic>
#include <chrono>
#include <cstring>
#include <sstream>
#include <thread>
#include <vector>
#include <elf.h>
#include <signal.h>
#include <ucontext.h>
#include <poll.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <arpa/inet.h>
#include <unistd.h>

namespace {
struct GuestState { uint64_t identity, ticks[4], exchanges[4], fd, queue, error, syscall, lastTime; };
struct Config { uint64_t port, id; const std::atomic<int> *phase, *finish; };
static_assert(sizeof(GuestState) == 112 && sizeof(Config) == 32);
static_assert(sizeof(std::atomic<int>) == sizeof(int) && std::atomic<int>::is_always_lock_free);
struct Context { SignedProbeView *view; HmProcess *process; uint64_t traps = 0, waitLeaves = 0, waitEnters = 0; GuestSessionState session; };
thread_local Context *current = nullptr;
SignedProbeView views[2];
uint32_t copyIn(const void *raw, uint64_t address, uint8_t *out, size_t size) {
    auto &context = *static_cast<const Context *>(raw);
    if (!context.view->Contains(address, size, PF_R)) return 14;
    std::memcpy(out, reinterpret_cast<void *>(address), size); return 0;
}
uint32_t copyOut(const void *raw, uint64_t address, const uint8_t *in, size_t size) {
    auto &context = *static_cast<const Context *>(raw);
    if (!context.view->Contains(address, size, PF_W)) return 14;
    std::memcpy(reinterpret_cast<void *>(address), in, size); return 0;
}
uint32_t now(const void *, uint32_t, uint64_t *out) {
    timespec time {}; if (clock_gettime(CLOCK_MONOTONIC, &time)) return 5;
    *out = time.tv_sec * 1000000000ULL + time.tv_nsec; return 0;
}
uint32_t denyOpen(const void *, int32_t, const uint8_t *, size_t, uint32_t, uint32_t, int32_t *) { return 78; }
uint32_t socketCreate(const void *context, uint32_t family, uint32_t type, uint32_t protocol, int32_t *fd) {
    auto error = hm_guest_net_socket_create(context, family, type, protocol, fd);
    if (!error) {
        timeval limit {3, 0};
        setsockopt(*fd, SOL_SOCKET, SO_RCVTIMEO, &limit, sizeof(limit));
        setsockopt(*fd, SOL_SOCKET, SO_SNDTIMEO, &limit, sizeof(limit));
    }
    return error;
}
// Use the production per-session execution gate around real blocked waits.
void waitLeave() { GuestWaitLeave(); if (current) ++current->waitLeaves; }
void waitEnter() { GuestWaitEnter(); if (current) ++current->waitEnters; }
void onTrap(int number, siginfo_t *info, void *raw) {
    auto &registers = static_cast<ucontext_t *>(raw)->uc_mcontext;
    if (number == SIGTRAP && current && current->view->Contains(registers.pc, 4, PF_R | PF_X) &&
        *reinterpret_cast<const uint32_t *>(registers.pc) == 0xd42909a0) {
        HmDarwinTrap trap {}; trap.number = static_cast<int64_t>(registers.regs[16]);
        for (size_t i=0; i<8; ++i) trap.arguments[i] = registers.regs[i];
        trap.nzcv = registers.pstate;
        if (hm_darwin_dispatch(current->process, &trap) != 0) {
            trap.result[0] = 78; trap.result[1] = 0; trap.nzcv |= 1ULL << 29;
        }
        registers.regs[0]=trap.result[0]; registers.regs[1]=trap.result[1];
        registers.pstate=(registers.pstate & ~(1ULL<<29)) | (trap.nzcv & (1ULL<<29));
        registers.pc+=4; ++current->traps; return;
    }
    const auto *snapshot=PreviousGuestSignalAction(number);
    if(!snapshot)_exit(128+number);
    const auto &previous=*snapshot;
    if ((previous.sa_flags & SA_SIGINFO) && previous.sa_sigaction) previous.sa_sigaction(number, info, raw);
    else if (previous.sa_handler == SIG_IGN) return;
    else if (previous.sa_handler && previous.sa_handler != SIG_DFL) previous.sa_handler(number);
    else { sigaction(number, &previous, nullptr); raise(number); }
}
}
std::string RunMachOGuestProbe() {
    const auto mappingError = MapSignedProbe("libhm_guest_macho_fixture.so", "hm_guest_macho_entry", views);
    if (!mappingError.empty()) return mappingError;
    int listener = socket(AF_INET, SOCK_STREAM, 0);
    if (listener < 0) return "{\"passed\":false,\"stage\":\"listener\"}";
    sockaddr_in address {}; address.sin_family=AF_INET; address.sin_addr.s_addr=htonl(INADDR_LOOPBACK);
    if (bind(listener, reinterpret_cast<sockaddr *>(&address), sizeof(address)) || listen(listener,2)) {
        close(listener); return "{\"passed\":false,\"stage\":\"listen\"}";
    }
    socklen_t size=sizeof(address); getsockname(listener,reinterpret_cast<sockaddr *>(&address),&size);
    if (EnsureGuestSignalRouter(onTrap)) {close(listener);return "{\"passed\":false,\"stage\":\"signal-router\"}";}
    std::atomic<bool> serverFailed {false};
    uint64_t serverBytes[2] {};
    std::thread server([&] {
        std::vector<std::thread> clients;
        for (size_t i=0; i<2; ++i) {
            pollfd pending {listener,POLLIN,0};
            if (poll(&pending,1,5000)!=1) { serverFailed=true; break; }
            const int fd=accept(listener,nullptr,nullptr);
            if (fd<0) { serverFailed=true; break; }
            clients.emplace_back([&,i,fd] {
                char buffer[97];
                for (;;) {
                    auto count=recv(fd,buffer,sizeof(buffer),0);
                    if (count<0) { serverFailed=true; break; } if (!count) break;
                    serverBytes[i]+=count; size_t offset=0;
                    while (offset<static_cast<size_t>(count)) {
                        auto n=send(fd,buffer+offset,count-offset,0);
                        if (n<=0) { serverFailed=true; break; } offset+=n;
                    }
                    if (serverFailed) break;
                }
                close(fd);
            });
        }
        for (auto &client:clients) client.join();
    });
    std::atomic<int> phase {-1}, finish {0}, ready {0};
    GuestState states[2] {}; uint64_t traps[2] {}, leaves[2] {}, enters[2] {};
    auto run=[&](size_t id) {
        Context context {&views[id],hm_process_create(100+id,1,200+id)};
        if (!context.process) { states[id].error=9100; ++ready; return; }
        GuestSessionScope sessionScope(context.session);
        SetSessionProcess(context.process);
        hm_process_set_vm_protect(context.process,nullptr,&context);
        hm_process_set_memory(context.process,copyIn,copyOut,0);
        hm_process_set_clock(context.process,now);
        hm_process_set_files(context.process,denyOpen,hm_guest_close,hm_guest_duplicate);
        hm_process_set_network(context.process,socketCreate,hm_guest_net_connect,hm_guest_net_send,
            hm_guest_net_receive,hm_guest_net_shutdown,hm_guest_net_fcntl);
        hm_process_set_network_readiness(context.process,hm_guest_net_socket_error,hm_guest_net_poll);
        hm_process_set_wait_hooks(context.process,waitLeave,waitEnter);
        const auto attached=hm_process_attach_thread(context.process,200+id,0x700000+id*0x1000);
        if (attached) {
            current=&context; ++ready;
            using Entry=GuestState *(*)(const Config *);
            Config config {ntohs(address.sin_port),id,&phase,&finish};
            GuestWaitEnter();
            auto result=reinterpret_cast<Entry>(views[id].entry)(&config);
            GuestWaitLeave();
            if (views[id].Contains(reinterpret_cast<uintptr_t>(result),sizeof(GuestState),PF_R)) states[id]=*result;
            else states[id].error=9101;
            traps[id]=context.traps; leaves[id]=context.waitLeaves; enters[id]=context.waitEnters; current=nullptr; hm_process_detach_thread(context.process);
        } else { states[id].error=9102; ++ready; }
        CancelGuestSession(context.session);SetSessionProcess(nullptr);hm_process_destroy(context.process);
    };
    std::thread a(run,0),b(run,1);
    const auto deadline=std::chrono::steady_clock::now()+std::chrono::seconds(5);
    while (ready.load()!=2 && std::chrono::steady_clock::now()<deadline) std::this_thread::sleep_for(std::chrono::milliseconds(1));
    for (int p=0;p<4;++p) { phase.store(p); std::this_thread::sleep_for(std::chrono::milliseconds(500)); }
    finish.store(1); a.join(); b.join(); server.join(); close(listener);
    bool passed=!serverFailed && ready.load()==2;
    uint64_t expectedBytes=0;
    for (size_t id=0;id<2;++id) {
        passed &= states[id].error==0 && states[id].identity==100+id && states[id].fd==3 && traps[id]>100 && leaves[id]>0 && leaves[id]==enters[id];
        for (size_t p=0;p<4;++p) {
            if (p<3 || id==1) passed &= states[id].ticks[p]>=10 && states[id].exchanges[p]>=10;
            expectedBytes+=states[id].exchanges[p]*24;
        }
    }
    passed &= expectedBytes==serverBytes[0]+serverBytes[1];
    std::ostringstream out;
    out<<"{\"passed\":"<<(passed?"true":"false")<<",\"hostPid\":"<<getpid()
       <<",\"processSignalRouterUsed\":true,\"sessionGatesUsed\":true,\"guestCode\":\"arm64-ios-macho\",\"dyldExecuted\":false,\"appleFrameworksExecuted\":false,\"fullIOSAppAcceptance\":false,\"uiSwitchValidated\":false,\"serverBytes\":"<<(serverBytes[0]+serverBytes[1])<<",\"expectedBytes\":"<<expectedBytes<<",\"guests\":[";
    for (size_t id=0;id<2;++id) {
        if (id) out<<',';
        out<<"{\"id\":"<<id<<",\"identity\":"<<states[id].identity<<",\"fd\":"<<states[id].fd
            <<",\"error\":"<<states[id].error<<",\"syscall\":"<<states[id].syscall<<",\"traps\":"<<traps[id]<<",\"waitLeaves\":"<<leaves[id]<<",\"waitEnters\":"<<enters[id]<<",\"phases\":[";
        for (size_t p=0;p<4;++p) { if(p)out<<',';out<<"{\"ticks\":"<<states[id].ticks[p]<<",\"exchanges\":"<<states[id].exchanges[p]<<'}'; }
        out<<"]}";
    }
    out<<"]}"; return out.str();
}
