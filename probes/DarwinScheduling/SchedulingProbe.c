#include <CoreFoundation/CoreFoundation.h>
#include <dispatch/dispatch.h>
#include <errno.h>
#include <mach/vm_map.h>
#include <mach/task.h>
#include <mach/mach_init.h>
#include <mach/message.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/event.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

extern kern_return_t mach_vm_map(vm_task_entry_t, mach_vm_address_t *, mach_vm_size_t,
    mach_vm_offset_t, int, mem_entry_name_port_t, memory_object_offset_t, boolean_t,
    vm_prot_t, vm_prot_t, vm_inherit_t);
extern kern_return_t thread_terminate(thread_act_t);
extern mach_port_t mach_reply_port(void);
extern kern_return_t thread_create_running(task_t, thread_state_flavor_t,
    thread_state_t, mach_msg_type_number_t, thread_act_t *);
extern pthread_t pthread_main_thread_np(void);
extern mach_port_t _dispatch_get_main_queue_port_4CF(void);

typedef struct {
    uint64_t x[29];
    uint64_t fp;
    uint64_t lr;
    uint64_t sp;
    uint64_t pc;
    uint32_t cpsr;
    uint32_t flags;
} ProbeDynamicState;

#define MODE_MAIN_ASYNC 1
#define MODE_DISPATCH_AFTER 2
#define MODE_CF_TIMER 3
#define MODE_KQUEUE 4
#define MODE_VM_MAP 5
#define MODE_THREAD_CREATE 6
#define MODE_THREAD_RUNNING 7
#define MODE_REQUEUE 8
#define MODE_CF_REQUEUE 9

#ifndef PROBE_MODE
#define PROBE_MODE MODE_MAIN_ASYNC
#endif

typedef struct {
    const char *mode;
    int enqueued;
    int entered;
    int returned;
    int indexes[8];
    uint64_t timestamps[8];
    bool callbackReentry;
    bool inCallback;
} ProbeState;

static ProbeState state = {0};
static atomic_int workerDone = 0;

static uint64_t monotonicNs(void)
{
    struct timespec now = {0, 0};
    clock_gettime(CLOCK_MONOTONIC, &now);
    return (uint64_t)now.tv_sec * 1000000000ULL + (uint64_t)now.tv_nsec;
}

static void emit(const char *event, int index)
{
    fprintf(stderr,
        "SCHEDULING_PROBE_JSON {\"mode\":\"%s\",\"event\":\"%s\",\"index\":%d,\"entered\":%d,\"returned\":%d,\"timestampNs\":%llu}\n",
        state.mode, event, index, state.entered, state.returned,
        (unsigned long long)monotonicNs());
    fflush(stderr);
}

static void probe_callback(void *context)
{
    ProbeState *probe = context;
    if (probe->inCallback) probe->callbackReentry = true;
    probe->inCallback = true;
    const int index = probe->entered;
    if (index < 8) probe->timestamps[index] = monotonicNs();
    ++probe->entered;
    emit("callback-entry", index);
    // Every callback returns normally. No longjmp, dispatch_main nesting, or
    // private queue-state reset is used anywhere in this probe.
    ++probe->returned;
    emit("callback-return", index);
    probe->inCallback = false;
}

static void finish_callback(void *context)
{
    ProbeState *probe = context;
    probe_callback(context);
    const bool fifo = probe->entered == probe->enqueued && probe->returned == probe->entered;
    for (int i = 1; i < probe->entered; ++i) {
        if (probe->timestamps[i] < probe->timestamps[i - 1]) {
            emit("timing-order-failure", i);
            _Exit(4);
        }
    }
    emit(fifo && !probe->callbackReentry ? "pass" : "reentry-or-fifo-failure", -1);
    exit(fifo && !probe->callbackReentry ? 0 : 5);
}

static void enqueue(dispatch_queue_t queue, ProbeState *probe, dispatch_function_t callback)
{
    ++probe->enqueued;
    dispatch_async_f(queue, probe, callback);
}

static void *worker_main(void *context)
{
    ProbeState *probe = context;
    dispatch_queue_t mainQueue = dispatch_get_main_queue();
    for (int i = 0; i < 2; ++i) enqueue(mainQueue, probe, probe_callback);
    enqueue(mainQueue, probe, finish_callback);
    atomic_store_explicit(&workerDone, 1, memory_order_release);
    return NULL;
}

