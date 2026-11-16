#include "signed_probe_mapping.h"
#include <dlfcn.h>
std::string MapSignedProbe(const char *libraryName,const char *symbolName,SignedProbeView (&views)[2],uint64_t addend,SignedProbeLimits limits) {
    auto error=[](const std::string &stage){return "{\"passed\":false,\"stage\":\""+stage+"\"}";};
    // Keep the original library resident: descriptors still refer to its data.
    void *library=dlopen(libraryName,RTLD_NOW|RTLD_LOCAL);
    if(!library)return error("dlopen-signed-fixture");
    auto *anchor=dlsym(library,symbolName);
    if(!anchor)return error("fixture-anchor");
    for(auto &view:views) {
        auto stage=hm_map_signed_guest_view(anchor,view,addend,limits);
        if(!stage.empty())return error(stage);
    }
    return {};
}
