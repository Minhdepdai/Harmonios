#include "android_wx_loader.h"
#include "hm_log.h"

#include <algorithm>
#include <atomic>
#include <cerrno>
#include <cstdlib>
#include <cstring>
#include <dlfcn.h>
#include <elf.h>
#include <fcntl.h>
#include <mutex>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>
#include <vector>

#ifndef R_AARCH64_RELATIVE
#define R_AARCH64_RELATIVE 1027
#endif

namespace {
struct LoadedWxTarget {
    void *base = MAP_FAILED;
    size_t span = 0;
    const void *imageAnchor = nullptr;
    const HmTargetDescriptor *descriptor = nullptr;
    std::vector<HmSignedGuestView::Range> ranges;
};

std::mutex gWxMutex;
std::vector<LoadedWxTarget> gWxTargets;
} // namespace

const HmTargetDescriptor *hm_android_load_wx_target_elf(const char *elfPath, std::string &errorOut)
{
    if (!elfPath || !elfPath[0]) {
        errorOut = "empty-target-elf-path";
        return nullptr;
    }
    const int fd = open(elfPath, O_RDONLY | O_CLOEXEC);
    if (fd < 0) {
        errorOut = std::string("open-target-elf-failed: ") + std::strerror(errno);
        return nullptr;
    }
    struct CloseFd { int fd; ~CloseFd() { close(fd); } } closer {fd};

    struct stat st {};
    if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode) || st.st_size < static_cast<off_t>(sizeof(Elf64_Ehdr))) {
        errorOut = "stat-target-elf-failed";
        return nullptr;
    }
    const size_t fileSize = static_cast<size_t>(st.st_size);
    std::vector<uint8_t> raw(fileSize);
    size_t totalRead = 0;
    while (totalRead < fileSize) {
        ssize_t n = pread(fd, raw.data() + totalRead, fileSize - totalRead, static_cast<off_t>(totalRead));
        if (n <= 0) {
            errorOut = "read-target-elf-failed";
            return nullptr;
        }
        totalRead += static_cast<size_t>(n);
    }

    Elf64_Ehdr eh {};
    std::memcpy(&eh, raw.data(), sizeof(eh));
    if (std::memcmp(eh.e_ident, ELFMAG, SELFMAG) != 0 ||
            eh.e_ident[EI_CLASS] != ELFCLASS64 ||
            eh.e_type != ET_DYN ||
            eh.e_machine != EM_AARCH64 ||
            eh.e_phnum == 0 ||
            eh.e_phoff + static_cast<uint64_t>(eh.e_phnum) * sizeof(Elf64_Phdr) > fileSize) {
        errorOut = "invalid-target-elf-header";
        return nullptr;
    }

    const uint64_t page = static_cast<uint64_t>(sysconf(_SC_PAGESIZE));
    const auto down = [page](uint64_t n) { return n & ~(page - 1); };
    const auto up = [page](uint64_t n) { return (n + page - 1) & ~(page - 1); };

    std::vector<Elf64_Phdr> phdrs(eh.e_phnum);
    std::memcpy(phdrs.data(), raw.data() + eh.e_phoff, phdrs.size() * sizeof(Elf64_Phdr));

    uint64_t span = 0;
    uint64_t alignment = std::max<uint64_t>(page, 0x4000);
    for (const auto &ph : phdrs) {
        if (ph.p_type != PT_LOAD || ph.p_memsz == 0) continue;
        if (ph.p_align > 1 && (ph.p_align & (ph.p_align - 1)) == 0 && ph.p_align <= (1ULL << 21)) {
            alignment = std::max<uint64_t>(alignment, ph.p_align);
        }
        span = std::max<uint64_t>(span, up(ph.p_vaddr + ph.p_memsz));
    }
    if (!span || span > (512ULL << 20)) {
        errorOut = "invalid-target-elf-span";
        return nullptr;
    }

    // Reserve aligned anonymous virtual span.
    void *reserve = mmap(nullptr, span + alignment, PROT_NONE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (reserve == MAP_FAILED) {
        errorOut = "reserve-wx-span-failed";
        return nullptr;
    }
    const uintptr_t reserveAddr = reinterpret_cast<uintptr_t>(reserve);
    const uintptr_t alignedAddr = (reserveAddr + alignment - 1) & ~(alignment - 1);
    if (alignedAddr > reserveAddr) {
        munmap(reserve, alignedAddr - reserveAddr);
    }
    const size_t tail = (reserveAddr + span + alignment) - (alignedAddr + span);
    if (tail > 0) {
        munmap(reinterpret_cast<void *>(alignedAddr + span), tail);
    }
    auto *base = reinterpret_cast<uint8_t *>(alignedAddr);

    // Phase 1: map all PT_LOAD segments RW and copy bytes.
    std::vector<HmSignedGuestView::Range> ranges;
    for (const auto &ph : phdrs) {
        if (ph.p_type != PT_LOAD || ph.p_memsz == 0) continue;
        const uint64_t segStart = down(ph.p_vaddr);
        const uint64_t segEnd = up(ph.p_vaddr + ph.p_memsz);
        if (mprotect(base + segStart, segEnd - segStart, PROT_READ | PROT_WRITE) != 0) {
            munmap(base, span);
            errorOut = "mprotect-rw-failed";
            return nullptr;
        }
        if (ph.p_filesz > 0) {
            if (ph.p_offset + ph.p_filesz > fileSize) {
                munmap(base, span);
                errorOut = "truncated-pt-load";
                return nullptr;
            }
            std::memcpy(base + ph.p_vaddr, raw.data() + ph.p_offset, ph.p_filesz);
        }
        if (ph.p_memsz > ph.p_filesz) {
            std::memset(base + ph.p_vaddr + ph.p_filesz, 0, ph.p_memsz - ph.p_filesz);
        }
        ranges.push_back({
            alignedAddr + ph.p_vaddr,
            alignedAddr + ph.p_vaddr + ph.p_memsz,
            ph.p_flags
        });
    }

    // Phase 2: apply R_AARCH64_RELATIVE relocations from PT_DYNAMIC.
    uint64_t relaAddr = 0, relaSize = 0, relaEnt = sizeof(Elf64_Rela);
    for (const auto &ph : phdrs) {
        if (ph.p_type != PT_DYNAMIC) continue;
        const auto *dyn = reinterpret_cast<const Elf64_Dyn *>(base + ph.p_vaddr);
        const size_t maxDyn = ph.p_memsz / sizeof(Elf64_Dyn);
        for (size_t i = 0; i < maxDyn && dyn[i].d_tag != DT_NULL; ++i) {
            if (dyn[i].d_tag == DT_RELA) relaAddr = dyn[i].d_un.d_ptr;
            else if (dyn[i].d_tag == DT_RELASZ) relaSize = dyn[i].d_un.d_val;
            else if (dyn[i].d_tag == DT_RELAENT) relaEnt = dyn[i].d_un.d_val;
        }
    }
    if (relaAddr && relaSize && relaEnt >= sizeof(Elf64_Rela)) {
        const size_t count = relaSize / relaEnt;
        for (size_t i = 0; i < count; ++i) {
            Elf64_Rela r {};
            std::memcpy(&r, base + relaAddr + i * relaEnt, sizeof(r));
            const uint32_t type = ELF64_R_TYPE(r.r_info);
            if (type == R_AARCH64_RELATIVE) {
                if (r.r_offset + 8 <= span) {
                    const uint64_t val = alignedAddr + static_cast<uint64_t>(r.r_addend);
                    std::memcpy(base + r.r_offset, &val, sizeof(val));
                }
            }
        }
    }

    // Phase 3: locate hm_target_descriptor_v1 from section headers (.dynsym/.dynstr).
    uint64_t descFnOffset = 0;
    if (eh.e_shoff && eh.e_shnum && eh.e_shentsize == sizeof(Elf64_Shdr) &&
            eh.e_shoff + static_cast<uint64_t>(eh.e_shnum) * sizeof(Elf64_Shdr) <= fileSize) {
        std::vector<Elf64_Shdr> shdrs(eh.e_shnum);
        std::memcpy(shdrs.data(), raw.data() + eh.e_shoff, shdrs.size() * sizeof(Elf64_Shdr));
        for (const auto &sh : shdrs) {
            if (sh.sh_type != SHT_DYNSYM || sh.sh_link >= shdrs.size()) continue;
            const auto &strSh = shdrs[sh.sh_link];
            if (sh.sh_offset + sh.sh_size > fileSize || strSh.sh_offset + strSh.sh_size > fileSize) continue;
            const char *strtab = reinterpret_cast<const char *>(raw.data() + strSh.sh_offset);
            const size_t symCount = sh.sh_size / sizeof(Elf64_Sym);
            for (size_t i = 0; i < symCount; ++i) {
                Elf64_Sym sym {};
                std::memcpy(&sym, raw.data() + sh.sh_offset + i * sizeof(Elf64_Sym), sizeof(sym));
                if (sym.st_name < strSh.sh_size &&
                        std::strcmp(strtab + sym.st_name, "hm_target_descriptor_v1") == 0 &&
                        sym.st_value != 0) {
                    descFnOffset = sym.st_value;
                    break;
                }
            }
            if (descFnOffset) break;
        }
    }
    if (!descFnOffset || descFnOffset >= span) {
        munmap(base, span);
        errorOut = "missing-hm_target_descriptor_v1";
        return nullptr;
    }

    // Phase 4: enforce final W^X protections and flush instruction cache.
    for (const auto &ph : phdrs) {
        if (ph.p_type != PT_LOAD || ph.p_memsz == 0) continue;
        const uint64_t segStart = down(ph.p_vaddr);
        const uint64_t segEnd = up(ph.p_vaddr + ph.p_memsz);
        int prot = ((ph.p_flags & PF_R) ? PROT_READ : 0) |
                   ((ph.p_flags & PF_W) ? PROT_WRITE : 0) |
                   ((ph.p_flags & PF_X) ? PROT_EXEC : 0);
        if (ph.p_flags & PF_X) {
            __builtin___clear_cache(
                reinterpret_cast<char *>(base + segStart),
                reinterpret_cast<char *>(base + segEnd));
        }
        if (mprotect(base + segStart, segEnd - segStart, prot) != 0) {
            munmap(base, span);
            errorOut = std::string("mprotect-final-failed: ") + std::strerror(errno);
            return nullptr;
        }
    }

    using DescFn = const HmTargetDescriptor *(*)();
    auto fn = reinterpret_cast<DescFn>(base + descFnOffset);
    const HmTargetDescriptor *desc = fn();
    if (!desc || !desc->image) {
        munmap(base, span);
        errorOut = "null-target-descriptor";
        return nullptr;
    }

    {
        std::lock_guard<std::mutex> lock(gWxMutex);
        gWxTargets.push_back({base, static_cast<size_t>(span), desc->image, desc, std::move(ranges)});
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosAndroid",
        "Loaded W^X AOT target ELF %s base=%p span=%zu image=%p",
        elfPath, base, static_cast<size_t>(span), desc->image);
    return desc;
}

