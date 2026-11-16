// Device integration of the production cache VM, with independent signed views.
// No dyld/ObjC/UIKit execution or complete App acceptance is claimed.
#include "cache_image.h"
#include "packed_dyld.h"
#include "packed_bootstrap.h"
#include "target_image.h"
#include "objc_aot.h"
#include "objc_trampolines.h"
#include "signed_probe_mapping.h"
#include <dlfcn.h>
#include <fcntl.h>
#include <unistd.h>
#include <cstring>
#include <sstream>
#include <sys/mman.h>
#include <cerrno>
#include <thread>
#include <atomic>
static SignedProbeView memoryViews[2];
static SignedProbeView bootstrapViews[2],targetViews[2];
static std::vector<HmTargetSegment> targetSegments;
static HmTargetDescriptor probeTargets[2];
static HmCacheImage retainedB;
std::string CheckObjCViews(HmCacheImage &,HmCacheImage &,const HmObjcAotMapping (&)[2]);
namespace {
uint32_t W(const void *p) { uint32_t v; std::memcpy(&v,p,4); return v; }
uint64_t Q(const void *p) { uint64_t v; std::memcpy(&v,p,8); return v; }
}
std::string RunCacheMemoryProbe() {
    auto fail=[](const char *stage) { return std::string("{\"passed\":false,\"stage\":\"")+stage+"\"}"; };
    const auto mapped=MapSignedProbe("libhm_ioscache.so","hm_ios_cache_base",memoryViews,0,{8ULL<<30,1024});
    if (!mapped.empty()) return mapped;
    auto *original=static_cast<const uint8_t *>(memoryViews[0].originalEntry);
    const unsigned char uuid[16]={0x55,0xc7,0x2a,0x0a,0x0b,0xfa,0x3c,0xd1,0xb1,0x8c,0xa8,0x3f,0xf3,0x41,0x1a,0xc3};
    if (std::memcmp(original+88,uuid,16)) return fail("cache-uuid");
    const auto bootstrapMapped=MapSignedProbe("libhm_guest_dyld_fixture.so","hm_dyld_image",bootstrapViews);
    if (!bootstrapMapped.empty()) return bootstrapMapped;
    auto rejected=hm_prepare_cache_view(static_cast<uint8_t *>(memoryViews[0].entry));
    if (rejected.error!="private-bootstrap-mapping-required") return fail("missing-bootstrap-not-rejected");
    auto targetMapped=MapSignedProbe("libhm_guest_macho_fixture.so","hm_guest_macho_entry",targetViews);
    if (!targetMapped.empty()) return targetMapped;
    auto *targetBase=static_cast<uint8_t *>(targetViews[0].entry)-HM_BOOTSTRAP_ENTRY_OFFSET;
    if (W(targetBase)!=0xfeedfacf) return fail("target-macho-header");
    uint64_t preferred=0;
    for (uint32_t i=0,at=32;i<W(targetBase+16);++i) {
        const auto size=W(targetBase+at+4);
        if (size<8 || at+size>0x4000) return fail("target-load-commands");
        if (W(targetBase+at)==0x19 && !std::memcmp(targetBase+at+8,"__TEXT",7)) preferred=Q(targetBase+at+24);
        at+=size;
    }
    if (!preferred) return fail("target-preferred-base");
    targetSegments.clear();
    for (uint32_t i=0,at=32;i<W(targetBase+16);++i) {
        if (W(targetBase+at)==0x19 && Q(targetBase+at+24)>=preferred && Q(targetBase+at+32))
            targetSegments.push_back({Q(targetBase+at+24)-preferred,(Q(targetBase+at+32)+0x3fff)&~0x3fffULL,W(targetBase+at+60)});
        at+=W(targetBase+at+4);
    }
    for (size_t i=0;i<2;++i) {
        auto &target=probeTargets[i];target={};
        target.abiVersion=HM_TARGET_DESCRIPTOR_ABI_VERSION;target.structSize=sizeof(target);
        target.image=static_cast<uint8_t *>(targetViews[i].entry)-HM_BOOTSTRAP_ENTRY_OFFSET;
        target.span=HM_BOOTSTRAP_SPAN;target.entryOffset=HM_BOOTSTRAP_ENTRY_OFFSET;
        target.segments=targetSegments.data();target.segmentCount=targetSegments.size();
        if (!hm_target_descriptor_valid(&target)) return fail("target-valid-descriptor");
    }
    if (hm_runtime_bind_target_v1(&probeTargets[0]) || hm_runtime_bind_target_v1(&probeTargets[0]) ||
        hm_runtime_bind_target_v1(&probeTargets[1])!=-2) return fail("legacy-target-guard");
    auto invalid=probeTargets[0];invalid.entryOffset=invalid.span;
    if (hm_runtime_bind_target_v1(&invalid)!=-1) return fail("invalid-target-bind");
    auto refused=hm_prepare_cache_view(static_cast<uint8_t *>(memoryViews[0].entry),static_cast<uint8_t *>(bootstrapViews[0].entry));
    if (refused.error!="private-target-mapping-required") return fail("missing-target-not-rejected");
    refused=hm_prepare_cache_view(static_cast<uint8_t *>(memoryViews[0].entry),static_cast<uint8_t *>(bootstrapViews[0].entry),&invalid);
    if (refused.error!="invalid-target-descriptor") return fail("invalid-target-view");
    refused=hm_prepare_cache_view(static_cast<uint8_t *>(memoryViews[0].entry),static_cast<uint8_t *>(bootstrapViews[0].entry),&probeTargets[0]);
    if (refused.error!="private-objc-mapping-required") return fail("missing-objc-not-rejected");
    Dl_info runtimeInfo {};
    if (!dladdr(bootstrapViews[0].originalEntry,&runtimeInfo)||!runtimeInfo.dli_fbase) return fail("objc-runtime-origin");
    HmObjcAotMapping objcMappings[2];
    for (size_t index=0;index<2;++index) {
        auto &view=bootstrapViews[index];
        auto translate=[&](const void *address) {
            return view.Alias(address);
        };
        objcMappings[index].image=translate(hm_objc_image);
        for (size_t page=0;page<HM_OBJC_SPAN;page+=0x4000)
            if (!view.Contains(reinterpret_cast<uintptr_t>(objcMappings[index].image)+page,0x4000,4)) return fail("objc-image-envelope");
        for (size_t pool=0;pool<HM_OBJC_POOL_COUNT;++pool) {
            auto *base=translate(HM_OBJC_POOLS[pool]);
            if (!view.Contains(reinterpret_cast<uintptr_t>(base),0x4000,6) ||
                !view.Contains(reinterpret_cast<uintptr_t>(base)+0x4000,HM_OBJC_TEXTSIZE,5)) return fail("objc-pool-envelope");
            objcMappings[index].pools.push_back(base);
        }
    }
    auto a=hm_prepare_cache_view(static_cast<uint8_t *>(memoryViews[0].entry),static_cast<uint8_t *>(bootstrapViews[0].entry),&probeTargets[0],&objcMappings[0]);
    if (!a.error.empty()) return fail(a.error.c_str());
    auto b=hm_prepare_cache_view(static_cast<uint8_t *>(memoryViews[1].entry),static_cast<uint8_t *>(bootstrapViews[1].entry),&probeTargets[1],&objcMappings[1]);
    if (!b.error.empty()) return fail(b.error.c_str());
    if (!a.target || !b.target || a.target.get()==&probeTargets[0] || b.target.get()==&probeTargets[1]) return fail("target-snapshot");
    for (const auto &segment:targetSegments) {
        uint8_t old=0,read=0;
        auto aa=reinterpret_cast<uintptr_t>(a.targetBase)+segment.offset;
        auto bb=reinterpret_cast<uintptr_t>(b.targetBase)+segment.offset;
        if (hm_guest_copy_in(&b,bb,&old,1)||hm_guest_copy_in(&a,bb,&read,1)!=14) return fail("target-cross-read");
        const uint8_t marker=old^0x7e;
        if (segment.protection&2) {
            if (hm_guest_copy_out(&a,aa,&marker,1)||hm_guest_copy_in(&b,bb,&read,1)||read!=old||hm_guest_copy_out(&b,aa,&marker,1)!=14) return fail("target-private-data");
            if (hm_guest_copy_out(&a,aa,&old,1)) return fail("target-restore");
        } else if (hm_guest_copy_out(&a,aa,&marker,1)!=14) return fail("target-executable-write");
    }
    uint64_t bootstrapCases=0;
    for (const auto &segment: HM_DYLD_SEGMENTS) {
        const auto aSlot=reinterpret_cast<uintptr_t>(a.bootstrapBase)+segment.offset;
        const auto bSlot=reinterpret_cast<uintptr_t>(b.bootstrapBase)+segment.offset;
        uint8_t before=0,read=0;
        if (hm_guest_copy_in(&b,bSlot,&before,1)||hm_guest_copy_in(&a,bSlot,&read,1)!=14) return fail("bootstrap-read-ownership");
        if (segment.protection&2) {
            const uint8_t marker=before^0x3c;
            if (hm_guest_copy_out(&a,aSlot,&marker,1)||hm_guest_copy_in(&b,bSlot,&read,1)||read!=before||hm_guest_copy_out(&b,aSlot,&marker,1)!=14) return fail("bootstrap-private-write");
            if (hm_guest_copy_out(&a,aSlot,&before,1)) return fail("bootstrap-restore");
        } else if (hm_guest_copy_out(&a,aSlot,&before,1)!=14) return fail("bootstrap-code-write-authorized");
        ++bootstrapCases;
    }
    if (a.entry!=a.bootstrapBase+HM_DYLD_ENTRY_OFFSET || b.entry!=b.bootstrapBase+HM_DYLD_ENTRY_OFFSET) return fail("bootstrap-entry-routing");
    // Same installed immutable pack; neither input nor production mapping is reset.
    a.sysroot=b.sysroot="/data/storage/el2/base/files/sysroot";
    auto error=hm_prepare_cache_data(a); if (!error.empty()) return fail(error.c_str());
    error=hm_prepare_cache_data(b); if (!error.empty()) return fail(error.c_str());
    void *library=dlopen("libhm_ioscache.so",RTLD_NOW|RTLD_NOLOAD);
    auto *meta=static_cast<const uint8_t *>(dlsym(library,"hm_ios_cache_descriptor"));
    if (!meta) return fail("descriptor-symbol");
    uint64_t rebaseCases=0;
    for (uint64_t i=0; i<Q(meta+56) && i<32; ++i) {
        const auto *record=meta+64+Q(meta+48)*32+i*24;
        const auto offset=Q(record), target=Q(record+8);
        uint16_t diversity; std::memcpy(&diversity,record+16,2);
        for (const auto *image: {&a,&b}) {
            auto storage=reinterpret_cast<uintptr_t>(image->base)+offset;
            uint64_t expected=reinterpret_cast<uintptr_t>(image->base)+target;
            if (record[19]&1) {
                const auto modifier=(record[19]&2)?((storage&0x0000ffffffffffffULL)|(uint64_t(diversity)<<48)):diversity;
                expected=hm_guest_sign_pointer(expected,modifier,record[18]);
            } else expected |= uint64_t(record[20])<<56;
            if (Q(reinterpret_cast<const void *>(storage))!=expected) return fail("private-rebase");
        }
        ++rebaseCases;
    }
    // Select a real deferred RW page from the validated data pack index.
    int fd=open("/data/storage/el2/base/files/sysroot/cache-data.pack",O_RDONLY|O_CLOEXEC);
    if (fd<0) return fail("pack-open");
    uint8_t header[64]; if (pread(fd,header,64,0)!=64) {close(fd);return fail("pack-header");}
    uint64_t selected=0;
    for (uint64_t i=0;i<Q(header+40)&&!selected;++i) {
        uint8_t record[80]; if (pread(fd,record,80,64+i*80)!=80) break;
        if (((Q(record+24)>>8)&3)!=3) continue;
        for (uint64_t page=0;page<8&&page*0x4000<Q(record+8);++page) {
            auto offset=Q(record)+page*0x4000;
            if (hm_cache_data_fault(&a,reinterpret_cast<uintptr_t>(a.base)+offset) && hm_cache_data_pages(&a)) {selected=offset;break;}
        }
    }
    const bool aPagerInitiallyIndependent=selected && hm_cache_data_pages(&a)>0 && hm_cache_data_pages(&b)==0;
    // Select and independently validate one actual chained pointer in the pack.
    uint64_t chainOffset=0,rawPointer=0,valueAdd=0;
    for (uint64_t i=0;i<Q(header+40)&&!chainOffset;++i) {
        uint8_t record[80]; if (pread(fd,record,80,64+i*80)!=80) break;
        const auto slidePage=Q(record+32);
        if (!slidePage || !((Q(record+24)>>8)&1)) continue;
        for (uint64_t j=0;j<Q(record+56)&&j<64;++j) {
            uint16_t start=0xffff;
            if (pread(fd,&start,2,Q(record+48)+j*2)!=2 || start==0xffff || start+8>slidePage || start%8) continue;
            auto offset=Q(record)+j*slidePage+start;
            if (pread(fd,&rawPointer,8,Q(record+16)+j*slidePage+start)!=8) continue;
            const auto before=hm_cache_data_pages(&a);
            if (!hm_cache_data_fault(&a,reinterpret_cast<uintptr_t>(a.base)+offset) && hm_cache_data_pages(&a)==before && offset/0x4000!=selected/0x4000) continue;
            chainOffset=offset; valueAdd=Q(record+40); break;
        }
    }
    close(fd);
    if (!chainOffset) return fail("deferred-rebase-not-covered");
    hm_cache_data_fault(&b,reinterpret_cast<uintptr_t>(b.base)+chainOffset);
    for (const auto *image: {&a,&b}) {
        auto storage=reinterpret_cast<uintptr_t>(image->base)+chainOffset;
        uint64_t expected=reinterpret_cast<uintptr_t>(image->base)+valueAdd+(rawPointer&((1ULL<<34)-1))-Q(header+24);
        if (rawPointer>>63) {
            auto diversity=(rawPointer>>34)&0xffff;
            auto modifier=(rawPointer&(1ULL<<50))?((storage&0x0000ffffffffffffULL)|(diversity<<48)):diversity;
            expected=hm_guest_sign_pointer(expected,modifier,rawPointer&(1ULL<<51)?2:0);
        } else expected|=((rawPointer>>34)&255)<<56;
        uint64_t actual=0;
        if (hm_guest_copy_in(image,storage,reinterpret_cast<uint8_t *>(&actual),8)||actual!=expected) return fail("deferred-private-rebase");
    }
    if (!aPagerInitiallyIndependent) return fail("pager-a-private");
    auto addressA=reinterpret_cast<uintptr_t>(a.base)+selected;
    auto addressB=reinterpret_cast<uintptr_t>(b.base)+selected;
    hm_cache_data_fault(&b,addressB);
    if (!hm_cache_data_pages(&b)) return fail("pager-b-load");
    uint8_t cacheB=0,oldA=0,oldB=0,value=0xa5,read=0;
    if (hm_guest_copy_in(&a,addressA,&oldA,1)||hm_guest_copy_in(&b,addressB,&oldB,1)) return fail("pager-copy-in");
    cacheB=oldB;
    value=oldA^0x5a;
    if (hm_guest_copy_out(&a,addressA,&value,1)||hm_guest_copy_in(&b,addressB,&read,1)||read!=oldB) return fail("private-cache-write");
    if (hm_guest_copy_in(&a,addressB,&read,1)!=14 || hm_guest_copy_out(&b,addressA,&value,1)!=14) return fail("cross-cache-access");
    uint64_t heapA=0,heapB=0;
    if (hm_guest_vm_map(&a,&heapA,0x8000,0,1,3)||hm_guest_vm_map(&b,&heapB,0x8000,0,1,3)||heapA==heapB) return fail("heap-allocation");
    if (hm_guest_copy_out(&a,heapA,&value,1)||hm_guest_copy_out(&b,heapB,&oldB,1)) return fail("heap-write");
    if (hm_guest_copy_in(&a,heapB,&read,1)!=14 || hm_guest_vm_deallocate(&a,heapB,0x8000)!=1) return fail("cross-heap-ownership");
    if (hm_cache_vm_protect(&a,heapA,0x4000,0,1) || hm_guest_copy_out(&a,heapA,&value,1)!=14 || hm_guest_copy_out(&b,heapB,&oldB,1)) return fail("heap-protection");
    if (hm_guest_vm_deallocate(&a,heapA+0x4000,0x4000) || hm_guest_copy_in(&a,heapA+0x4000,&read,1)!=14) return fail("heap-partial-release");
    std::atomic<bool> concurrentPassed {true};
    auto worker=[&](HmCacheImage *image,uint64_t own,uint64_t other,uint8_t marker) {
        if (hm_target_descriptor()!=&probeTargets[0]) concurrentPassed=false;
        {
        HmTargetScope scope(image->target.get());
        for (unsigned i=0;i<1000;++i) {
            if (hm_target_descriptor()!=image->target.get() || hm_target_image!=image->targetBase) concurrentPassed=false;
            {
                HmTargetScope nested(&probeTargets[1]);
                if (hm_target_descriptor()!=&probeTargets[1]) concurrentPassed=false;
            }
            if (hm_target_descriptor()!=image->target.get()) concurrentPassed=false;
            uint8_t observed=0;
            if (hm_guest_copy_out(image,own,&marker,1)||hm_guest_copy_in(image,own,&observed,1)||observed!=marker||hm_guest_copy_in(image,other,&observed,1)!=14) concurrentPassed=false;
        }
        }
        if (hm_target_descriptor()!=&probeTargets[0]) concurrentPassed=false;
    };
    if (hm_cache_vm_protect(&a,heapA,0x4000,0,3)) return fail("heap-restore");
    std::thread ta(worker,&a,heapA,heapB,0x3a),tb(worker,&b,heapB,heapA,0x6b);ta.join();tb.join();
    if (!concurrentPassed) return fail("concurrent-private-heaps");
    oldB=0x6b;
    const auto objcResult=CheckObjCViews(a,b,objcMappings);
    if (objcResult.find("\"passed\":true")==std::string::npos) return objcResult;
    const auto pagesA=hm_cache_data_pages(&a),pagesB=hm_cache_data_pages(&b);
    a=HmCacheImage{};
    unsigned char residency=0; errno=0;
    const bool released=mincore(reinterpret_cast<void *>(heapA),0x1000,&residency)==-1 && errno==ENOMEM;
    if (!released || hm_guest_copy_in(&b,heapB,&read,1)||read!=oldB || hm_guest_copy_in(&b,addressB,&read,1)||read!=cacheB || hm_cache_data_pages(&b)!=pagesB) return fail("release-a-retain-b");
    // Keep B alive for memory sampling after the result. The diagnostic views own
    // their reservations separately; memory-context destruction releases only VM.
    retainedB=b;
    std::ostringstream out;
    out<<"{\"passed\":true,\"privateViews\":2,\"rebaseCases\":"<<rebaseCases
       <<",\"targetViews\":2,\"targetScopesPerThread\":1000,\"legacyTargetGuardPreserved\":true,\"bootstrapViews\":2,\"bootstrapSegmentCases\":"<<bootstrapCases<<",\"deferredRebaseCases\":1,\"concurrentHeapIterationsPerGuest\":1000,\"pagerPagesA\":"<<pagesA<<",\"pagerPagesB\":"<<pagesB<<",\"dataOffset\":"<<selected
       <<",\"objcAot\":"<<objcResult<<",\"crossCacheDenied\":true,\"crossHeapDenied\":true,\"privateWriteValidated\":true,\"aHeapReleased\":true,\"bSurvivedARelease\":true,\"dyldExecuted\":false,\"fullIOSAppAcceptance\":false}";
    return out.str();
}
