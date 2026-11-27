#pragma once

#include <cerrno>
#include <cstdint>

// Translate a host libc errno to the positive Darwin errno used by the guest.
// Keep host spellings in the switch: values differ between macOS, Linux/OHOS,
// and Darwin. EWOULDBLOCK is deliberately omitted because it aliases EAGAIN.
inline uint32_t HmDarwinError(int error)
{
    switch (error) {
        case 0: return 0;
        case EPERM: return 1;
        case ENOENT: return 2;
        case EINTR: return 4;
        case EIO: return 5;
        case EBADF: return 9;
        case ENOMEM: return 12;
        case EACCES: return 13;
        case EFAULT: return 14;
        case EEXIST: return 17;
        case EXDEV: return 18;
        case ENOTDIR: return 20;
        case EISDIR: return 21;
        case EINVAL: return 22;
        case ENFILE: return 23;
        case EMFILE: return 24;
        case ENOSPC: return 28;
        case ESPIPE: return 29;
        case EROFS: return 30;
        case EPIPE: return 32;
        case EAGAIN: return 35;
        case EINPROGRESS: return 36;
        case EALREADY: return 37;
        case ENOTSOCK: return 38;
        case EDESTADDRREQ: return 39;
        case EMSGSIZE: return 40;
        case EPROTOTYPE: return 41;
        case ENOPROTOOPT: return 42;
        case EPROTONOSUPPORT: return 43;
#if defined(ENOTSUP) && ENOTSUP != EOPNOTSUPP
        case ENOTSUP: return 45;
#endif
        case EOPNOTSUPP: return 102;
        case EAFNOSUPPORT: return 47;
        case EADDRINUSE: return 48;
        case EADDRNOTAVAIL: return 49;
        case ENETDOWN: return 50;
        case ENETUNREACH: return 51;
        case ENETRESET: return 52;
        case ECONNABORTED: return 53;
        case ECONNRESET: return 54;
        case ENOBUFS: return 55;
        case EISCONN: return 56;
        case ENOTCONN: return 57;
        case ESHUTDOWN: return 58;
        case ETIMEDOUT: return 60;
        case ECONNREFUSED: return 61;
        case ELOOP: return 62;
        case ENAMETOOLONG: return 63;
        case EHOSTUNREACH: return 65;
        case ENOTEMPTY: return 66;
        case EDQUOT: return 69;
        case ENOSYS: return 78;
        case EOVERFLOW: return 84;
        default: return 5;
    }
}
