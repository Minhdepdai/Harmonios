cmake_minimum_required(VERSION 3.16)
project(HarmoniosGuestTarget LANGUAGES CXX ASM)
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

if(NOT DEFINED HM_ROOT)
    get_filename_component(HM_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/../../../../.." ABSOLUTE)
endif()
if(NOT DEFINED HM_HOST_BUNDLE_ID)
    set(HM_HOST_BUNDLE_ID "fun.oboard.harmonios")
endif()
find_program(CARGO_EXECUTABLE cargo HINTS "$ENV{HOME}/.cargo/bin" REQUIRED)
file(GLOB_RECURSE HM_TOOL_SOURCES CONFIGURE_DEPENDS "${HM_ROOT}/tools/converter/src/*.rs")
list(APPEND HM_TOOL_SOURCES "${HM_ROOT}/tools/converter/Cargo.toml" "${HM_ROOT}/tools/converter/Cargo.lock")
set(HM_TOOL_COMMAND "${CARGO_EXECUTABLE}" run --quiet --locked
    --manifest-path "${HM_ROOT}/tools/converter/Cargo.toml" --)
if(DEFINED ENV{HARMONIOS_TOOLS_BINARY})
    set(HM_TOOL_COMMAND "$ENV{HARMONIOS_TOOLS_BINARY}")
endif()

# HarmonyOS exposes native libraries from all entry HAPs in the host package's
# shared library directory. A fixed libhm_target.so name would therefore bind
# one guest's AOT image to every other guest. Give the target library the
# generated module name and compile that name into this guest's loader. The
# loader itself must be module-named as well: same-named libraries from every
# guest HAP overwrite each other in the shared directory, and the last
# installed guest's loader would bind every other guest to its target.
get_filename_component(HM_GUEST_DIRECTORY "${CMAKE_CURRENT_SOURCE_DIR}/../../.." ABSOLUTE)
get_filename_component(HM_GUEST_MODULE "${HM_GUEST_DIRECTORY}" NAME)
set(HM_TARGET_LIBRARY "hm_target_${HM_GUEST_MODULE}")
set(HM_LOADER_LIBRARY "hm_load_probe_${HM_GUEST_MODULE}")
add_library(${HM_LOADER_LIBRARY} SHARED "${HM_ROOT}/harmonios/src/main/cpp/load_probe.cpp")
target_compile_definitions(${HM_LOADER_LIBRARY} PRIVATE
    HM_TARGET_LIBRARY_NAME="lib${HM_TARGET_LIBRARY}.so"
    HM_RUNTIME_MODULE_PATH="${HM_HOST_BUNDLE_ID}/hmruntime")
target_link_libraries(${HM_LOADER_LIBRARY} PRIVATE libace_napi.z.so libhilog_ndk.z.so dl)

if(NOT OHOS_ARCH STREQUAL "arm64-v8a" AND NOT CMAKE_SYSTEM_PROCESSOR STREQUAL "aarch64")
    message(FATAL_ERROR "Independent guest HAPs currently require arm64-v8a")
endif()
set(HM_SHARED_CACHE "${HM_ROOT}/artifacts/ios27-system/cache/dyld_shared_cache_arm64e")
set(HM_FULL_HSP "${HM_ROOT}/ioscache/build/default/intermediates/stripped_native_libs/default/arm64-v8a/libhm_ioscache.so")
    # Read immutable cache inputs while Hvigor refreshes stripped intermediates.
    if(EXISTS "${HM_ROOT}/artifacts/ios27-aot/libhm_ioscache.so")
        set(HM_FULL_HSP "${HM_ROOT}/artifacts/ios27-aot/libhm_ioscache.so")
    endif()
if(NOT EXISTS "${HM_SHARED_CACHE}" AND EXISTS "${HM_FULL_HSP}")
    set(HM_SHARED_CACHE "${HM_FULL_HSP}")
endif()
set(HM_TARGET_IMAGE "${CMAKE_CURRENT_SOURCE_DIR}/../resources/rawfile/target/executable")
if(NOT EXISTS "${HM_TARGET_IMAGE}")
    message(FATAL_ERROR "Guest executable is not staged: ${HM_TARGET_IMAGE}")
endif()
set(HM_AOT_DIR "${CMAKE_CURRENT_BINARY_DIR}/aot")
if(EXISTS "${HM_SHARED_CACHE}")
    add_custom_command(OUTPUT "${HM_AOT_DIR}/packed_target.S" "${HM_AOT_DIR}/packed_target.h"
            "${HM_AOT_DIR}/packed_target.ld"
        COMMAND ${HM_TOOL_COMMAND} pack-macho "${HM_TARGET_IMAGE}" "${HM_AOT_DIR}"
        DEPENDS ${HM_TOOL_SOURCES} "${HM_TARGET_IMAGE}" "${HM_SHARED_CACHE}" VERBATIM)
elseif(EXISTS "${HM_AOT_DIR}/packed_target.S" AND EXISTS "${HM_AOT_DIR}/packed_target.h"
        AND EXISTS "${HM_AOT_DIR}/packed_target.ld" AND EXISTS "${HM_AOT_DIR}/abi-plan.json")
    message(STATUS "Reusing the audited packed target; the original shared cache is unavailable")
else()
    message(FATAL_ERROR "The original shared cache and reusable packed target are both unavailable")
endif()

add_library(${HM_TARGET_LIBRARY} SHARED
    "${HM_ROOT}/native/platform/target_descriptor.cpp"
    "${HM_AOT_DIR}/packed_target.S")
target_include_directories(${HM_TARGET_LIBRARY} PRIVATE "${HM_AOT_DIR}" "${HM_ROOT}/native/platform")
target_link_options(${HM_TARGET_LIBRARY} PRIVATE "-Wl,-T,${HM_AOT_DIR}/packed_target.ld")
set_property(TARGET ${HM_TARGET_LIBRARY} APPEND PROPERTY LINK_DEPENDS "${HM_AOT_DIR}/packed_target.ld")

# Loading the per-guest target library pulls in the shared runtime and calls
# its explicit target-registration C ABI. Do not copy libharmonios.so into
# this HAP.
set(HM_RUNTIME_LIBRARY_DIR "${HM_ROOT}/hmruntime/build/default/intermediates/libs/default/arm64-v8a")
target_link_options(${HM_TARGET_LIBRARY} PRIVATE "-L${HM_RUNTIME_LIBRARY_DIR}"
    "-Wl,--no-as-needed" "-lharmonios" "-Wl,--as-needed")
target_link_libraries(${HM_TARGET_LIBRARY} PRIVATE libhilog_ndk.z.so)
