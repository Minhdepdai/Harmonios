#include "code_signature.h"
#include "cache_image.h"
#include "guest_files.h"

#include <cstdint>
#include <string>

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
        nofollow = false;
    }

    const char *err = hm_rust_extract_code_signature(
        hostExecutable.c_str(), nofollow, &AssignEntitlementsBlob, &image);
    return err ? std::string(err) : std::string();
}
