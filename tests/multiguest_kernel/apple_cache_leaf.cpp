// Executes only a known leaf from the already-installed, pinned Apple cache.
// No cache data pager, dyld, UIKit or ObjC state is initialized here.
#include "signed_probe_mapping.h"
#include <dlfcn.h>
#include <array>
#include <cstring>
#include <sstream>
#include <string>
static SignedProbeView cacheViews[2];
std::string RunAppleCacheLeafProbe() {
    void *cache=dlopen("libhm_ioscache.so",RTLD_NOW|RTLD_LOCAL);
    if (!cache) return "{\"passed\":false,\"stage\":\"cache-dlopen\"}";
    auto *base=static_cast<const unsigned char *>(dlsym(cache,"hm_ios_cache_base"));
    const unsigned char uuid[16]={0x55,0xc7,0x2a,0x0a,0x0b,0xfa,0x3c,0xd1,0xb1,0x8c,0xa8,0x3f,0xf3,0x41,0x1a,0xc3};
    if (!base || std::memcmp(base,"dyld_v1  arm64e",14) || std::memcmp(base+88,uuid,16))
        return "{\"passed\":false,\"stage\":\"cache-identity\"}";
    constexpr uint64_t offset=204966112; // __platform_strlen; resolved from this UUID's export trie.
    const unsigned char expected[16]={0x01,0xec,0x7c,0x92,0x20,0x00,0xc0,0x3d,0xc3,0xf9,0xff,0x10,0x62,0x04,0xc1,0x3c};
    if (std::memcmp(base+offset,expected,16)) return "{\"passed\":false,\"stage\":\"leaf-bytes\"}";
    const auto error=MapSignedProbe("libhm_ioscache.so","hm_ios_cache_base",cacheViews,offset,
        {8ULL*1024*1024*1024,1024});
    if (!error.empty()) return error;
    using Strlen=size_t(*)(const char *);
    auto original=reinterpret_cast<Strlen>(cacheViews[0].originalEntry);
    auto a=reinterpret_cast<Strlen>(cacheViews[0].entry),b=reinterpret_cast<Strlen>(cacheViews[1].entry);
    alignas(4096) std::array<char,8192> text {};
    bool passed=true; size_t cases=0;
    for (size_t start: {0U,1U,15U,16U,31U,2047U}) {
        for (size_t count: {0U,1U,17U,100U,1023U}) {
            text.fill('a'); text[start+count]=0;
            passed &= original(text.data()+start)==count && a(text.data()+start)==count && b(text.data()+start)==count;
            ++cases;
        }
    }
    std::ostringstream out;
    out<<"{\"passed\":"<<(passed?"true":"false")<<",\"cacheUUID\":\"55c72a0a0bfa3cd1b18ca83ff3411ac3\",\"symbol\":\"__platform_strlen\",\"cases\":"<<cases
       <<",\"views\":2,\"viewSpanBytes\":"<<cacheViews[0].size<<",\"appleCodeExecuted\":true,\"dyldExecuted\":false,\"appleWritableStateInitialized\":false,\"fullIOSAppAcceptance\":false}";
    return out.str();
}
