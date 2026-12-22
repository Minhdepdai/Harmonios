#include "code_registry.h"

extern "C" {
void *hm_rust_code_registry_new();
void hm_rust_code_registry_free(void *registry);
bool hm_rust_code_registry_register(
    void *registry, uintptr_t start, uintptr_t end,
    int32_t sourceFd, uint64_t fileOffset, uint32_t flags);
bool hm_rust_code_registry_unregister(void *registry, uintptr_t start, uintptr_t end);
void hm_rust_code_registry_clear(void *registry);
bool hm_rust_code_registry_lookup(
    const void *registry, uintptr_t pc, hm::exec::InterpretedCodeRegion *outRegion);
uint64_t hm_rust_code_registry_epoch(const void *registry);
size_t hm_rust_code_registry_count(const void *registry);
}

namespace hm::exec {

InterpretedCodeRegistry::InterpretedCodeRegistry() noexcept
    : rustHandle_(hm_rust_code_registry_new()) {}

InterpretedCodeRegistry::~InterpretedCodeRegistry() noexcept {
    hm_rust_code_registry_free(rustHandle_);
    rustHandle_ = nullptr;
}

bool InterpretedCodeRegistry::Register(uintptr_t start, uintptr_t end, int32_t sourceFd,
                                       uint64_t fileOffset, uint32_t flags) noexcept {
    return hm_rust_code_registry_register(rustHandle_, start, end, sourceFd, fileOffset, flags);
}

bool InterpretedCodeRegistry::Unregister(uintptr_t start, uintptr_t end) noexcept {
    return hm_rust_code_registry_unregister(rustHandle_, start, end);
}

void InterpretedCodeRegistry::Clear() noexcept {
    hm_rust_code_registry_clear(rustHandle_);
}

bool InterpretedCodeRegistry::LookupLockFree(uintptr_t pc,
                                             InterpretedCodeRegion *outRegion) const noexcept {
    return hm_rust_code_registry_lookup(rustHandle_, pc, outRegion);
}

uint64_t InterpretedCodeRegistry::CurrentEpoch() const noexcept {
    return hm_rust_code_registry_epoch(rustHandle_);
}

size_t InterpretedCodeRegistry::Count() const noexcept {
    return hm_rust_code_registry_count(rustHandle_);
}

} // namespace hm::exec
