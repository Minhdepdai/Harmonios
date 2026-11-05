#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/event.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <unistd.h>

#ifndef NET_ECHO_HOST
#define NET_ECHO_HOST "10.0.0.2"
#endif
#ifndef NET_ECHO_PORT
#define NET_ECHO_PORT 51097
#endif

static const uint8_t kSendRecv[] = "Harmonios NET-1 raw send/recv!!";
static const uint8_t kSendTo[] = "Harmonios NET-1 Darwin socket!!";
static const uint8_t kWrite[] = "Harmonios NET-1 read/write FD!!";
static const char kExpectedHash[] = "b1940ecf606ab4f3e98439fd84b241c8ca05ef42ad52078285282bbb220c7f33";

static void Log(const char *event, int value, int expected, const char *detail)
{
    char line[768];
    const int length = snprintf(line, sizeof(line),
        "NET_GUEST_JSON {\"event\":\"%s\",\"value\":%d,\"expected\":%d,\"detail\":\"%s\"}\n",
        event, value, expected, detail);
    if (length <= 0) return;
    const size_t size = (size_t)length < sizeof(line) ? (size_t)length : sizeof(line) - 1;
    size_t written = 0;
    while (written < size) {
        const ssize_t count = write(STDERR_FILENO, line + written, size - written);
        if (count < 0 && errno == EINTR) continue;
        if (count <= 0) return;
        written += (size_t)count;
    }
}

static struct sockaddr_in Address(const char *ipv4, uint16_t port)
{
    struct sockaddr_in address;
    memset(&address, 0, sizeof(address));
    address.sin_len = sizeof(address);
    address.sin_family = AF_INET;
    address.sin_port = htons(port);
    inet_pton(AF_INET, ipv4, &address.sin_addr);
    return address;
}

static int SendBytes(int fd, const uint8_t *bytes, size_t length, int api, size_t *total)
{
    size_t offset = 0;
    while (offset < length) {
        ssize_t count;
        if (api == 0) {
            count = send(fd, bytes + offset, length - offset, MSG_NOSIGNAL);
        } else if (api == 1) {
            count = sendto(fd, bytes + offset, length - offset, MSG_NOSIGNAL, NULL, 0);
        } else {
            count = write(fd, bytes + offset, length - offset);
        }
        if (count < 0) {
            const int error = errno;
            if (error == EINTR) continue;
            return error;
        }
        if (count == 0) return EPIPE;
        offset += (size_t)count;
        *total += (size_t)count;
    }
    return 0;
}

static int ReceiveBytes(int fd, uint8_t *bytes, size_t length, int api, size_t *total)
{
    size_t offset = 0;
    while (offset < length) {
        ssize_t count;
        if (api == 0) {
            count = recv(fd, bytes + offset, length - offset, 0);
        } else if (api == 1) {
            count = recvfrom(fd, bytes + offset, length - offset, 0, NULL, NULL);
        } else {
            count = read(fd, bytes + offset, length - offset);
        }
        if (count < 0) {
            const int error = errno;
            if (error == EINTR) continue;
            return error;
        }
        if (count == 0) return EPIPE;
        offset += (size_t)count;
        *total += (size_t)count;
    }
    return 0;
}

static int CheckSocketCreateClose(void)
{
    const int fd = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (fd < 0) {
        const int error = errno;
        Log("socket_create", error, 0, "socket failed");
        return error;
    }
    Log("socket_create", fd, fd, "guest socket created");
    const int result = close(fd);
    const int error = result == 0 ? 0 : errno;
    Log("socket_close", error, 0, result == 0 ? "guest socket closed" : "close failed");
    return error;
}

static int SetNonblocking(int fd)
{
    const int original = fcntl(fd, F_GETFL, 0);
    if (original < 0 || fcntl(fd, F_SETFL, original | O_NONBLOCK) < 0) return errno;
    const int flags = fcntl(fd, F_GETFL, 0);
    return (flags & O_NONBLOCK) ? 0 : EINVAL;
}

