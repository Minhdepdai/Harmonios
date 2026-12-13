cmake_minimum_required(VERSION 3.16)
project(HarmoniosInstallerNative LANGUAGES CXX)
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

get_filename_component(INST_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/../../../.." ABSOLUTE)
set(RUST_LIB "${INST_ROOT}/rust/target/aarch64-unknown-linux-ohos/release/libharmonios_ohos_installer.a")

if(NOT EXISTS "${RUST_LIB}")
    message(FATAL_ERROR "Missing prebuilt Rust library: ${RUST_LIB}. Build ohos-installer/rust for aarch64-unknown-linux-ohos first.")
endif()

add_library(harmonios_ohos_installer STATIC IMPORTED)
set_target_properties(harmonios_ohos_installer PROPERTIES IMPORTED_LOCATION "${RUST_LIB}")

add_library(hm_installer SHARED napi_init.cpp)
target_compile_options(hm_installer PRIVATE -Wno-unused-command-line-argument)
target_link_options(hm_installer PRIVATE -Wl,--gc-sections -Wl,--strip-all)
target_link_libraries(hm_installer PRIVATE
    harmonios_ohos_installer
    libace_napi.z.so
    libhilog_ndk.z.so
    dl
    m
)
