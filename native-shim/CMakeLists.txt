cmake_minimum_required(VERSION 3.16)
project(HarmoniosLiteNativeShim LANGUAGES CXX ASM)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

if(DEFINED PACKAGE_FIND_FILE)
    include(${PACKAGE_FIND_FILE})
endif()

get_filename_component(HM_LITE_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/.." ABSOLUTE)

# Target architecture validation (HarmonyOS ARM64 / Kirin 9000S)
if(OHOS_ARCH STREQUAL "arm64-v8a" OR CMAKE_SYSTEM_PROCESSOR MATCHES "^(aarch64|arm64)$" OR NOT DEFINED OHOS_ARCH)
    set(HM_RUST_TARGET "aarch64-unknown-linux-ohos")
    set(HM_IS_ARM64 TRUE)
else()
    message(FATAL_ERROR "HarmoniosLite native-shim targets aarch64-unknown-linux-ohos (arm64-v8a); got OHOS_ARCH=${OHOS_ARCH}")
endif()

# Rust static library: rust-core/target/aarch64-unknown-linux-ohos/release/liblite_runtime.a
if(DEFINED ENV{HM_LITE_CARGO_TARGET_DIR} AND NOT "$ENV{HM_LITE_CARGO_TARGET_DIR}" STREQUAL "")
    set(HM_CARGO_TARGET_DIR "$ENV{HM_LITE_CARGO_TARGET_DIR}")
else()
    set(HM_CARGO_TARGET_DIR "${HM_LITE_ROOT}/rust-core/target")
endif()

set(HM_LITE_RUST_LIB "${HM_CARGO_TARGET_DIR}/${HM_RUST_TARGET}/release/liblite_runtime.a")

# Windows 8.3 short-path fix for OHOS NDK sysroot (avoids spaces breaking Rust cc/clang flags)
set(HM_SHORT_SYSROOT "${CMAKE_SYSROOT}")
if(CMAKE_HOST_WIN32 AND NOT "${CMAKE_SYSROOT}" STREQUAL "")
    file(TO_NATIVE_PATH "${CMAKE_SYSROOT}" HM_NATIVE_SYSROOT)
    execute_process(
        COMMAND cmd /c for %I in ("${HM_NATIVE_SYSROOT}") do @echo %~sI
        OUTPUT_VARIABLE HM_SHORT_SYSROOT_RAW
        OUTPUT_STRIP_TRAILING_WHITESPACE
        ERROR_QUIET
    )
    if(NOT "${HM_SHORT_SYSROOT_RAW}" STREQUAL "")
        file(TO_CMAKE_PATH "${HM_SHORT_SYSROOT_RAW}" HM_SHORT_SYSROOT)
    endif()
endif()

# Enforce LSE atomics in Rust codegen for Kirin 9000S / ARMv8.2-A
if(DEFINED ENV{RUSTFLAGS} AND NOT "$ENV{RUSTFLAGS}" STREQUAL "")
    set(HM_RUSTFLAGS "$ENV{RUSTFLAGS} -C target-feature=+lse")
else()
    set(HM_RUSTFLAGS "-C target-feature=+lse")
endif()

# Optional on-demand cargo build when rust-core/Cargo.toml is present and no prebuilt override is set
option(HM_LITE_BUILD_RUST "Invoke cargo to build liblite_runtime.a automatically" ON)
if(HM_LITE_BUILD_RUST AND EXISTS "${HM_LITE_ROOT}/rust-core/Cargo.toml")
    find_program(CARGO_EXECUTABLE cargo HINTS "$ENV{USERPROFILE}/.cargo/bin" "$ENV{HOME}/.cargo/bin")
    if(CARGO_EXECUTABLE)
        get_filename_component(HM_CLANG_DIR "${CMAKE_CXX_COMPILER}" DIRECTORY)
        file(GLOB_RECURSE HM_RUST_SOURCES CONFIGURE_DEPENDS
            "${HM_LITE_ROOT}/rust-core/src/*.rs"
            "${HM_LITE_ROOT}/rust-core/crates/*/src/*.rs"
            "${HM_LITE_ROOT}/rust-core/Cargo.toml"
        )
        set(HM_RUST_ENV
            "CARGO_TARGET_DIR=${HM_CARGO_TARGET_DIR}"
            "RUSTC_WRAPPER="
            "RUSTFLAGS=${HM_RUSTFLAGS}"
        )
        if(NOT "${HM_CLANG_DIR}" STREQUAL "")
            list(APPEND HM_RUST_ENV "CC_aarch64_unknown_linux_ohos=${HM_CLANG_DIR}/clang")
        endif()
        if(NOT "${HM_SHORT_SYSROOT}" STREQUAL "")
            list(APPEND HM_RUST_ENV
                "CFLAGS_aarch64_unknown_linux_ohos=--target=aarch64-linux-ohos --sysroot=${HM_SHORT_SYSROOT}"
            )
        endif()
        if(CMAKE_AR)
            list(APPEND HM_RUST_ENV "AR_aarch64_unknown_linux_ohos=${CMAKE_AR}")
        endif()

        add_custom_command(
            OUTPUT "${HM_LITE_RUST_LIB}"
            COMMAND "${CMAKE_COMMAND}" -E env ${HM_RUST_ENV}
                "${CARGO_EXECUTABLE}" build
                --manifest-path "${HM_LITE_ROOT}/rust-core/Cargo.toml"
                --package lite-runtime
                --target "${HM_RUST_TARGET}"
                --release
                --lib
            DEPENDS ${HM_RUST_SOURCES}
            COMMENT "Building HarmoniosLite rust-core (${HM_RUST_TARGET})"
            VERBATIM
        )
        add_custom_target(lite_runtime_rust_build DEPENDS "${HM_LITE_RUST_LIB}")
    endif()
endif()

add_library(lite_runtime STATIC IMPORTED GLOBAL)
set_target_properties(lite_runtime PROPERTIES IMPORTED_LOCATION "${HM_LITE_RUST_LIB}")
if(TARGET lite_runtime_rust_build)
    add_dependencies(lite_runtime lite_runtime_rust_build)
endif()

# Native N-API + QoS/Pager shim library
add_library(harmonios_lite SHARED
    "${CMAKE_CURRENT_SOURCE_DIR}/src/napi_entry.cpp"
    "${CMAKE_CURRENT_SOURCE_DIR}/src/pager_qos_shim.cpp"
    "${CMAKE_CURRENT_SOURCE_DIR}/src/guest_exec_shim.cpp"
    "${CMAKE_CURRENT_SOURCE_DIR}/src/enter_guest.S"
    "${CMAKE_CURRENT_SOURCE_DIR}/src/objc_msg_send.S"
)

target_include_directories(harmonios_lite
    PUBLIC
        "${CMAKE_CURRENT_SOURCE_DIR}/include"
)

target_compile_options(harmonios_lite PRIVATE
    -O3
    -march=armv8.2-a+lse+dotprod+rcpc
    -fvisibility=hidden
    -Wall
    -Wextra
    -Wno-unused-parameter
    -Wno-unused-command-line-argument
)

target_compile_definitions(harmonios_lite PRIVATE
    HM_LITE_ARCH_ARM64=1
    HM_LITE_SINGLE_PROCESS=1
)

# Resolve HarmonyOS NDK libraries
find_library(HM_NAPI_LIB NAMES ace_napi.z libace_napi.z.so)
find_library(HM_HILOG_LIB NAMES hilog_ndk.z libhilog_ndk.z.so)
find_library(HM_NATIVE_WINDOW_LIB NAMES native_window libnative_window.so)

if(NOT HM_NAPI_LIB)
    set(HM_NAPI_LIB libace_napi.z.so)
endif()
if(NOT HM_HILOG_LIB)
    set(HM_HILOG_LIB libhilog_ndk.z.so)
endif()
if(NOT HM_NATIVE_WINDOW_LIB)
    set(HM_NATIVE_WINDOW_LIB native_window)
endif()

target_link_libraries(harmonios_lite PRIVATE
    lite_runtime
    ${HM_NAPI_LIB}
    ${HM_HILOG_LIB}
    ${HM_NATIVE_WINDOW_LIB}
    dl
    m
    pthread
)

set_target_properties(harmonios_lite PROPERTIES
    OUTPUT_NAME "harmonios_lite"
    CXX_VISIBILITY_PRESET hidden
)