static int run_main_async(void)
{
    state.mode = "main-async";
    dispatch_queue_t mainQueue = dispatch_get_main_queue();
    for (int i = 0; i < 3; ++i) enqueue(mainQueue, &state, probe_callback);
    pthread_t worker = {0};
    const int workerError = pthread_create(&worker, NULL, worker_main, &state);
    if (workerError != 0) {
        fprintf(stderr,
            "SCHEDULING_PROBE_JSON {\"mode\":\"main-async\",\"event\":\"worker-create-failed\",\"error\":%d,\"detail\":\"%s\"}\n",
            workerError, strerror(workerError));
        fflush(stderr);
        // Keep main→main delivery independent from worker creation support.
        for (int i = 0; i < 2; ++i) enqueue(mainQueue, &state, probe_callback);
        enqueue(mainQueue, &state, finish_callback);
    }
    // Let a real worker start and enqueue before dispatch_main can block the
    // initial thread. Zero-time polls avoid depending on CF timer expiry.
    const mach_port_t reply = mach_reply_port();
    for (int poll = 0; poll < 10000 && !atomic_load_explicit(&workerDone, memory_order_acquire); ++poll) {
        mach_msg_header_t message = {0};
        message.msgh_local_port = reply;
        message.msgh_size = sizeof(message);
        (void)mach_msg(&message, MACH_RCV_MSG | MACH_RCV_TIMEOUT, 0,
            sizeof(message), reply, 0, MACH_PORT_NULL);
    }
    if (!atomic_load_explicit(&workerDone, memory_order_acquire)) {
        emit("worker-start-timeout", -1);
        return 4;
    }
    emit("worker-ready", -1);
    emit("dispatch-main-entry", -1);
    dispatch_main();
    return 3;
}

typedef struct {
    ProbeState *probe;
    int id;
} ProbeTask;

static ProbeTask tasks[8];
static atomic_int firstBatchDone;

static void emit_task(const char *event, const ProbeTask *task)
{
    const ProbeState *probe = task->probe;
    fprintf(stderr,
        "SCHEDULING_PROBE_JSON {\"mode\":\"%s\",\"event\":\"%s\",\"taskId\":%d,\"thread\":%llu,\"entered\":%d,\"returned\":%d,\"timestampNs\":%llu}\n",
        probe->mode, event, task->id, (unsigned long long)(uintptr_t)pthread_self(),
        probe->entered, probe->returned, (unsigned long long)monotonicNs());
    fflush(stderr);
}

static void task_callback(void *context)
{
    ProbeTask *task = context;
    ProbeState *probe = task->probe;
    if (probe->inCallback) probe->callbackReentry = true;
    probe->inCallback = true;
    const int index = probe->entered;
    if (index < 8) {
        probe->indexes[index] = task->id;
        probe->timestamps[index] = monotonicNs();
    }
    ++probe->entered;
    emit_task("callback-entry", task);
    ++probe->returned;
    emit_task("callback-return", task);
    probe->inCallback = false;
}

static void task_finish_callback(void *context)
{
    ProbeTask *task = context;
    ProbeState *probe = task->probe;
    task_callback(context);
    bool fifo = probe->entered == probe->enqueued && probe->returned == probe->entered;
    for (int i = 1; i < probe->entered; ++i) {
        if (probe->indexes[i] <= probe->indexes[i - 1] || probe->timestamps[i] < probe->timestamps[i - 1]) {
            fifo = false;
        }
    }
    emit_task(fifo && !probe->callbackReentry ? "pass" : "reentry-or-fifo-failure", task);
    exit(fifo && !probe->callbackReentry ? 0 : 5);
}

static void enqueue_task(dispatch_queue_t queue, int id, dispatch_function_t callback)
{
    ProbeTask *task = &tasks[state.enqueued];
    task->probe = &state;
    task->id = id;
    ++state.enqueued;
    dispatch_async_f(queue, task, callback);
}

static void global_init_callback(void *context)
{
    (void)context;
    emit("global-init-fired", -1);
}

static void first_batch_callback(void *context)
{
    ProbeTask *task = context;
    task_callback(context);
    emit_task("first-batch-complete", task);
    atomic_store_explicit(&firstBatchDone, 1, memory_order_release);
}

static void *requeue_worker_main(void *context)
{
    (void)context;
    const mach_port_t reply = mach_reply_port();
    for (int poll = 0; poll < 100000 && !atomic_load_explicit(&firstBatchDone, memory_order_acquire); ++poll) {
        mach_msg_header_t message = {0};
        message.msgh_local_port = reply;
        message.msgh_size = sizeof(message);
        (void)mach_msg(&message, MACH_RCV_MSG | MACH_RCV_TIMEOUT, 0,
            sizeof(message), reply, 0, MACH_PORT_NULL);
    }
    if (!atomic_load_explicit(&firstBatchDone, memory_order_acquire)) return NULL;
    dispatch_queue_t mainQueue = dispatch_get_main_queue();
    enqueue_task(mainQueue, 200, task_callback);
    enqueue_task(mainQueue, 201, task_callback);
    enqueue_task(mainQueue, 202, task_finish_callback);
    return NULL;
}

