#include "code_signature.h"
#include "cache_image.h"
#include "guest_files.h"
#include <algorithm>
#include <cerrno>
#include <cstring>
#include <fcntl.h>
#include <sys/stat.h>
#include <unistd.h>
#include <vector>

namespace {
constexpr uint32_t MachMagic64 = 0xfeedfacf;
constexpr uint32_t FatMagic = 0xcafebabe;
constexpr uint32_t FatCigam = 0xbebafeca;
constexpr uint32_t CpuTypeArm64 = 0x0100000c;
constexpr uint32_t CodeSignatureCommand = 0x1d;
constexpr uint32_t EmbeddedSignatureMagic = 0xfade0cc0;
constexpr uint32_t XmlEntitlementsMagic = 0xfade7171;
constexpr uint32_t DerEntitlementsMagic = 0xfade7172;
constexpr uint32_t MaxCommandBytes = 16 * 1024 * 1024;
constexpr uint32_t MaxSignatureBytes = 32 * 1024 * 1024;

uint32_t Le32(const uint8_t *p) { uint32_t v; std::memcpy(&v, p, 4); return v; }
uint32_t Be32(const uint8_t *p) { return (uint32_t(p[0]) << 24) | (uint32_t(p[1]) << 16) | (uint32_t(p[2]) << 8) | p[3]; }

bool ReadAt(int fd, uint64_t offset, void *bytes, size_t size)
{
    auto *out = static_cast<uint8_t *>(bytes);
    while (size) {
        const auto n = pread(fd, out, size, static_cast<off_t>(offset));
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) return false;
        out += n; offset += n; size -= n;
    }
    return true;
}
}