static int CheckSocketError(int fd, int expected, const char *event)
{
    int value = -1;
    socklen_t length = sizeof(value);
    if (getsockopt(fd, SOL_SOCKET, SO_ERROR, &value, &length) != 0) {
        const int error = errno;
        Log(event, error, expected, "getsockopt failed");
        return error;
    }
    Log(event, value, expected, length == sizeof(value) ? "SO_ERROR" : "short SO_ERROR");
    if (length != sizeof(value) || value != expected) return EINVAL;
    value = -1;
    length = sizeof(value);
    if (getsockopt(fd, SOL_SOCKET, SO_ERROR, &value, &length) != 0) return errno;
    Log("socket_error_clear", value, 0, "second SO_ERROR read");
    return value == 0 ? 0 : EINVAL;
}

static int WaitPollWrite(int fd)
{
    struct pollfd item;
    memset(&item, 0, sizeof(item));
    item.fd = fd;
    item.events = POLLOUT;
    const int result = poll(&item, 1, 5000);
    const int error = result < 0 ? errno : 0;
    Log("poll_write", result == 1 ? (int)item.revents : error, POLLOUT,
        result == 1 ? "nonblocking connect poll" : "poll failed or timed out");
    return result == 1 && (item.revents & POLLOUT) ? 0 : (error ? error : EIO);
}

static int WaitSelectWrite(int fd)
{
    fd_set writes;
    FD_ZERO(&writes);
    FD_SET(fd, &writes);
    struct timeval timeout;
    memset(&timeout, 0, sizeof(timeout));
    const int result = select(fd + 1, NULL, &writes, NULL, &timeout);
    const int error = result < 0 ? errno : 0;
    Log("select_write", result, 1, result == 1 ? "nonblocking connect select" : "select failed");
    return result == 1 && FD_ISSET(fd, &writes) ? 0 : (error ? error : EIO);
}

static int WaitKqueue(int fd, int16_t filter, const char *event)
{
    const int queue = kqueue();
    if (queue < 0) return errno;
    struct kevent change;
    memset(&change, 0, sizeof(change));
    change.ident = (uintptr_t)fd;
    change.filter = filter;
    change.flags = EV_ADD | EV_ENABLE | EV_ONESHOT;
    change.udata = (void *)(uintptr_t)fd;
    struct kevent output;
    memset(&output, 0, sizeof(output));
    const struct timespec timeout = {5, 0};
    const int result = kevent(queue, &change, 1, &output, 1, &timeout);
    const int error = result < 0 ? errno : 0;
    const int closeError = close(queue) == 0 ? 0 : errno;
    char detail[96];
    snprintf(detail, sizeof(detail), "data=%lld udata=%llu", (long long)output.data,
        (unsigned long long)(uintptr_t)output.udata);
    Log(event, result == 1 ? output.filter : (error ? error : closeError), filter, detail);
    return result == 1 && output.filter == filter && output.ident == (uintptr_t)fd && !closeError ?
        0 : (error ? error : closeError ? closeError : EIO);
}

static int CheckNonblockingRefused(void)
{
    const int fd = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (fd < 0) return errno;
    int error = SetNonblocking(fd);
    if (error) {
        close(fd);
        return error;
    }
    struct sockaddr_in address = Address("127.0.0.1", 1);
    const int result = connect(fd, (const struct sockaddr *)&address, sizeof(address));
    error = result == 0 ? 0 : errno;
    int observed = error;
    if (error == EINPROGRESS) {
        error = WaitPollWrite(fd);
        if (!error) {
            error = CheckSocketError(fd, ECONNREFUSED, "connect_refused");
            if (!error) observed = ECONNREFUSED;
        }
    }
    close(fd);
    Log("connect_refused", observed, ECONNREFUSED,
        observed == ECONNREFUSED ? "nonblocking refused completed" : "unexpected refused result");
    if (observed == ECONNREFUSED) return 0;
    return error ? error : EINVAL;
}