static int run_requeue(void)
{
    state.mode = "requeue";
    atomic_store_explicit(&firstBatchDone, 0, memory_order_relaxed);
    dispatch_queue_t mainQueue = dispatch_get_main_queue();
    enqueue_task(mainQueue, 10, task_callback);
    enqueue_task(mainQueue, 11, task_callback);
    enqueue_task(mainQueue, 100, first_batch_callback);
    pthread_t worker = {0};
    const int workerError = pthread_create(&worker, NULL, requeue_worker_main, NULL);
    if (workerError != 0) {
        emit("worker-create-failed", -1);
        return 2;
    }
    emit("dispatch-main-entry", -1);
    dispatch_main();
    return 3;
}

static void cf_requeue_waiting(CFRunLoopObserverRef observer, CFRunLoopActivity activity, void *info)
{
    (void)observer;
    (void)activity;
    (void)info;
    emit("before-waiting", -1);
}

static int run_cf_requeue(void)
{
    state.mode = "cf-requeue";
    atomic_store_explicit(&firstBatchDone, 0, memory_order_relaxed);
    // Authoritative pthread identity check for CF runloop ownership.
    pthread_t self = pthread_self();
    pthread_t mainTh = pthread_main_thread_np();
    CFRunLoopRef mainLoop = CFRunLoopGetMain();
    CFRunLoopRef currentLoop = CFRunLoopGetCurrent();
    fprintf(stderr,
        "SCHEDULING_PROBE_JSON {\"mode\":\"cf-requeue\",\"event\":\"pthread-ids\",\"self\":%llu,\"main\":%llu,\"pthreadEqual\":%d,\"mainLoop\":%llu,\"currentLoop\":%llu,\"runloopEqual\":%d}\n",
        (unsigned long long)(uintptr_t)self, (unsigned long long)(uintptr_t)mainTh,
        pthread_equal(self, mainTh) ? 1 : 0,
        (unsigned long long)(uintptr_t)mainLoop, (unsigned long long)(uintptr_t)currentLoop,
        mainLoop == currentLoop ? 1 : 0);
    fflush(stderr);
    // Ensure the main queue runloop handle is initialized before the first push
    // so the poke path has a valid port to send the wake to.
    mach_port_t mainPort = _dispatch_get_main_queue_port_4CF();
    fprintf(stderr,
        "SCHEDULING_PROBE_JSON {\"mode\":\"cf-requeue\",\"event\":\"main-queue-port\",\"port\":%u}\n",
        mainPort);
    fflush(stderr);
    dispatch_queue_t mainQueue = dispatch_get_main_queue();
    // Clean requeue: first batch now, worker submits the second batch after the
    // main thread sleeps, all via the real dispatch_async_f main-queue path.
    enqueue_task(mainQueue, 10, task_callback);
    enqueue_task(mainQueue, 11, task_callback);
    enqueue_task(mainQueue, 100, first_batch_callback);
    pthread_t worker = {0};
    const int workerError = pthread_create(&worker, NULL, requeue_worker_main, NULL);
    if (workerError != 0) {
        emit("worker-create-failed", -1);
        return 2;
    }
    CFRunLoopObserverRef observer = CFRunLoopObserverCreate(kCFAllocatorDefault,
        kCFRunLoopBeforeWaiting, true, 0, cf_requeue_waiting, NULL);
    if (!observer) {
        emit("observer-create-failed", -1);
        return 2;
    }
    CFRunLoopAddObserver(CFRunLoopGetCurrent(), observer, kCFRunLoopDefaultMode);
    CFRelease(observer);
    emit("cf-runloop-entry", -1);
    CFRunLoopRun();
    return 3;
}

static int run_dispatch_after(void)
{
    state.mode = "dispatch-after";
    dispatch_queue_t mainQueue = dispatch_get_main_queue();
    const int64_t delays[] = {100000000, 200000000, 300000000, 400000000};
    for (int i = 0; i < 4; ++i) {
        tasks[i].probe = &state;
        tasks[i].id = i;
        ++state.enqueued;
        emit_task("after-enqueue", &tasks[i]);
        dispatch_after_f(dispatch_time(DISPATCH_TIME_NOW, delays[i]), mainQueue,
            &tasks[i], i == 3 ? task_finish_callback : task_callback);
    }
    emit("dispatch-main-entry", -1);
    dispatch_main();
    return 3;
}

