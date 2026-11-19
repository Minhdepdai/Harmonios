// Exercise production VM mappings without loading Apple firmware or signed AOT.
#define HM_HAS_IOS_CACHE 1
#ifdef __APPLE__
#include <sys/random.h>
#endif
#include "../native/platform/cache_image.cpp"
#include <cassert>
#include <iostream>
int32_t hm_objc_aot_reserve(const void *,uint64_t *,uint64_t,uint64_t,uint32_t,uint32_t) { return -1; }
int32_t hm_objc_aot_deallocate(const void *,uint64_t,uint64_t) { return -1; }
int main() {
    HmCacheImage a,b;
    a.memory=std::make_shared<HmCacheMemory>();
    b.memory=std::make_shared<HmCacheMemory>();
    uint64_t address=0;
    assert(hm_guest_vm_map(&a,&address,0xc000,0x3fff,0x33000003,3)==0);
    assert(address && !(address&0x3fff));
    auto *bytes=reinterpret_cast<uint8_t *>(address);
    for (size_t i=0;i<0xc000;++i) assert(bytes[i]==0);
    bytes[0]=17;bytes[0x8000]=29;
    assert(a.memory->anonymousRegions[0].purgeable);
    assert(hm_guest_vm_deallocate(&b,address,0x4000)==1);
    assert(hm_guest_vm_deallocate(&a,address+0x4000,0x4000)==0);
    assert(bytes[0]==17 && bytes[0x8000]==29);
    assert(a.memory->anonymousRegions[0].purgeable && a.memory->anonymousRegions[1].purgeable);
    assert(hm_guest_vm_deallocate(&a,address,0x4000)==0);
    assert(hm_guest_vm_deallocate(&a,address+0x8000,0x4000)==0);
    assert(!a.memory->anonymousRegions[0].purgeable && !a.memory->anonymousRegions[1].purgeable);
    address=0;
    assert(hm_guest_vm_map(&a,&address,0x4000,0x3fff,5,3)==46);
    assert(hm_guest_vm_map(&a,&address,0x4000,0x3fff,3,7)==2);
    assert(hm_guest_vm_map(&a,&address,0x4000,0x3fff,1,3)==0);
    assert(!a.memory->anonymousRegions[0].purgeable);
    assert(hm_guest_vm_deallocate(&a,address,0x4000)==0);
    std::cout << "Purgeable initial VM: zero fill, ownership, split and release passed\n";
}
