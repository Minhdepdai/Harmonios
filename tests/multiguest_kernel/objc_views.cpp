// Actual signed Apple trampoline mapping policy, via production VM callbacks.
#include "cache_image.h"
#include "objc_aot.h"
#include "objc_trampolines.h"
#include <fcntl.h>
#include <unistd.h>
#include <string>
#include <cstring>
#include <cstdlib>
#include <array>
#include <sstream>
std::string CheckObjCViews(HmCacheImage &a,HmCacheImage &b,const HmObjcAotMapping (&mapping)[2]) {
    auto fail=[](const char *stage){return std::string("{\"passed\":false,\"stage\":\"objc-")+stage+"\"}";};
    int fd=open("/data/storage/el2/base/files/sysroot/usr/lib/libobjc-trampolines.dylib",O_RDONLY|O_CLOEXEC);
    if(fd<0)return fail("source-open");
    struct Close {int fd;~Close(){close(fd);}} closeFd {fd};
    if(hm_objc_aot_fcntl(&a,fd,98,0)||hm_objc_aot_fcntl(&b,fd,98,0))return fail("source-identity");
    uint64_t arguments[2] {},imageAddress[2] {};
    HmCacheImage *images[2]={&a,&b};
    for(size_t i=0;i<2;++i) {
        auto *image=images[i];
        uint64_t signature[3]={0,HM_OBJC_SIGNATUREOFFSET,HM_OBJC_SIGNATURESIZE};
        if(hm_guest_vm_map(image,&arguments[i],0x4000,0,1,3)||
           hm_guest_copy_out(image,arguments[i],reinterpret_cast<uint8_t *>(signature),sizeof(signature))||
           hm_objc_aot_fcntl(image,fd,97,arguments[i]))return fail("signature-load");
        uint64_t codeEnd=0;
        if(hm_guest_copy_in(image,arguments[i],reinterpret_cast<uint8_t *>(&codeEnd),8)||codeEnd!=HM_OBJC_CODEEND)return fail("signature-result");
        if(i==0) { uint64_t denied=0;if(hm_objc_aot_reserve(&b,&denied,HM_OBJC_SPAN,0x3fff,0x3c000001,3)!=-1)return fail("pending-cross-guest"); }
        if(hm_guest_vm_map(image,&imageAddress[i],HM_OBJC_SPAN,0x3fff,0x3c000001,3)||
           imageAddress[i]!=reinterpret_cast<uintptr_t>(mapping[i].image))return fail("image-reservation");
        uint8_t byte=0;
        if(hm_guest_copy_in(image,imageAddress[i],&byte,1)!=14)return fail("image-premature-access");
        if(hm_objc_aot_map_file(image,&imageAddress[i],HM_OBJC_TEXTSIZE,5,0x12,fd,0))return fail("signed-text-map");
        auto data=imageAddress[i]+HM_OBJC_TEXTSIZE;
        if(hm_objc_aot_map_file(image,&data,HM_OBJC_SPAN-HM_OBJC_TEXTSIZE,1,0x12,fd,HM_OBJC_TEXTSIZE))return fail("signed-linkedit-map");
        if(hm_guest_copy_in(image,imageAddress[i],&byte,1)||hm_guest_copy_out(image,imageAddress[i],&byte,1)!=14 ||
           hm_cache_vm_protect(image,imageAddress[i],0x4000,0,3)!=2)return fail("immutable-code");
    }
    uint8_t byte=0;
    if(hm_guest_copy_in(&a,imageAddress[1],&byte,1)!=14 || hm_guest_copy_in(&b,imageAddress[0],&byte,1)!=14)return fail("cross-image-read");
    std::array<uint64_t,HM_OBJC_POOL_COUNT> pools[2] {};
    for(size_t i=0;i<2;++i) {
        auto *image=images[i];
        for(size_t j=0;j<HM_OBJC_POOL_COUNT;++j) {
            auto &pool=pools[i][j];
            if(hm_guest_vm_map(image,&pool,0x4000+HM_OBJC_TEXTSIZE,0,0x29000001,3)||
               pool!=reinterpret_cast<uintptr_t>(mapping[i].pools[j]))return fail("pool-reservation");
            if(hm_guest_copy_in(image,pool+0x4000,&byte,1)!=14)return fail("pool-code-before-remap");
            auto text=pool+0x4000;uint32_t current=0,maximum=0;
            if(hm_objc_aot_remap(image,&text,HM_OBJC_TEXTSIZE,0,0x4000,imageAddress[1-i],1,&current,&maximum,0)!=46)return fail("cross-image-remap");
            if(hm_objc_aot_remap(image,&text,HM_OBJC_TEXTSIZE,0,0x4000,imageAddress[i],1,&current,&maximum,0)||current!=5||maximum!=5)return fail("signed-pool-remap");
            if(hm_guest_copy_in(image,text,&byte,1)||hm_guest_copy_out(image,text,&byte,1)!=14)return fail("pool-code-policy");
            const uint8_t marker=0x30+i*16+j;
            if(hm_guest_copy_out(image,pool,&marker,1))return fail("pool-data-write");
        }
        uint64_t exhausted=0;
        if(hm_objc_aot_reserve(image,&exhausted,0x4000+HM_OBJC_TEXTSIZE,0,0x29000001,3)!=3)return fail("pool-exhaustion");
    }
    if(hm_guest_copy_in(&a,pools[1][0],&byte,1)!=14 || hm_guest_vm_deallocate(&a,pools[1][0],0x10000)!=1)return fail("pool-cross-owner");
    if(hm_guest_vm_deallocate(&a,pools[0][0],0x10000)||hm_guest_copy_in(&a,pools[0][0],&byte,1)!=14 ||
       hm_guest_copy_in(&b,pools[1][0],&byte,1)||byte!=0x40)return fail("release-a-pool-retain-b");
    uint64_t recycled=0;
    if(hm_guest_vm_map(&a,&recycled,0x10000,0,0x29000001,3)||recycled!=pools[0][0]||hm_guest_copy_in(&a,recycled,&byte,1)||byte)return fail("pool-recycle");
    char path[]="/data/storage/el2/base/files/objc-mismatch-XXXXXX";
    int wrong=mkstemp(path);if(wrong<0)return fail("mismatch-file-create");unlink(path);
    bool copied=true;for(size_t offset=0;offset<HM_OBJC_FILESIZE;) {
        auto count=write(wrong,hm_objc_source+offset,HM_OBJC_FILESIZE-offset);
        if(count<=0){copied=false;break;}offset+=count;
    }
    uint8_t corrupt=hm_objc_source[0]^1;
    bool mismatchRejected=copied && pwrite(wrong,&corrupt,1,0)==1 && hm_objc_aot_fcntl(&a,wrong,98,0)==45;
    close(wrong);if(!mismatchRejected)return fail("mismatch-not-rejected");
    if(hm_guest_vm_deallocate(&a,imageAddress[0],HM_OBJC_SPAN)||hm_guest_copy_in(&a,imageAddress[0],&byte,1)!=14 ||
       hm_guest_copy_in(&b,imageAddress[1],&byte,1))return fail("release-a-image-retain-b");
    std::ostringstream out;out<<"{\"passed\":true,\"privateViews\":2,\"poolsPerGuest\":"<<HM_OBJC_POOL_COUNT
       <<",\"immutableSignedCode\":true,\"pendingAndExhaustionIndependent\":true,\"crossGuestDenied\":true,\"releaseIsolated\":true,\"sourceMismatchRejected\":true,\"trampolineCodeExecuted\":false}";
    return out.str();
}
