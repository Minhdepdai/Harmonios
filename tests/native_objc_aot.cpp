#include "objc_aot.h"
#include "cache_image.h"
#include "objc_trampolines.h"
#include <array>
#include <cassert>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <unistd.h>

extern "C" {
alignas(0x4000) extern const uint8_t hm_objc_image[0x14000] = {};
alignas(0x4000) uint8_t hm_objc_pool_0[0x10000] {};
alignas(0x4000) uint8_t hm_objc_pool_1[0x10000] {};
}
using Memory = std::array<uint8_t, 128>;
extern "C" uint32_t hm_guest_copy_in(const void *context, uint64_t address, uint8_t *out, size_t size)
{
    const auto &image=*static_cast<const HmCacheImage *>(context);
    const auto &bytes=*reinterpret_cast<const Memory *>(image.stack);
    if (size > bytes.size() || address > bytes.size() - size) return 14;
    std::memcpy(out, bytes.data()+address, size);
    return 0;
}
extern "C" uint32_t hm_guest_copy_out(const void *context, uint64_t address, const uint8_t *input, size_t size)
{
    const auto &image=*static_cast<const HmCacheImage *>(context);
    auto &bytes=*reinterpret_cast<Memory *>(image.stack);
    if (size > bytes.size() || address > bytes.size() - size) return 14;
    std::memcpy(bytes.data()+address, input, size);
    return 0;
}
int main()
{
    char path[] = "/tmp/harmonios-aot-test-XXXXXX";
    const int fd = mkstemp(path);
    assert(fd >= 0);
    unlink(path);
    assert(write(fd, hm_objc_image, HM_OBJC_FILESIZE) == HM_OBJC_FILESIZE);
    Memory memory {};
    HmCacheImage image;image.stack=memory.data();image.stackSize=memory.size();
    uint64_t signature[] = {0, HM_OBJC_SIGNATUREOFFSET, HM_OBJC_SIGNATURESIZE};
    std::memcpy(memory.data()+8, signature, sizeof(signature));
    assert(hm_prepare_objc_aot(image,nullptr,true).empty());
    assert(hm_objc_aot_fcntl(&image, -1, 97, 8) == 45);
    assert(hm_objc_aot_fcntl(&image, fd, 97, 120) == 14);
    assert(hm_objc_aot_fcntl(&image, fd, 97, 8) == 0);
    uint64_t end; std::memcpy(&end, memory.data()+8, 8);
    assert(end == HM_OBJC_CODEEND);
    uint64_t address = 0;
    assert(hm_objc_aot_reserve(&image,&address, 1, 0, 1, 3) == -1);
    assert(hm_objc_aot_reserve(&image,&address, HM_OBJC_SPAN, 0x3fff, 0x3c000001, 3) == 0);
    assert(address == reinterpret_cast<uintptr_t>(hm_objc_image));
    assert(!hm_objc_aot_access(&image,address, 0xc000, 1));
    uint64_t wrong = address+0x4000;
    assert(hm_objc_aot_map_file(&image, &wrong, 0xc000, 5, 0x12, fd, 0) == 22);
    assert(hm_objc_aot_map_file(&image, &address, 0xc000, 7, 0x12, fd, 0) == 2);
    assert(hm_objc_aot_map_file(&image, &address, 0xc000, 5, 0x12, fd, 0) == 0);
    assert(hm_objc_aot_access(&image,address, 0xc000, 5));
    assert(!hm_objc_aot_access(&image,address, 0xc000, 2));
    const uint8_t corrupt = 1;
    assert(pwrite(fd, &corrupt, 1, 0) == 1);
    assert(hm_objc_aot_map_file(&image, &address, 0xc000, 5, 0x12, fd, 0) == 45);
    assert(hm_objc_aot_fcntl(&image, fd, 98, 0) == 45);
    uint64_t pool[3] {};
    for (size_t i = 0; i < 2; ++i) {
        assert(hm_objc_aot_reserve(&image,&pool[i], 0x10000, 0, 0x29000001, 3) == 0);
        assert(hm_objc_aot_access(&image,pool[i], 0x4000, 3));
        assert(!hm_objc_aot_access(&image,pool[i]+0x4000, 0xc000, 4));
    }
    assert(hm_objc_aot_reserve(&image,&pool[2], 0x10000, 0, 0x29000001, 3) == 3);
    uint64_t target = pool[0]+0x4000;
    uint32_t current = 0, maximum = 0;
    assert(hm_objc_aot_remap(&image, &target, 0xc000, 0, 0x4000, address+0x4000,
                           1, &current, &maximum, 0) == 46);
    assert(hm_objc_aot_remap(&image, &target, 0xc000, 0, 0x4000, address,
                           1, &current, &maximum, 0) == 0);
    assert(current == 5 && maximum == 5 && hm_objc_aot_access(&image,target, 0xc000, 5));
    assert(!hm_objc_aot_access(&image,target, 0xc000, 2));
    assert(hm_objc_aot_protect(&image,address, 0x4000, 3) == 2);
    assert(hm_objc_aot_deallocate(&image,address, 0x4000) == 4);
    assert(hm_objc_aot_deallocate(&image,address, HM_OBJC_SPAN) == 0);
    hm_objc_pool_0[0] = 7;
    assert(hm_prepare_objc_aot(image,nullptr,true).empty());
    assert(!hm_objc_aot_access(&image,pool[0], 1, 1) && hm_objc_pool_0[0] == 0);
    // Independent contexts must not consume/reset each other's reservations.
    alignas(0x4000) static uint8_t privateImages[2][HM_OBJC_SPAN] {};
    alignas(0x4000) static uint8_t privatePools[2][HM_OBJC_POOL_COUNT][0x10000] {};
    HmObjcAotMapping mappings[2];HmCacheImage guests[2];Memory guestMemory[2] {};
    for(size_t i=0;i<2;++i) {
        mappings[i].image=privateImages[i];
        for(size_t j=0;j<HM_OBJC_POOL_COUNT;++j)mappings[i].pools.push_back(privatePools[i][j]);
        guests[i].stack=guestMemory[i].data();guests[i].stackSize=guestMemory[i].size();
        assert(hm_prepare_objc_aot(guests[i],&mappings[i],false).empty());
    }
    auto invalid=mappings[0];invalid.pools={hm_objc_pool_1,hm_objc_pool_0};hm_objc_pool_1[0]=9;
    assert(hm_prepare_objc_aot(guests[0],&invalid,false)=="invalid-objc-pool-view" && hm_objc_pool_1[0]==9);
    invalid=mappings[0];invalid.pools[1]=invalid.pools[0];privatePools[0][0][0]=11;
    assert(hm_prepare_objc_aot(guests[0],&invalid,false)=="overlapping-objc-pools" && privatePools[0][0][0]==11);
    const uint8_t zero=0;assert(pwrite(fd,&zero,1,0)==1);
    uint64_t privateAddress[2] {},privatePool[2] {};
    for(size_t i=0;i<2;++i) {
        std::memcpy(guestMemory[i].data()+8,signature,sizeof(signature));
        assert(hm_objc_aot_fcntl(&guests[i],fd,97,8)==0);
        if(i==0){uint64_t other=0;assert(hm_objc_aot_reserve(&guests[1],&other,HM_OBJC_SPAN,0,1,3)==-1);}
        assert(hm_objc_aot_reserve(&guests[i],&privateAddress[i],HM_OBJC_SPAN,0,1,3)==0);
        assert(privateAddress[i]==reinterpret_cast<uintptr_t>(privateImages[i]));
        assert(hm_objc_aot_reserve(&guests[i],&privatePool[i],0x10000,0,0x29000001,3)==0);
        privatePools[i][0][0]=40+i;
    }
    assert(!hm_objc_aot_access(&guests[0],privatePool[1],1,1));
    assert(hm_objc_aot_deallocate(&guests[0],privatePool[1],0x10000)==-1);
    assert(hm_prepare_objc_aot(guests[0],&mappings[0],false).empty());
    assert(privatePools[0][0][0]==0 && privatePools[1][0][0]==41);
    assert(hm_objc_aot_access(&guests[1],privatePool[1],1,3));
    close(fd);
    puts("ObjC AOT: exact file identity, immutable RX, pool bounds and private contexts passed");
}
