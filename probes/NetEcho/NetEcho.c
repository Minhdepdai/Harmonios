#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/socket.h>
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

static int CheckConnectRefused(void)
{
    const int fd = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (fd < 0) return errno;
    struct sockaddr_in address = Address("127.0.0.1", 1);
    const int result = connect(fd, (const struct sockaddr *)&address, sizeof(address));
    const int error = result == 0 ? 0 : errno;
    close(fd);
    Log("connect_refused", error, ECONNREFUSED,
        error == ECONNREFUSED ? "loopback port 1 refused" : "unexpected connect result");
    return error == ECONNREFUSED ? 0 : (error ? error : EINVAL);
}

static int CheckNonblockingConnect(void)
{
    const int fd = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (fd < 0) return errno;
    const int original = fcntl(fd, F_GETFL, 0);
    if (original < 0 || fcntl(fd, F_SETFL, original | O_NONBLOCK) < 0) {
        const int error = errno;
        close(fd);
        Log("nonblocking_fcntl", error, 0, "fcntl failed");
        return error;
    }
    const int flags = fcntl(fd, F_GETFL, 0);
    struct sockaddr_in address = Address("192.0.2.1", 9);
    const int result = connect(fd, (const struct sockaddr *)&address, sizeof(address));
    const int error = result == 0 ? 0 : errno;
    close(fd);
    Log("nonblocking_connect", error, EINPROGRESS,
        (flags & O_NONBLOCK) ? "TEST-NET-1 nonblocking connect" : "O_NONBLOCK missing");
    if ((flags & O_NONBLOCK) == 0 || result == 0 || error != EINPROGRESS) {
        return error ? error : EINVAL;
    }
    return 0;
}

int main(void)
{
    Log("start", NET_ECHO_PORT, NET_ECHO_PORT, NET_ECHO_HOST);
    int error = CheckSocketCreateClose();
    if (error) return 1;
    error = CheckConnectRefused();
    if (error) return 2;
    error = CheckNonblockingConnect();
    if (error) return 3;

    const int fd = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (fd < 0) {
        Log("echo_socket", errno, 0, "socket failed");
        return 4;
    }
    struct sockaddr_in address = Address(NET_ECHO_HOST, NET_ECHO_PORT);
    if (connect(fd, (const struct sockaddr *)&address, sizeof(address)) != 0) {
        error = errno;
        Log("echo_connect", error, 0, "connect failed");
        close(fd);
        return 5;
    }
    Log("echo_connect", 0, 0, "connected");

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