bool hm_android_lookup_wx_target(const void *imageAnchor, HmSignedGuestView &viewOut)
{
    std::lock_guard<std::mutex> lock(gWxMutex);
    for (const auto &entry : gWxTargets) {
        if (entry.imageAnchor == imageAnchor) {
            viewOut.Clear();
            // Non-owning alias into the W^X target mapping (resident for :guest process lifetime).
            // Keep base=MAP_FAILED so HmSignedGuestView::~HmSignedGuestView does not munmap it,
            // while entry/ranges/originalBase point directly at the mapped W^X image.
            viewOut.base = MAP_FAILED;
            viewOut.size = entry.span;
            viewOut.entry = const_cast<void *>(entry.imageAnchor);
            viewOut.originalEntry = const_cast<void *>(entry.imageAnchor);
            viewOut.originalBase = entry.base;
            viewOut.ranges = entry.ranges;
            return true;
        }
    }
    return false;
}

namespace {
struct WxCacheSegment {
    uint64_t vaddr = 0;
    uint64_t memsz = 0;
    uint64_t fileOff = 0;
    uint64_t filesz = 0;
    uint32_t flags = 0;
};

constexpr size_t kMaxWxCacheSegments = 512;
constexpr uint64_t kWxFaultGranule = 0x4000; // 16 KiB Darwin page granule
constexpr size_t kWxBitmapWords = (8ULL << 30) / kWxFaultGranule / 64; // 8192 words = 64 KB
std::atomic<bool> gWxCacheReady {false};
std::atomic_flag gWxFaultLock = ATOMIC_FLAG_INIT;
std::atomic<uint64_t> gWxFaultedBitmap[kWxBitmapWords] {};
int gWxCacheFd = -1;
uint8_t *gWxCacheMapBase = nullptr;
uint64_t gWxCacheMapSpan = 0;
uint64_t gWxCacheAnchorVaddr = 0;
size_t gWxCacheSegmentCount = 0;
WxCacheSegment gWxCacheSegments[kMaxWxCacheSegments] {};

std::mutex gIosCacheResolveMutex;
bool gIosCacheResolved = false;
HmAndroidIosCacheSymbols gIosCacheSymbols {};
std::vector<HmSignedGuestView::Range> gWxCacheViewRanges;

bool PreadExact(int fd, void *buf, size_t len, uint64_t off)
{
    auto *dst = static_cast<uint8_t *>(buf);
    size_t done = 0;
    while (done < len) {
        ssize_t n = pread(fd, dst + done, len - done, static_cast<off_t>(off + done));
        if (n <= 0) return false;
        done += static_cast<size_t>(n);
    }
    return true;
}

bool FaultWxCacheChunk(uint64_t mapBaseAddr, const WxCacheSegment &seg, uint64_t faultAddr)
{
    const uint64_t page = static_cast<uint64_t>(sysconf(_SC_PAGESIZE));
    const uint64_t segStart = seg.vaddr & ~(page - 1);
    const uint64_t segEnd = (seg.vaddr + seg.memsz + page - 1) & ~(page - 1);
    const uint64_t rel = faultAddr - mapBaseAddr;
    if (rel < segStart || rel >= segEnd) return false;

    const uint64_t granuleIdx = rel / kWxFaultGranule;
    const size_t wordIdx = static_cast<size_t>(granuleIdx / 64);
    const uint64_t bitMask = 1ULL << (granuleIdx % 64);
    if (wordIdx >= kWxBitmapWords) return false;

    // Fast path: if this 16 KiB code page was already faulted in, do NOT re-map it;
    // return false so real write/data faults pass through to ProbeSignal.
    if (gWxFaultedBitmap[wordIdx].load(std::memory_order_acquire) & bitMask) {
        return false;
    }

    while (gWxFaultLock.test_and_set(std::memory_order_acquire)) {}
    struct UnlockGuard {
        ~UnlockGuard() { gWxFaultLock.clear(std::memory_order_release); }
    } unlock;

    // Re-check under spinlock in case another thread just faulted this exact page.
    if (gWxFaultedBitmap[wordIdx].load(std::memory_order_acquire) & bitMask) {
        return true;
    }

    uint64_t chunkStart = granuleIdx * kWxFaultGranule;
    if (chunkStart < segStart) chunkStart = segStart;
    uint64_t chunkEnd = (granuleIdx + 1) * kWxFaultGranule;
    if (chunkEnd > segEnd) chunkEnd = segEnd;
    const uint64_t chunkLen = chunkEnd - chunkStart;

    void *target = reinterpret_cast<void *>(mapBaseAddr + chunkStart);
    if (mmap(target, chunkLen, PROT_READ | PROT_WRITE,
             MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0) == MAP_FAILED) {
        return false;
    }

    const uint64_t fileVaddrStart = seg.vaddr;
    const uint64_t fileVaddrEnd = seg.vaddr + seg.filesz;
    const uint64_t copyStart = std::max(chunkStart, fileVaddrStart);
    const uint64_t copyEnd = std::min(chunkEnd, fileVaddrEnd);
    if (copyEnd > copyStart) {
        const uint64_t fileOff = seg.fileOff + (copyStart - seg.vaddr);
        uint8_t *dst = reinterpret_cast<uint8_t *>(mapBaseAddr + copyStart);
        if (!PreadExact(gWxCacheFd, dst, static_cast<size_t>(copyEnd - copyStart), fileOff)) {
            return false;
        }
    }

    const int prot = ((seg.flags & PF_R) ? PROT_READ : 0) |
                     ((seg.flags & PF_W) ? PROT_WRITE : 0) |
                     ((seg.flags & PF_X) ? PROT_EXEC : 0);
    if (seg.flags & PF_X) {
        __builtin___clear_cache(
            reinterpret_cast<char *>(target),
            reinterpret_cast<char *>(mapBaseAddr + chunkEnd));
    }
    if (mprotect(target, chunkLen, prot) != 0) {
        return false;
    }
    gWxFaultedBitmap[wordIdx].fetch_or(bitMask, std::memory_order_release);
    return true;
}
} // namespace