static int ConnectNonblocking(void)
{
    const int fd = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (fd < 0) return -1;
    int error = SetNonblocking(fd);
    if (error) {
        close(fd);
        return -1;
    }
    struct sockaddr_in address = Address(NET_ECHO_HOST, NET_ECHO_PORT);
    const int result = connect(fd, (const struct sockaddr *)&address, sizeof(address));
    error = result == 0 ? 0 : errno;
    Log("nonblocking_connect", error, error,
        result == 0 ? "immediate connect" : "EINPROGRESS connect");
    if (result != 0 && error != EINPROGRESS) {
        close(fd);
        return -1;
    }
    if (result != 0) {
        error = WaitPollWrite(fd);
        if (!error) error = WaitSelectWrite(fd);
        if (!error) error = WaitKqueue(fd, EVFILT_WRITE, "kevent_write");
    }
    if (!error) error = CheckSocketError(fd, 0, "socket_error_connect");
    if (!error) {
        const int flags = fcntl(fd, F_GETFL, 0);
        if (flags < 0 || fcntl(fd, F_SETFL, flags & ~O_NONBLOCK) < 0) {
            error = errno;
        } else {
            Log("blocking_restore", 0, 0, "blocking mode restored for echo phase");
        }
    }
    if (error) {
        Log("echo_connect", error, 0, "nonblocking connect completion failed");
        close(fd);
        return -1;
    }
    Log("echo_connect", 0, 0, "nonblocking connect completed");
    return fd;
}

int main(void)
{
    Log("start", NET_ECHO_PORT, NET_ECHO_PORT, NET_ECHO_HOST);
    int error = CheckSocketCreateClose();
    if (error) return 1;
    error = CheckNonblockingRefused();
    if (error) return 2;
    const int fd = ConnectNonblocking();
    if (fd < 0) return 3;

    static const uint8_t *payloads[] = {kSendRecv, kSendTo, kWrite};
    uint8_t replies[3][sizeof(kSendTo) - 1];
    size_t sent = 0;
    size_t received = 0;
    for (int api = 0; api < 3; ++api) {
        const size_t length = sizeof(kSendTo) - 1;
        error = SendBytes(fd, payloads[api], length, api, &sent);
        if (error) {
            Log("echo_send", error, 0, "send/sendto/write failed");
            shutdown(fd, SHUT_RDWR);
            close(fd);
            return 6 + api;
        }
        if (api == 0) {
            error = WaitKqueue(fd, EVFILT_READ, "kevent_read");
            if (error) {
                shutdown(fd, SHUT_RDWR);
                close(fd);
                return 9;
            }
        }
        error = ReceiveBytes(fd, replies[api], length, api, &received);
        if (error) {
            Log("echo_receive", error, 0, "recv/recvfrom/read failed");
            shutdown(fd, SHUT_RDWR);
            close(fd);
            return 9 + api;
        }
        if (memcmp(replies[api], payloads[api], length) != 0) {
            Log("echo_mismatch", api, 0, "payload mismatch");
            shutdown(fd, SHUT_RDWR);
            close(fd);
            return 12;
        }
        Log("echo_round_trip", api, api,
            api == 0 ? "send/recv matched" : api == 1 ? "sendto/recvfrom matched" : "write/read matched");
    }

    error = shutdown(fd, SHUT_RDWR) == 0 ? 0 : errno;
    Log("shutdown", error, 0, error ? "shutdown failed" : "SHUT_RDWR");
    const int closeError = close(fd) == 0 ? 0 : errno;
    Log("close", closeError, 0, closeError ? "close failed" : "descriptor closed");
    if (error || closeError) return 13;

    Log("pass", (int)received, 93, kExpectedHash);
    return sent == 93 && received == 93 ? 0 : 14;
}
