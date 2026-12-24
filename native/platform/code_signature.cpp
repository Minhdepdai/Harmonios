#include "code_signature.h"
#include "cache_image.h"
#include "guest_files.h"

#include <cerrno>
#include <cstdint>
#include <cstring>
#include <fcntl.h>
#include <hilog/log.h>
#include <string>
#include <unistd.h>

using RustEntitlementsBlobFn = void (*)(void *ctx, uint32_t kind, const uint8_t *data, size_t len);

extern "C" const char *hm_rust_extract_code_signature(
    const char *path,
    bool nofollow,
    RustEntitlementsBlobFn onBlob,
    void *ctx);

namespace {
void AssignEntitlementsBlob(void *ctx, uint32_t kind, const uint8_t *data, size_t len)
{
    if (!ctx || !data || !len) return;
    auto *image = static_cast<HmCacheImage *>(ctx);
    auto &blob = (kind == 5) ? image->entitlementsXml : image->entitlementsDer;
    blob.assign(data, data + len);
}
} // namespace

std::string hm_prepare_code_signature(HmCacheImage &image)
{
    image.entitlementsXml.clear();
    image.entitlementsDer.clear();
    if (!image.executable || !*image.executable) return "code-signature-executable-missing";

    std::string hostExecutable(image.executable);
    bool nofollow = true;
    const bool alreadyHostPath =
        hostExecutable.rfind("/data/storage/", 0) == 0 ||
        hostExecutable.rfind("/data/app/", 0) == 0;
    if (!alreadyHostPath && image.fullSimulatorRoot && image.sysroot && image.sysroot[0]) {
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
        nofollow = false;
    }

    const char *err = hm_rust_extract_code_signature(
        hostExecutable.c_str(), nofollow, &AssignEntitlementsBlob, &image);
    if (err) {
        int testFd = ::open(hostExecutable.c_str(), O_RDONLY);
        int savedErrno = errno;
        if (testFd >= 0) ::close(testFd);
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosCodeSig",
            "hm_prepare_code_signature failed err=%{public}s path=%{public}s nofollow=%{public}d testFd=%{public}d errno=%{public}d(%{public}s)",
            err, hostExecutable.c_str(), nofollow ? 1 : 0, testFd, savedErrno, std::strerror(savedErrno));
    }
    return err ? std::string(err) : std::string();
}