bool hm_android_resolve_ios_cache(HmAndroidIosCacheSymbols &out, std::string &errorOut)
{
    std::lock_guard<std::mutex> lock(gIosCacheResolveMutex);
    if (gIosCacheResolved) {
        out = gIosCacheSymbols;
        return true;
    }

    // Path 1: Prefer system/split-APK libhm_ioscache.so if present in nativeLibraryDir.
    void *dl = dlopen("libhm_ioscache.so", RTLD_NOW | RTLD_GLOBAL);
    if (dl) {
        auto *base = static_cast<const uint8_t *>(dlsym(dl, "hm_ios_cache_base"));
        auto *desc = static_cast<const uint8_t *>(dlsym(dl, "hm_ios_cache_descriptor"));
        auto *descEnd = static_cast<const uint8_t *>(dlsym(dl, "hm_ios_cache_descriptor_end"));
        auto *data = static_cast<const uint8_t *>(dlsym(dl, "hm_ios_cache_data"));
        auto *dataEnd = static_cast<const uint8_t *>(dlsym(dl, "hm_ios_cache_data_end"));
        auto *pacModePtr = static_cast<const uint64_t *>(dlsym(dl, "hm_ios_cache_pac_mode"));
        if (base && desc && descEnd && data && dataEnd) {
            gIosCacheSymbols = {
                base, desc, descEnd, data, dataEnd,
                pacModePtr ? *pacModePtr : 0ULL,
                false
            };
            gIosCacheResolved = true;
            out = gIosCacheSymbols;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosAndroid",
                "Resolved libhm_ioscache.so via dlopen base=%p", base);
            return true;
        }
    }

    // Path 2: Lazy W^X loader from $HM_SYSROOT/libhm_ioscache.so (on-device IPSW import).
    const char *sysroot = std::getenv("HM_SYSROOT");
    if (!sysroot || !sysroot[0]) {
        errorOut = "ioscache-not-found-no-sysroot";
        return false;
    }
    const std::string cachePath = std::string(sysroot) + "/libhm_ioscache.so";
    const int fd = open(cachePath.c_str(), O_RDONLY | O_CLOEXEC);
    if (fd < 0) {
        errorOut = std::string("ioscache-not-installed: ") + cachePath;
        return false;
    }

    struct stat st {};
    if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode) || st.st_size < static_cast<off_t>(sizeof(Elf64_Ehdr))) {
        close(fd);
        errorOut = "ioscache-stat-failed";
        return false;
    }
    const uint64_t fileSize = static_cast<uint64_t>(st.st_size);

    Elf64_Ehdr eh {};
    if (!PreadExact(fd, &eh, sizeof(eh), 0) ||
            std::memcmp(eh.e_ident, ELFMAG, SELFMAG) != 0 ||
            eh.e_ident[EI_CLASS] != ELFCLASS64 ||
            eh.e_machine != EM_AARCH64 ||
            eh.e_phnum == 0 || eh.e_phnum > kMaxWxCacheSegments) {
        close(fd);
        errorOut = "ioscache-invalid-elf-header";
        return false;
    }

    std::vector<Elf64_Phdr> phdrs(eh.e_phnum);
    if (!PreadExact(fd, phdrs.data(), phdrs.size() * sizeof(Elf64_Phdr), eh.e_phoff)) {
        close(fd);
        errorOut = "ioscache-read-phdrs-failed";
        return false;
    }

    const uint64_t page = static_cast<uint64_t>(sysconf(_SC_PAGESIZE));
    const auto up = [page](uint64_t n) { return (n + page - 1) & ~(page - 1); };
    uint64_t span = 0;
    uint64_t alignment = std::max<uint64_t>(page, 0x4000);
    size_t segCount = 0;
    for (const auto &ph : phdrs) {
        if (ph.p_type != PT_LOAD || ph.p_memsz == 0) continue;
        if (segCount >= kMaxWxCacheSegments) {
            close(fd);
            errorOut = "ioscache-too-many-segments";
            return false;
        }
        if (ph.p_align > 1 && (ph.p_align & (ph.p_align - 1)) == 0 && ph.p_align <= (1ULL << 21)) {
            alignment = std::max<uint64_t>(alignment, ph.p_align);
        }
        span = std::max<uint64_t>(span, up(ph.p_vaddr + ph.p_memsz));
        gWxCacheSegments[segCount++] = {ph.p_vaddr, ph.p_memsz, ph.p_offset, ph.p_filesz, ph.p_flags};
    }

    // Resolve exported symbols from SHT_DYNSYM / SHT_SYMTAB via streaming pread.
    uint64_t vBase = 0, vDesc = 0, vDescEnd = 0, vData = 0, vDataEnd = 0, vPacMode = 0;
    bool hasBase = false, hasDesc = false, hasDescEnd = false, hasData = false, hasDataEnd = false, hasPacMode = false;
    if (eh.e_shoff && eh.e_shnum && eh.e_shentsize == sizeof(Elf64_Shdr)) {
        std::vector<Elf64_Shdr> shdrs(eh.e_shnum);
        if (PreadExact(fd, shdrs.data(), shdrs.size() * sizeof(Elf64_Shdr), eh.e_shoff)) {
            for (const auto &sh : shdrs) {
                if ((sh.sh_type != SHT_DYNSYM && sh.sh_type != SHT_SYMTAB) || sh.sh_link >= shdrs.size()) continue;
                const auto &strSh = shdrs[sh.sh_link];
                if (sh.sh_size > (64ULL << 20) || strSh.sh_size > (64ULL << 20)) continue;
                std::vector<char> strtab(strSh.sh_size);
                std::vector<Elf64_Sym> syms(sh.sh_size / sizeof(Elf64_Sym));
                if (!PreadExact(fd, strtab.data(), strtab.size(), strSh.sh_offset) ||
                        !PreadExact(fd, syms.data(), syms.size() * sizeof(Elf64_Sym), sh.sh_offset)) {
                    continue;
                }
                for (const auto &sym : syms) {
                    if (sym.st_name >= strtab.size()) continue;
                    const char *name = strtab.data() + sym.st_name;
                    if (std::strcmp(name, "hm_ios_cache_base") == 0) { vBase = sym.st_value; hasBase = true; }
                    else if (std::strcmp(name, "hm_ios_cache_descriptor") == 0) { vDesc = sym.st_value; hasDesc = true; }
                    else if (std::strcmp(name, "hm_ios_cache_descriptor_end") == 0) { vDescEnd = sym.st_value; hasDescEnd = true; }
                    else if (std::strcmp(name, "hm_ios_cache_data") == 0) { vData = sym.st_value; hasData = true; }
                    else if (std::strcmp(name, "hm_ios_cache_data_end") == 0) { vDataEnd = sym.st_value; hasDataEnd = true; }
                    else if (std::strcmp(name, "hm_ios_cache_pac_mode") == 0) { vPacMode = sym.st_value; hasPacMode = true; }
                }
                if (hasBase && hasDesc && hasDescEnd && hasData && hasDataEnd) break;
            }
        }
    }
    if (!hasBase || !hasDesc || !hasDescEnd || !hasData || !hasDataEnd || span == 0) {
        close(fd);
        errorOut = "ioscache-missing-required-symbols";
        return false;
    }

    // Reserve aligned PROT_NONE virtual span (zero physical RAM until faulted).
    void *reserve = mmap(nullptr, span + alignment, PROT_NONE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (reserve == MAP_FAILED) {
        close(fd);
        errorOut = "ioscache-reserve-span-failed";
        return false;
    }
    const uintptr_t reserveAddr = reinterpret_cast<uintptr_t>(reserve);
    const uintptr_t alignedAddr = (reserveAddr + alignment - 1) & ~(alignment - 1);
    if (alignedAddr > reserveAddr) munmap(reserve, alignedAddr - reserveAddr);
    const size_t tail = (reserveAddr + span + alignment) - (alignedAddr + span);
    if (tail > 0) munmap(reinterpret_cast<void *>(alignedAddr + span), tail);

    gWxCacheFd = fd;
    gWxCacheMapBase = reinterpret_cast<uint8_t *>(alignedAddr);
    gWxCacheMapSpan = span;
    gWxCacheAnchorVaddr = vBase;
    gWxCacheSegmentCount = segCount;

    // Eagerly map non-executable metadata segments (descriptor, data, pac_mode) + dyld header chunk.
    gWxCacheViewRanges.clear();
    for (size_t i = 0; i < segCount; ++i) {
        const auto &seg = gWxCacheSegments[i];
        gWxCacheViewRanges.push_back({alignedAddr + seg.vaddr, alignedAddr + seg.vaddr + seg.memsz, seg.flags});
        const bool isMetadataSeg = !(seg.flags & PF_X) && seg.memsz <= (256ULL << 20);
        if (isMetadataSeg) {
            const uint64_t segStart = seg.vaddr & ~(page - 1);
            const uint64_t segEnd = up(seg.vaddr + seg.memsz);
            if (mmap(gWxCacheMapBase + segStart, segEnd - segStart, PROT_READ | PROT_WRITE,
                     MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0) != MAP_FAILED) {
                if (seg.filesz > 0 && seg.fileOff + seg.filesz <= fileSize) {
                    PreadExact(fd, gWxCacheMapBase + seg.vaddr, static_cast<size_t>(seg.filesz), seg.fileOff);
                }
                const int prot = ((seg.flags & PF_R) ? PROT_READ : 0) | ((seg.flags & PF_W) ? PROT_WRITE : 0);
                mprotect(gWxCacheMapBase + segStart, segEnd - segStart, prot);
            }
        }
    }
    // Fault in the first 64 KiB at hm_ios_cache_base so the dyld cache header is readable immediately.
    for (size_t i = 0; i < segCount; ++i) {
        const auto &seg = gWxCacheSegments[i];
        if (vBase >= seg.vaddr && vBase < seg.vaddr + seg.memsz) {
            FaultWxCacheChunk(alignedAddr, seg, alignedAddr + vBase);
            break;
        }
    }

    uint64_t pacMode = 0;
    if (hasPacMode && vPacMode + 8 <= span) {
        std::memcpy(&pacMode, gWxCacheMapBase + vPacMode, sizeof(pacMode));
    }

    gWxCacheReady.store(true, std::memory_order_release);
    gIosCacheSymbols = {
        gWxCacheMapBase + vBase,
        gWxCacheMapBase + vDesc,
        gWxCacheMapBase + vDescEnd,
        gWxCacheMapBase + vData,
        gWxCacheMapBase + vDataEnd,
        pacMode,
        true
    };
    gIosCacheResolved = true;
    out = gIosCacheSymbols;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosAndroid",
        "Loaded lazy W^X libhm_ioscache.so from %s base=%p span=%llu segs=%zu",
        cachePath.c_str(), gIosCacheSymbols.base,
        static_cast<unsigned long long>(span), segCount);
    return true;
}

