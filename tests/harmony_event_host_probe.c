// Standalone Native API capability probe. No app, guest runtime or clock changes.
// Run under hdc shell; HAP-sandbox behavior still needs a separate validation.
#define _GNU_SOURCE
#include <errno.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <sys/epoll.h>
#include <sys/eventfd.h>
#include <sys/timerfd.h>
#include <time.h>
#include <unistd.h>

static int failures;

static void result(const char *name, int ok, int error)
{
    printf("{\"test\":\"%s\",\"passed\":%s,\"error\":%d}\n",
        name, ok ? "true" : "false", ok ? 0 : error);
    if (!ok) ++failures;
}

static int wait_event(int ep, struct epoll_event *event, int timeout_ms)
{
    int n;
    do { n = epoll_wait(ep, event, 1, timeout_ms); } while (n < 0 && errno == EINTR);
    return n;
}

struct waiter {
    int ep, fd, ok, error;
    pthread_key_t key;
};

static void *wait_thread(void *context)
{
    struct waiter *w = context;
    int rc = pthread_setspecific(w->key, w);
    struct epoll_event event = {0};
    uint64_t count = 0;
    int n = wait_event(w->ep, &event, 2000);
    w->ok = rc == 0 && pthread_getspecific(w->key) == w && n == 1 &&
        event.data.u64 == 0x123456789abcdef0ULL &&
        read(w->fd, &count, sizeof(count)) == sizeof(count) && count == 2;
    w->error = w->ok ? 0 : (rc ? rc : errno);
    return NULL;
}

static void test_wakeup(void)
{
    int ep = epoll_create1(EPOLL_CLOEXEC);
    int fd = eventfd(0, EFD_NONBLOCK | EFD_CLOEXEC);
    if (ep < 0 || fd < 0) {
        result("epoll_eventfd_create", 0, errno);
        if (ep >= 0) close(ep);
        if (fd >= 0) close(fd);
        return;
    }
    struct epoll_event event = {.events = EPOLLIN | EPOLLONESHOT};
    event.data.u64 = 0x123456789abcdef0ULL;
    struct waiter w = {.ep = ep, .fd = fd};
    int rc = pthread_key_create(&w.key, NULL);
    if (rc != 0) { result("pthread_key_create", 0, rc); goto cleanup; }
    if (epoll_ctl(ep, EPOLL_CTL_ADD, fd, &event) != 0) {
        result("epoll_ctl_add", 0, errno); goto key_cleanup;
    }
    pthread_t thread;
    rc = pthread_create(&thread, NULL, wait_thread, &w);
    if (rc != 0) { result("pthread_create", 0, rc); goto key_cleanup; }
    uint64_t two = 2;
    int wrote = write(fd, &two, sizeof(two)) == sizeof(two);
    rc = pthread_join(thread, NULL);
    result("pthread_tls_eventfd_epoll_wakeup", wrote && rc == 0 && w.ok,
        rc ? rc : w.error);
    uint64_t one = 1, count = 0;
    wrote = write(fd, &one, sizeof(one)) == sizeof(one);
    int quiet = wait_event(ep, &event, 0) == 0;
    event.events = EPOLLIN | EPOLLONESHOT;
    event.data.u64 = 0x123456789abcdef0ULL;
    int rearmed = epoll_ctl(ep, EPOLL_CTL_MOD, fd, &event) == 0;
    int received = wait_event(ep, &event, 1000) == 1 &&
        read(fd, &count, sizeof(count)) == sizeof(count) && count == 1;
    result("epoll_oneshot_rearm", wrote && quiet && rearmed && received, errno);
key_cleanup:
    pthread_key_delete(w.key);
cleanup:
    close(fd);
    close(ep);
}

static int64_t nanoseconds(struct timespec t)
{
    return (int64_t)t.tv_sec * 1000000000LL + t.tv_nsec;
}

static void test_timer(clockid_t clock, const char *name, int extra_flags)
{
    int ep = epoll_create1(EPOLL_CLOEXEC);
    int fd = timerfd_create(clock, TFD_NONBLOCK | TFD_CLOEXEC);
    if (ep < 0 || fd < 0) {
        result(name, 0, errno);
        if (ep >= 0) close(ep);
        if (fd >= 0) close(fd);
        return;
    }
    struct epoll_event event = {.events = EPOLLIN};
    event.data.u64 = 7;
    struct timespec now = {0}, after = {0};
    struct itimerspec timer = {0};
    int ok = epoll_ctl(ep, EPOLL_CTL_ADD, fd, &event) == 0 &&
        clock_gettime(clock, &now) == 0;
    int64_t deadline = nanoseconds(now) + 20000000LL;
    timer.it_value.tv_sec = deadline / 1000000000LL;
    timer.it_value.tv_nsec = deadline % 1000000000LL;
    ok = ok && timerfd_settime(fd, TFD_TIMER_ABSTIME | extra_flags, &timer, NULL) == 0;
    uint64_t count = 0;
    ok = ok && wait_event(ep, &event, 2000) == 1 &&
        event.data.u64 == 7 && read(fd, &count, sizeof(count)) == sizeof(count) && count == 1 &&
        clock_gettime(clock, &after) == 0 && nanoseconds(after) >= deadline;
    result(name, ok, ok ? 0 : errno);
    if (clock == CLOCK_MONOTONIC) {
        timer.it_value.tv_sec = 0;
        timer.it_value.tv_nsec = 10000000;
        ok = timerfd_settime(fd, 0, &timer, NULL) == 0;
        timer.it_value.tv_nsec = 0;
        ok = ok && timerfd_settime(fd, 0, &timer, NULL) == 0 &&
            wait_event(ep, &event, 30) == 0;
        result("timerfd_disarm", ok, ok ? 0 : errno);
    }
    close(fd);
    close(ep);
}

static void test_condition(void)
{
    pthread_condattr_t attr;
    int rc = pthread_condattr_init(&attr);
    if (rc) { result("condattr_init", 0, rc); return; }
    rc = pthread_condattr_setclock(&attr, CLOCK_MONOTONIC);
    if (rc) {
        result("condition_monotonic_clock", 0, rc);
        pthread_condattr_destroy(&attr);
        return;
    }
    pthread_cond_t condition;
    rc = pthread_cond_init(&condition, &attr);
    pthread_condattr_destroy(&attr);
    if (rc) { result("cond_init", 0, rc); return; }
    pthread_mutex_t mutex = PTHREAD_MUTEX_INITIALIZER;
    struct timespec until;
    clock_gettime(CLOCK_MONOTONIC, &until);
    until.tv_nsec += 10000000;
    if (until.tv_nsec >= 1000000000) { ++until.tv_sec; until.tv_nsec -= 1000000000; }
    pthread_mutex_lock(&mutex);
    do { rc = pthread_cond_timedwait(&condition, &mutex, &until); } while (rc == 0);
    pthread_mutex_unlock(&mutex);
    result("condition_monotonic_timeout", rc == ETIMEDOUT, rc == ETIMEDOUT ? 0 : rc);
    pthread_cond_destroy(&condition);
    pthread_mutex_destroy(&mutex);
}

int main(void)
{
    test_wakeup();
    test_timer(CLOCK_MONOTONIC, "timerfd_monotonic_absolute", 0);
    test_timer(CLOCK_BOOTTIME, "timerfd_boottime_absolute", 0);
    test_timer(CLOCK_REALTIME, "timerfd_realtime_cancel_on_set_flag", TFD_TIMER_CANCEL_ON_SET);
    test_condition();
    printf("{\"summary\":true,\"failures\":%d}\n", failures);
    return failures ? 1 : 0;
}
