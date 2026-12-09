#include "android_wx_loader.h"
#include "hm_log.h"

#include <algorithm>
#include <cerrno>
#include <cstring>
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