bool hm_android_populate_wx_cache_view(HmSignedGuestView &viewOut)
{
    if (!gWxCacheReady.load(std::memory_order_acquire)) return false;
    viewOut.Clear();
    viewOut.base = MAP_FAILED;
    viewOut.size = static_cast<size_t>(gWxCacheMapSpan);
    viewOut.entry = gWxCacheMapBase + gWxCacheAnchorVaddr;
    viewOut.originalEntry = viewOut.entry;
    viewOut.originalBase = gWxCacheMapBase;
    viewOut.ranges = gWxCacheViewRanges;
    return true;
}

bool hm_android_fault_wx_cache(uint64_t address)
{
    if (!gWxCacheReady.load(std::memory_order_acquire) || gWxCacheFd < 0) return false;
    const uint64_t baseAddr = reinterpret_cast<uint64_t>(gWxCacheMapBase);
    if (address < baseAddr || address >= baseAddr + gWxCacheMapSpan) return false;
    const uint64_t rel = address - baseAddr;
    for (size_t i = 0; i < gWxCacheSegmentCount; ++i) {
        const auto &seg = gWxCacheSegments[i];
        if ((seg.flags & PF_X) && rel >= seg.vaddr && rel < seg.vaddr + seg.memsz) {
            return FaultWxCacheChunk(baseAddr, seg, address);
        }
    }
    return false;
}