static void cf_timer_callback(CFRunLoopTimerRef timer, void *info)
{
    ProbeState *probe = info;
    probe_callback(probe);
    if (probe->entered == 3) {
        CFRunLoopTimerInvalidate(timer);
        emit("timer-invalidated", -1);
        finish_callback(probe);
    }
}

static int run_cf_timer(void)
{
    state.mode = "cf-timer";
    const CFTimeInterval now = CFAbsoluteTimeGetCurrent();
    CFRunLoopTimerContext context = {0, &state, NULL, NULL, NULL};
    CFRunLoopTimerRef timer = CFRunLoopTimerCreate(kCFAllocatorDefault,
        now + 0.1, 0.1, 0, 0, cf_timer_callback, &context);
    CFRunLoopTimerContext cancelledContext = {0, &state, NULL, NULL, NULL};
    CFRunLoopTimerRef cancelled = CFRunLoopTimerCreate(kCFAllocatorDefault,
        now + 0.05, 0, 0, 0, cf_timer_callback, &cancelledContext);
    if (!timer || !cancelled) {
        emit("timer-create-failed", -1);
        return 2;
    }
    state.enqueued = 4; // Three timer callbacks plus the final callback.
    CFRunLoopAddTimer(CFRunLoopGetCurrent(), timer, kCFRunLoopDefaultMode);
    CFRunLoopAddTimer(CFRunLoopGetCurrent(), cancelled, kCFRunLoopDefaultMode);
    CFRunLoopTimerInvalidate(cancelled);
    emit("cancel-before-first-fire", -1);
    CFRunLoopRun();
    return 3;
}

static int wait_kqueue(int fd, struct kevent *event, int timeoutMs)
{
    struct timespec timeout = {timeoutMs / 1000, (timeoutMs % 1000) * 1000000};
    return kevent(fd, NULL, 0, event, 1, &timeout);
}

static int run_kqueue(void)
{
    state.mode = "kqueue";
    const int fd = kqueue();
    if (fd < 0) {
        emit("kqueue-create-failed", -1);
        return 2;
    }
    struct kevent change = {0};
    EV_SET(&change, 1, EVFILT_TIMER, EV_ADD | EV_ENABLE | EV_ONESHOT,
        0, 100, 0); // Default EVFILT_TIMER units are milliseconds.
    if (kevent(fd, &change, 1, NULL, 0, NULL) != 0) {
        const int error = errno;
        fprintf(stderr,
            "SCHEDULING_PROBE_JSON {\"mode\":\"kqueue\",\"event\":\"timer-register-failed\",\"error\":%d,\"detail\":\"%s\"}\n",
            error, strerror(error));
        fflush(stderr);
        close(fd);
        return 3;
    }
    struct kevent event = {0};
    const int first = wait_kqueue(fd, &event, 2000);
    fprintf(stderr,
        "SCHEDULING_PROBE_JSON {\"mode\":\"kqueue\",\"event\":\"first-expiry\",\"result\":%d,\"filter\":%d,\"data\":%lld,\"udata\":%llu}\n",
        first, first > 0 ? event.filter : 0, first > 0 ? (long long)event.data : 0,
        (unsigned long long)event.udata);
    fflush(stderr);
    const int second = wait_kqueue(fd, &event, 200);
    fprintf(stderr,
        "SCHEDULING_PROBE_JSON {\"mode\":\"kqueue\",\"event\":\"one-shot-drain\",\"result\":%d}\n",
        second);
    fflush(stderr);
    EV_SET(&change, 2, EVFILT_TIMER, EV_ADD | EV_ENABLE, 0, 100, 0);
    kevent(fd, &change, 1, NULL, 0, NULL);
    EV_SET(&change, 2, EVFILT_TIMER, EV_DELETE, 0, 0, 0);
    kevent(fd, &change, 1, NULL, 0, NULL);
    const int deleted = wait_kqueue(fd, &event, 300);
    fprintf(stderr,
        "SCHEDULING_PROBE_JSON {\"mode\":\"kqueue\",\"event\":\"deleted-timer\",\"result\":%d}\n",
        deleted);
    fflush(stderr);
    close(fd);
    return first == 1 && second == 0 && deleted == 0 ? 0 : 5;
}

