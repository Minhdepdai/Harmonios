cmake_minimum_required(VERSION 3.16)
project(Harmonios LANGUAGES CXX ASM)
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

add_library(hm_load_probe SHARED load_probe.cpp)
target_link_libraries(hm_load_probe PRIVATE libace_napi.z.so libhilog_ndk.z.so dl)

if(DEFINED PACKAGE_FIND_FILE)
    include(${PACKAGE_FIND_FILE})
endif()

get_filename_component(HM_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/../../../.." ABSOLUTE)
find_program(CARGO_EXECUTABLE cargo HINTS "$ENV{HOME}/.cargo/bin" REQUIRED)
file(GLOB_RECURSE HM_TOOL_SOURCES CONFIGURE_DEPENDS "${HM_ROOT}/tools/converter/src/*.rs")
set(HM_TOOL_COMMAND "${CARGO_EXECUTABLE}" run --quiet --locked
    --manifest-path "${HM_ROOT}/tools/converter/Cargo.toml" --)
list(APPEND HM_TOOL_SOURCES "${HM_ROOT}/tools/converter/Cargo.toml" "${HM_ROOT}/tools/converter/Cargo.lock")
set(HM_CACHE_PACKAGE "${HM_ROOT}/artifacts/ios27-aot/package.json")
if(EXISTS "${HM_CACHE_PACKAGE}")
    list(APPEND HM_TOOL_SOURCES "${HM_CACHE_PACKAGE}")
endif()
if(OHOS_ARCH STREQUAL "arm64-v8a" OR CMAKE_SYSTEM_PROCESSOR STREQUAL "aarch64")
    set(HM_RUST_TARGET aarch64-unknown-linux-ohos)
elseif(OHOS_ARCH STREQUAL "x86_64" OR CMAKE_SYSTEM_PROCESSOR STREQUAL "x86_64")
    set(HM_RUST_TARGET x86_64-unknown-linux-ohos)
else()
    message(FATAL_ERROR "Unsupported HarmonyOS architecture: ${OHOS_ARCH}")
endif()

set(HM_CARGO_DIR "${CMAKE_CURRENT_BINARY_DIR}/rust")
set(HM_RUST_LIBRARY "${HM_CARGO_DIR}/${HM_RUST_TARGET}/release/libharmonios_runtime.a")
file(GLOB_RECURSE HM_RUST_SOURCES CONFIGURE_DEPENDS "${HM_ROOT}/runtime/src/*.rs")
add_custom_command(OUTPUT "${HM_RUST_LIBRARY}"
    COMMAND "${CMAKE_COMMAND}" -E env "CARGO_TARGET_DIR=${HM_CARGO_DIR}"
        "${CARGO_EXECUTABLE}" build --manifest-path "${HM_ROOT}/runtime/Cargo.toml"
        --target "${HM_RUST_TARGET}" --release --lib --locked
    DEPENDS ${HM_RUST_SOURCES} "${HM_ROOT}/runtime/Cargo.toml" "${HM_ROOT}/runtime/Cargo.lock"
    COMMENT "Building Rust Mach-O runtime for ${HM_RUST_TARGET}" VERBATIM)
add_custom_target(harmonios_rust_build DEPENDS "${HM_RUST_LIBRARY}")
add_library(harmonios_runtime STATIC IMPORTED)
set_target_properties(harmonios_runtime PROPERTIES IMPORTED_LOCATION "${HM_RUST_LIBRARY}")
add_dependencies(harmonios_runtime harmonios_rust_build)

set(HM_EXECUTION_PROBE_SOURCES
    "${HM_ROOT}/native/platform/execution_probe.cpp"
    "${HM_ROOT}/native/platform/execution_probe/audit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/darwin_dispatch.cpp"
    "${HM_ROOT}/native/platform/execution_probe/execute.cpp"
    "${HM_ROOT}/native/platform/execution_probe/input.cpp"
    "${HM_ROOT}/native/platform/execution_probe/render_server.cpp"
    "${HM_ROOT}/native/platform/execution_probe/result.cpp"
    "${HM_ROOT}/native/platform/execution_probe/scene.cpp"
    "${HM_ROOT}/native/platform/execution_probe/scene_guard.cpp"
    "${HM_ROOT}/native/platform/execution_probe/scene_render.cpp"
    "${HM_ROOT}/native/platform/execution_probe/scene_runtime.cpp"
    "${HM_ROOT}/native/platform/execution_probe/signal.cpp"
    "${HM_ROOT}/native/platform/execution_probe/state.cpp"
    "${HM_ROOT}/native/platform/execution_probe/syscall.cpp"
    "${HM_ROOT}/native/platform/execution_probe/workers.cpp"
)

set(HM_NATIVE_SOURCES napi_init.cpp ${HM_EXECUTION_PROBE_SOURCES}
    "${HM_ROOT}/native/platform/cache_image.cpp" "${HM_ROOT}/native/platform/code_signature.cpp" "${HM_ROOT}/native/platform/guest_files.cpp"
    "${HM_ROOT}/native/platform/guest_network.cpp" "${HM_ROOT}/native/platform/network_probe.cpp"
    "${HM_ROOT}/native/platform/objc_aot.cpp" "${HM_ROOT}/native/platform/data_pager.cpp" "${HM_ROOT}/native/graphics/bgra_frame.cpp"
    "${HM_ROOT}/native/graphics/harmony_surface.cpp"
    "${HM_ROOT}/native/graphics/frame_diagnostics.cpp"
    "${HM_ROOT}/native/graphics/ca_renderer_probe.cpp")
if(HM_RUST_TARGET STREQUAL "aarch64-unknown-linux-ohos")
    set(HM_PACKED_PROBE "${CMAKE_CURRENT_BINARY_DIR}/packed_probe.S")
    add_custom_command(OUTPUT "${HM_PACKED_PROBE}"
        COMMAND ${HM_TOOL_COMMAND} pack-probe
            "${HM_ROOT}/tests/fixtures/return42.macho" "${HM_PACKED_PROBE}"
        DEPENDS ${HM_TOOL_SOURCES}
            "${HM_ROOT}/tests/fixtures/return42.macho" VERBATIM)
    list(APPEND HM_NATIVE_SOURCES "${HM_PACKED_PROBE}")
    set(HM_DARWIN_DIR "${CMAKE_CURRENT_BINARY_DIR}/darwin")
    add_custom_command(OUTPUT "${HM_DARWIN_DIR}/darwin_probes.S" "${HM_DARWIN_DIR}/darwin_probes.h"
        COMMAND ${HM_TOOL_COMMAND} pack-darwin-probe "${HM_DARWIN_DIR}"
        DEPENDS ${HM_TOOL_SOURCES} VERBATIM)
    list(APPEND HM_NATIVE_SOURCES "${HM_DARWIN_DIR}/darwin_probes.S" "${HM_DARWIN_DIR}/darwin_probes.h")
    list(APPEND HM_NATIVE_SOURCES "${HM_ROOT}/native/abi/pac_probe.S")
    list(APPEND HM_NATIVE_SOURCES "${HM_ROOT}/native/abi/guest_stack.S")
    list(APPEND HM_NATIVE_SOURCES "${HM_ROOT}/native/abi/pac_sign.S")
    list(APPEND HM_NATIVE_SOURCES "${HM_ROOT}/native/abi/scene_trampoline.S")
    list(APPEND HM_NATIVE_SOURCES "${HM_ROOT}/native/abi/direct_call_stub.S")
    get_filename_component(HM_LLVM_DIR "${CMAKE_ASM_COMPILER}" DIRECTORY)
    set(HM_BOOTSTRAP_DIR "${CMAKE_CURRENT_BINARY_DIR}/bootstrap")
    add_custom_command(OUTPUT "${HM_BOOTSTRAP_DIR}/bootstrap.macho"
        COMMAND ${HM_TOOL_COMMAND} make-bootstrap-fixture "${HM_BOOTSTRAP_DIR}"
            --clang "${CMAKE_ASM_COMPILER}" --objcopy "${HM_LLVM_DIR}/llvm-objcopy"
        DEPENDS ${HM_TOOL_SOURCES} VERBATIM)
    add_custom_command(OUTPUT "${HM_BOOTSTRAP_DIR}/packed_bootstrap.S" "${HM_BOOTSTRAP_DIR}/packed_bootstrap.h"
            "${HM_BOOTSTRAP_DIR}/packed_bootstrap.ld"
        COMMAND ${HM_TOOL_COMMAND} pack-macho
            "${HM_BOOTSTRAP_DIR}/bootstrap.macho" "${HM_BOOTSTRAP_DIR}" --role bootstrap
        DEPENDS "${HM_BOOTSTRAP_DIR}/bootstrap.macho" ${HM_TOOL_SOURCES} ${HM_RUST_SOURCES} VERBATIM)
    list(APPEND HM_NATIVE_SOURCES "${HM_BOOTSTRAP_DIR}/packed_bootstrap.S" "${HM_BOOTSTRAP_DIR}/packed_bootstrap.h")
    set(HM_SHARED_CACHE "${HM_ROOT}/artifacts/ios27-system/cache/dyld_shared_cache_arm64e")
    set(HM_FULL_HSP "${HM_ROOT}/ioscache/build/default/intermediates/stripped_native_libs/default/arm64-v8a/libhm_ioscache.so")
    if(NOT EXISTS "${HM_SHARED_CACHE}" AND EXISTS "${HM_FULL_HSP}")
        set(HM_SHARED_CACHE "${HM_FULL_HSP}")
        message(STATUS "Using the complete HSP as the target AOT metadata source")
    endif()
    set(HM_APPLE_DYLD "${HM_ROOT}/artifacts/ios27-system/bootstrap/dyld")
    if(NOT EXISTS "${HM_APPLE_DYLD}")
        set(HM_APPLE_DYLD "${HM_ROOT}/runtime/sysroot/usr/lib/dyld")
    endif()
    if(EXISTS "${HM_APPLE_DYLD}")
        set(HM_DYLD_DIR "${CMAKE_CURRENT_BINARY_DIR}/apple-dyld")
        if(EXISTS "${HM_SHARED_CACHE}")
            add_custom_command(OUTPUT "${HM_DYLD_DIR}/packed_dyld.S" "${HM_DYLD_DIR}/packed_dyld.h"
                    "${HM_DYLD_DIR}/packed_dyld.ld"
                COMMAND ${HM_TOOL_COMMAND} prepare-bootstrap
                    "${HM_APPLE_DYLD}" "${HM_SHARED_CACHE}" "${HM_DYLD_DIR}"
                DEPENDS "${HM_APPLE_DYLD}" "${HM_SHARED_CACHE}" ${HM_TOOL_SOURCES} ${HM_RUST_SOURCES} VERBATIM)
        elseif(EXISTS "${HM_DYLD_DIR}/packed_dyld.S" AND EXISTS "${HM_DYLD_DIR}/packed_dyld.h"
                AND EXISTS "${HM_DYLD_DIR}/packed_dyld.ld" AND EXISTS "${HM_DYLD_DIR}/bridge.json")
            message(STATUS "Reusing the audited packed dyld; the original shared cache is unavailable")
        else()
            message(FATAL_ERROR "The original shared cache and reusable packed dyld are both unavailable")
        endif()
        list(APPEND HM_NATIVE_SOURCES "${HM_DYLD_DIR}/packed_dyld.S" "${HM_DYLD_DIR}/packed_dyld.h")
    endif()
    set(HM_OBJC_DYLIB "${HM_ROOT}/artifacts/ios27-system/usr/lib/libobjc-trampolines.dylib")
    if(NOT EXISTS "${HM_OBJC_DYLIB}")
        set(HM_OBJC_DYLIB "${HM_ROOT}/artifacts/staged-sysroot/usr/lib/libobjc-trampolines.dylib")
    endif()
    if(EXISTS "${HM_OBJC_DYLIB}")
        set(HM_OBJC_DIR "${CMAKE_CURRENT_BINARY_DIR}/objc-trampolines")
        add_custom_command(OUTPUT "${HM_OBJC_DIR}/objc_trampolines.S"
                "${HM_OBJC_DIR}/objc_trampolines.h" "${HM_OBJC_DIR}/objc_trampolines.ld"
            COMMAND ${HM_TOOL_COMMAND} pack-objc-trampolines
                "${HM_OBJC_DYLIB}" "${HM_OBJC_DIR}"
            DEPENDS "${HM_OBJC_DYLIB}" ${HM_TOOL_SOURCES} VERBATIM)
        list(APPEND HM_NATIVE_SOURCES "${HM_OBJC_DIR}/objc_trampolines.S" "${HM_OBJC_DIR}/objc_trampolines.h")
    endif()
    set(HM_TARGET_IMAGE "${HM_ROOT}/harmonios/src/main/resources/rawfile/target/executable")
    if(EXISTS "${HM_TARGET_IMAGE}")
        set(HM_AOT_DIR "${CMAKE_CURRENT_BINARY_DIR}/aot")
        if(EXISTS "${HM_SHARED_CACHE}")
            add_custom_command(OUTPUT "${HM_AOT_DIR}/packed_target.S" "${HM_AOT_DIR}/packed_target.h"
                    "${HM_AOT_DIR}/packed_target.ld"
                COMMAND ${HM_TOOL_COMMAND} pack-macho "${HM_TARGET_IMAGE}" "${HM_AOT_DIR}"
                DEPENDS ${HM_TOOL_SOURCES}
                    "${HM_TARGET_IMAGE}" "${HM_SHARED_CACHE}" ${HM_RUST_SOURCES} VERBATIM)
        elseif(EXISTS "${HM_AOT_DIR}/packed_target.S" AND EXISTS "${HM_AOT_DIR}/packed_target.h"
                AND EXISTS "${HM_AOT_DIR}/packed_target.ld" AND EXISTS "${HM_AOT_DIR}/abi-plan.json")
            message(STATUS "Reusing the audited packed target; the original shared cache is unavailable")
        else()
            message(FATAL_ERROR "The original shared cache and reusable packed target are both unavailable")
        endif()
        list(APPEND HM_NATIVE_SOURCES "${HM_AOT_DIR}/packed_target.S" "${HM_AOT_DIR}/packed_target.h")
    endif()
endif()
add_library(harmonios SHARED ${HM_NATIVE_SOURCES})
target_compile_definitions(harmonios PRIVATE _GNU_SOURCE)
if(DEFINED HM_DARWIN_DIR)
    target_include_directories(harmonios PRIVATE "${HM_DARWIN_DIR}")
endif()
if(DEFINED HM_BOOTSTRAP_DIR)
    target_include_directories(harmonios PRIVATE "${HM_BOOTSTRAP_DIR}")
    target_link_options(harmonios PRIVATE "-Wl,-T,${HM_BOOTSTRAP_DIR}/packed_bootstrap.ld")
    set_property(TARGET harmonios APPEND PROPERTY LINK_DEPENDS "${HM_BOOTSTRAP_DIR}/packed_bootstrap.ld")
endif()
if(DEFINED HM_AOT_DIR)
    target_include_directories(harmonios PRIVATE "${HM_AOT_DIR}")
    target_compile_definitions(harmonios PRIVATE HM_HAS_AOT_TARGET=1)
    target_link_options(harmonios PRIVATE "-Wl,-T,${HM_AOT_DIR}/packed_target.ld")
    set_property(TARGET harmonios APPEND PROPERTY LINK_DEPENDS "${HM_AOT_DIR}/packed_target.ld")
endif()
if(DEFINED HM_OBJC_DIR)
    target_include_directories(harmonios PRIVATE "${HM_OBJC_DIR}")
    target_compile_definitions(harmonios PRIVATE HM_HAS_OBJC_AOT=1)
    target_link_options(harmonios PRIVATE "-Wl,-T,${HM_OBJC_DIR}/objc_trampolines.ld")
    set_property(TARGET harmonios APPEND PROPERTY LINK_DEPENDS "${HM_OBJC_DIR}/objc_trampolines.ld")
    add_custom_command(TARGET harmonios POST_BUILD
        COMMAND ${HM_TOOL_COMMAND} pack-objc-trampolines
            "${HM_OBJC_DYLIB}" --verify-elf "$<TARGET_FILE:harmonios>"
        VERBATIM)
endif()
if(DEFINED HM_DYLD_DIR)
    target_include_directories(harmonios PRIVATE "${HM_DYLD_DIR}")
    target_compile_definitions(harmonios PRIVATE HM_HAS_BOOT_DYLD=1)
    target_link_options(harmonios PRIVATE "-Wl,-T,${HM_DYLD_DIR}/packed_dyld.ld")
    set_property(TARGET harmonios APPEND PROPERTY LINK_DEPENDS "${HM_DYLD_DIR}/packed_dyld.ld")
endif()
target_include_directories(harmonios PRIVATE "${HM_ROOT}/include" "${HM_ROOT}/native/include" "${HM_ROOT}/native/platform"
    "${HM_ROOT}/native/graphics")
set(HM_CACHE_ELF "${HM_ROOT}/artifacts/ios27-aot/libhm_ioscache.so")
if(HM_RUST_TARGET STREQUAL "aarch64-unknown-linux-ohos" AND EXISTS "${HM_CACHE_ELF}")
    target_compile_definitions(harmonios PRIVATE HM_HAS_IOS_CACHE=1)
    # Keep a loader dependency on the signed HSP library. RTLD_GLOBAL alone
    # does not export symbols between Harmony module namespaces. Passing the
    # link flags directly avoids a CMake IMPORTED target being copied into
    # the entry HAP by Hvigor's native-library packaging step.
    target_link_options(harmonios PRIVATE "-L${HM_ROOT}/artifacts/ios27-aot"
        "-Wl,--no-as-needed" "-lhm_ioscache" "-Wl,--as-needed")
endif()
target_link_libraries(harmonios PRIVATE harmonios_runtime libace_napi.z.so libhilog_ndk.z.so
    native_window libnative_drawing.so dl m)
target_link_options(harmonios PRIVATE "-Wl,--exclude-libs,ALL")