std::string hm_prepare_code_signature(HmCacheImage &image)
{
    image.entitlementsXml.clear();
    image.entitlementsDer.clear();
    if (!image.executable || !*image.executable) return "code-signature-executable-missing";
    std::string hostExecutable(image.executable);
    int openFlags = O_RDONLY | O_CLOEXEC | O_NOFOLLOW;
    if (image.fullSimulatorRoot && image.sysroot && image.sysroot[0]) {
        std::string resolved;
        if (hm_sim_resolve_host_path(image.sysroot, image.executable, resolved)) {
            hostExecutable = std::move(resolved);
        } else {
            std::string root(image.sysroot);
            while (root.size() > 1 && root.back() == '/') root.pop_back();
            if (image.executable[0] == '/') {
                hostExecutable = root + image.executable;
            } else {
                hostExecutable = root + "/" + image.executable;
            }
        }
        openFlags = O_RDONLY | O_CLOEXEC;
    }
    const int fd = open(hostExecutable.c_str(), openFlags);
    if (fd < 0) return "code-signature-open-failed";
    struct stat info {};
    uint8_t header[32] {};
    if (fstat(fd, &info) || !S_ISREG(info.st_mode) || info.st_size < 32 || !ReadAt(fd, 0, header, sizeof(header))) {
        close(fd); return "code-signature-mach-o-header-invalid";
    }
    uint64_t sliceOffset = 0;
    uint64_t sliceSize = static_cast<uint64_t>(info.st_size);
    const uint32_t rawMagic = Le32(header);
    if (rawMagic == FatCigam || rawMagic == FatMagic) {
        const uint32_t nfat = Be32(header + 4);
        if (nfat == 0 || nfat > 16 || 8ULL + uint64_t(nfat) * 20ULL > sliceSize) {
            close(fd); return "code-signature-mach-o-header-invalid";
        }
        std::vector<uint8_t> arches(nfat * 20);
        if (!ReadAt(fd, 8, arches.data(), arches.size())) {
            close(fd); return "code-signature-mach-o-header-invalid";
        }
        bool foundArm64 = false;
        for (uint32_t i = 0; i < nfat; ++i) {
            const uint8_t *entry = arches.data() + i * 20;
            const uint32_t cpuType = Be32(entry);
            const uint32_t off = Be32(entry + 8);
            const uint32_t sz = Be32(entry + 12);
            if (cpuType == CpuTypeArm64 && sz >= 32 && uint64_t(off) + uint64_t(sz) <= sliceSize) {
                sliceOffset = off;
                sliceSize = sz;
                foundArm64 = true;
                break;
            }
        }
        if (!foundArm64 || !ReadAt(fd, sliceOffset, header, sizeof(header))) {
            close(fd); return "code-signature-mach-o-header-invalid";
        }
    }
    if (Le32(header) != MachMagic64) {
        close(fd); return "code-signature-mach-o-header-invalid";
    }
    const uint32_t commands = Le32(header + 16), commandBytes = Le32(header + 20);
    if (commands == 0 || commands > 4096 || commandBytes > MaxCommandBytes || commandBytes > sliceSize - 32) {
        close(fd); return "code-signature-load-command-limit";
    }
    std::vector<uint8_t> loadCommands(commandBytes);
    if (!ReadAt(fd, sliceOffset + 32, loadCommands.data(), loadCommands.size())) {
        close(fd); return "code-signature-load-command-read-failed";
    }
    uint32_t signatureOffset = 0, signatureSize = 0;
    for (uint32_t i = 0, at = 0; i < commands; ++i) {
        if (at > loadCommands.size() - 8) { close(fd); return "code-signature-load-command-overflow"; }
        const uint32_t command = Le32(loadCommands.data() + at), size = Le32(loadCommands.data() + at + 4);
        if (size < 8 || size > loadCommands.size() - at) { close(fd); return "code-signature-load-command-size-invalid"; }
        if (command == CodeSignatureCommand) {
            if (size < 16 || signatureOffset || signatureSize) { close(fd); return "code-signature-command-invalid"; }
            std::memcpy(&signatureOffset, loadCommands.data() + at + 8, 4);
            std::memcpy(&signatureSize, loadCommands.data() + at + 12, 4);
        }
        at += size;
    }
    if (!signatureOffset && !signatureSize) {
        // Unsigned Mach-O (e.g. open-source IPA built with CODE_SIGNING_ALLOWED=NO).
        // Leave entitlementsXml/entitlementsDer empty instead of failing startup.
        close(fd);
        return {};
    }
    if (!signatureOffset || signatureSize < 12 || signatureSize > MaxSignatureBytes ||
        signatureSize > sliceSize || signatureOffset > sliceSize - signatureSize) {
        close(fd); return "code-signature-range-invalid";
    }
    std::vector<uint8_t> signature(signatureSize);
    if (!ReadAt(fd, sliceOffset + signatureOffset, signature.data(), signature.size())) {
        close(fd); return "code-signature-read-failed";
    }
    close(fd);
    // LC_CODE_SIGNATURE.datasize includes zero padding after the embedded
    // superblob. The superblob's own length is therefore the authoritative
    // bound for every index and blob entry.
    const uint32_t embeddedSize = Be32(signature.data() + 4);
    if (Be32(signature.data()) != EmbeddedSignatureMagic || embeddedSize < 12 || embeddedSize > signature.size()) {
        return "code-signature-superblob-invalid";
    }
    const uint32_t count = Be32(signature.data() + 8);
    if (count > 256 || 12 + count * 8 > embeddedSize) return "code-signature-index-overflow";
    for (uint32_t i = 0; i < count; ++i) {
        const uint32_t type = Be32(signature.data() + 12 + i * 8);
        const uint32_t offset = Be32(signature.data() + 16 + i * 8);
        if (type != 5 && type != 7) continue;
        if (offset > embeddedSize - 8) return "code-signature-blob-offset-invalid";
        const uint32_t magic = Be32(signature.data() + offset), length = Be32(signature.data() + offset + 4);
        if (length < 8 || length > embeddedSize - offset ||
            (type == 5 && magic != XmlEntitlementsMagic) || (type == 7 && magic != DerEntitlementsMagic) ||
            length > 1024 * 1024) return "code-signature-entitlements-invalid";
        auto &blob = type == 5 ? image.entitlementsXml : image.entitlementsDer;
        blob.assign(signature.begin() + offset, signature.begin() + offset + length);
    }
    // Ad-hoc signed IPAs (e.g. Feather, AppDB) legitimately carry a valid
    // LC_CODE_SIGNATURE superblob without XML/DER entitlement blobs.
    return {};
}