static int run_vm_map(void)
{
    state.mode = "vm-map";
    mach_vm_address_t address = 0;
    const mach_vm_size_t size = 0x10000;
    const kern_return_t result = mach_vm_map(mach_task_self(), &address, size, 0,
        VM_FLAGS_ANYWHERE, MACH_PORT_NULL, 0, 0,
        VM_PROT_READ | VM_PROT_WRITE, VM_PROT_READ | VM_PROT_WRITE, VM_INHERIT_COPY);
    fprintf(stderr,
        "SCHEDULING_PROBE_JSON {\"mode\":\"vm-map\",\"event\":\"map-result\",\"result\":%d,\"address\":%llu}\n",
        result, (unsigned long long)address);
    fflush(stderr);
    return result == KERN_SUCCESS ? 0 : 5;
}

static int run_thread_create(void)
{
    state.mode = "thread-create";
    thread_act_t thread = THREAD_NULL;
    const kern_return_t result = thread_create(mach_task_self(), &thread);
    fprintf(stderr,
        "SCHEDULING_PROBE_JSON {\"mode\":\"thread-create\",\"event\":\"create-result\",\"result\":%d,\"thread\":%u}\n",
        result, thread);
    fflush(stderr);
    if (result == KERN_SUCCESS) {
        const kern_return_t terminated = thread_terminate(thread);
        fprintf(stderr,
            "SCHEDULING_PROBE_JSON {\"mode\":\"thread-create\",\"event\":\"terminate-result\",\"result\":%d}\n",
            terminated);
        fflush(stderr);
        return terminated == KERN_SUCCESS ? 0 : 6;
    }
    return 5;
}

__attribute__((used)) static char runningMessage[] =
    "SCHEDULING_PROBE_JSON {\"mode\":\"thread-running\",\"event\":\"guest-entry\"}\n";

__attribute__((naked, noreturn)) static void running_entry(void)
{
    __asm__(
        "mov x0, #2\n"
        "adrp x1, _runningMessage@PAGE\n"
        "add x1, x1, _runningMessage@PAGEOFF\n"
        "mov x2, #70\n"
        "mov x16, #4\n"
        "svc #0x80\n"
        "brk #0\n"
    );
}

static int run_thread_running(void)
{
    state.mode = "thread-running";
    mach_vm_address_t stack = 0;
    const mach_vm_size_t stackSize = 1024 * 1024;
    const kern_return_t mapped = mach_vm_map(mach_task_self(), &stack, stackSize, 0,
        VM_FLAGS_ANYWHERE, MACH_PORT_NULL, 0, 0,
        VM_PROT_READ | VM_PROT_WRITE, VM_PROT_READ | VM_PROT_WRITE, VM_INHERIT_COPY);
    fprintf(stderr,
        "SCHEDULING_PROBE_JSON {\"mode\":\"thread-running\",\"event\":\"stack-map\",\"result\":%d,\"address\":%llu}\n",
        mapped, (unsigned long long)stack);
    fflush(stderr);
    if (mapped != KERN_SUCCESS) return 4;
    ProbeDynamicState initial = {0};
    initial.sp = (stack + stackSize) & ~0xfULL;
    initial.pc = (uint64_t)running_entry;
    initial.flags = 1; // NO_PTRAUTH: raw cache PC/SP representation.
    thread_act_t thread = THREAD_NULL;
    const kern_return_t created = thread_create_running(mach_task_self(), 6,
        (thread_state_t)&initial, 68, &thread);
    fprintf(stderr,
        "SCHEDULING_PROBE_JSON {\"mode\":\"thread-running\",\"event\":\"create-result\",\"result\":%d,\"thread\":%u}\n",
        created, thread);
    fflush(stderr);
    if (created != KERN_SUCCESS) return 5;
    CFRunLoopRun();
    return 0;
}

int main(int argc, char **argv)
{
    (void)argc;
    (void)argv;
    memset(&state, 0, sizeof(state));
    atomic_store_explicit(&workerDone, 0, memory_order_relaxed);
#if PROBE_MODE == MODE_MAIN_ASYNC
    return run_main_async();
#elif PROBE_MODE == MODE_DISPATCH_AFTER
    return run_dispatch_after();
#elif PROBE_MODE == MODE_CF_TIMER
    return run_cf_timer();
#elif PROBE_MODE == MODE_KQUEUE
    return run_kqueue();
#elif PROBE_MODE == MODE_VM_MAP
    return run_vm_map();
#elif PROBE_MODE == MODE_THREAD_CREATE
    return run_thread_create();
#elif PROBE_MODE == MODE_THREAD_RUNNING
    return run_thread_running();
#elif PROBE_MODE == MODE_REQUEUE
    return run_requeue();
#elif PROBE_MODE == MODE_CF_REQUEUE
    return run_cf_requeue();
#else
#error "Unsupported PROBE_MODE"
#endif
}
