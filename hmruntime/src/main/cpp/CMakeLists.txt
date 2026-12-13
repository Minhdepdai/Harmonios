cmake_minimum_required(VERSION 3.16)
project(HarmoniosRuntime LANGUAGES CXX ASM)
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
add_compile_options(-Wno-unused-command-line-argument)

if(DEFINED PACKAGE_FIND_FILE)
    include(${PACKAGE_FIND_FILE})
endif()

get_filename_component(HM_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/../../../.." ABSOLUTE)
find_program(CARGO_EXECUTABLE cargo HINTS "$ENV{HOME}/.cargo/bin" REQUIRED)
file(GLOB_RECURSE HM_TOOL_SOURCES CONFIGURE_DEPENDS "${HM_ROOT}/tools/converter/src/*.rs")
set(HM_TOOL_COMMAND "${CARGO_EXECUTABLE}" run --quiet --locked
    --manifest-path "${HM_ROOT}/tools/converter/Cargo.toml" --)
if(DEFINED ENV{HARMONIOS_TOOLS_BINARY})
    set(HM_TOOL_COMMAND "$ENV{HARMONIOS_TOOLS_BINARY}")
endif()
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
file(GLOB_RECURSE HM_METAL_SOURCES CONFIGURE_DEPENDS
    "${HM_ROOT}/external_refs/metal2vulkan/crates/*/src/*.rs"
    "${HM_ROOT}/external_refs/metal2vulkan/crates/*/Cargo.toml")
add_custom_command(OUTPUT "${HM_RUST_LIBRARY}"
    COMMAND "${CMAKE_COMMAND}" -E env "CARGO_TARGET_DIR=${HM_CARGO_DIR}"
        "${CARGO_EXECUTABLE}" build --manifest-path "${HM_ROOT}/runtime/Cargo.toml"
        --target "${HM_RUST_TARGET}" --release --lib --locked
    DEPENDS ${HM_RUST_SOURCES} ${HM_METAL_SOURCES} "${HM_ROOT}/runtime/Cargo.toml" "${HM_ROOT}/runtime/Cargo.lock"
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
    "${HM_ROOT}/native/platform/execution_probe/display.cpp"
    "${HM_ROOT}/native/platform/execution_probe/render_server.cpp"
    "${HM_ROOT}/native/platform/execution_probe/result.cpp"
    "${HM_ROOT}/native/platform/execution_probe/scene.cpp"
    "${HM_ROOT}/native/platform/execution_probe/scene_events.cpp"
    "${HM_ROOT}/native/platform/execution_probe/scene_guard.cpp"
    "${HM_ROOT}/native/platform/execution_probe/scene_render.cpp"
    "${HM_ROOT}/native/platform/execution_probe/scene_refresh.cpp"
    "${HM_ROOT}/native/platform/execution_probe/scene_runtime.cpp"
    "${HM_ROOT}/native/platform/execution_probe/signal.cpp"
    "${HM_ROOT}/native/platform/execution_probe/state.cpp"
    "${HM_ROOT}/native/platform/execution_probe/session_state.cpp"
    "${HM_ROOT}/native/platform/execution_probe/signal_router.cpp"
    "${HM_ROOT}/native/platform/execution_probe/syscall.cpp"
    "${HM_ROOT}/native/platform/execution_probe/text_editing.cpp"
    "${HM_ROOT}/native/platform/execution_probe/webkit_bridge.cpp"
    "${HM_ROOT}/native/platform/execution_probe/jsvm_bridge.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kit_bridges.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/common/kit_common.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/avcodec/avcodec_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/haptics/haptics_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/iconservices/iconservices_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/audio/audio_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/notifications/notifications_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/location/location_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/motion/motion_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/cloudkit/cloudkit_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/photos/photos_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/localauth/localauth_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/storekit/storekit_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/bluetooth/bluetooth_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/foundation/foundation_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/opengles/opengles_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/logging/logging_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/document_picker/document_picker_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/drag/drag_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/share/share_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/network/dns_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/network/urlsession_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/kits/security/security_kit.cpp"
    "${HM_ROOT}/native/platform/execution_probe/workers.cpp"
)

set(HM_NATIVE_SOURCES
    "${HM_ROOT}/harmonios/src/main/cpp/napi_init.cpp"
    ${HM_EXECUTION_PROBE_SOURCES}
    "${HM_ROOT}/native/platform/cache_image.cpp"
    "${HM_ROOT}/native/platform/code_signature.cpp"
    "${HM_ROOT}/native/platform/guest_files.cpp"
    "${HM_ROOT}/native/platform/signed_guest_view.cpp"
    "${HM_ROOT}/native/platform/guest_session_owner.cpp"
    "${HM_ROOT}/native/platform/guest_registry.cpp"
    "${HM_ROOT}/native/platform/vpm_daemons.cpp"
    "${HM_ROOT}/native/platform/vpm_simulator.cpp"
    "${HM_ROOT}/native/platform/guest_network.cpp"
    "${HM_ROOT}/native/platform/network_probe.cpp"
    "${HM_ROOT}/native/platform/objc_aot.cpp"
    "${HM_ROOT}/native/platform/data_pager.cpp"
    "${HM_ROOT}/native/platform/target_image.cpp"
    "${HM_ROOT}/native/graphics/harmony_surface.cpp"
    "${HM_ROOT}/native/graphics/frame_diagnostics.cpp"
    "${HM_ROOT}/native/graphics/ca_context_registry.cpp"
    "${HM_ROOT}/native/graphics/ca_renderer_probe.cpp")

if(HM_RUST_TARGET STREQUAL "aarch64-unknown-linux-ohos")
    set(HM_PACKED_PROBE "${CMAKE_CURRENT_BINARY_DIR}/packed_probe.S")
    add_custom_command(OUTPUT "${HM_PACKED_PROBE}"
        COMMAND ${HM_TOOL_COMMAND} pack-probe
            "${HM_ROOT}/tests/fixtures/return42.macho" "${HM_PACKED_PROBE}"
        DEPENDS ${HM_TOOL_SOURCES} "${HM_ROOT}/tests/fixtures/return42.macho" VERBATIM)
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
    # Read immutable cache inputs while Hvigor refreshes stripped intermediates.
    if(EXISTS "${HM_ROOT}/artifacts/ios27-aot/libhm_ioscache.so")
        set(HM_FULL_HSP "${HM_ROOT}/artifacts/ios27-aot/libhm_ioscache.so")
    endif()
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
        list(APPEND HM_NATIVE_SOURCES "${HM_OBJC_DIR}/objc_trampolines.S")
    endif()
    set(HM_SWIFTDATA_SUBCACHE "/Volumes/Rave24A437.D28SystemCryptex/System/Library/Caches/com.apple.dyld/dyld_shared_cache_arm64e.46")
    if(EXISTS "${HM_SWIFTDATA_SUBCACHE}")
        set(HM_OVERLAY_DIR "${CMAKE_CURRENT_BINARY_DIR}/cache-overlay")
        add_custom_command(OUTPUT "${HM_OVERLAY_DIR}/swiftdata_overlay.S" "${HM_OVERLAY_DIR}/swiftdata_overlay.bin"
            COMMAND ${HM_TOOL_COMMAND} pack-cache-overlay
                "${HM_SWIFTDATA_SUBCACHE}" "${HM_OVERLAY_DIR}"
            DEPENDS "${HM_SWIFTDATA_SUBCACHE}" ${HM_TOOL_SOURCES} VERBATIM)
        list(APPEND HM_NATIVE_SOURCES "${HM_OVERLAY_DIR}/swiftdata_overlay.S")
        set(HM_HAS_SWIFTDATA_OVERLAY_FLAG 1)
    endif()
endif()

add_library(harmonios SHARED ${HM_NATIVE_SOURCES})
# Full-resolution hash/color diagnostics run on every presented frame. Keep
# their pixel loops optimized even in debug builds, without changing the
# optimization or stack behavior of the signal/guest execution bridge.
set_source_files_properties("${HM_ROOT}/native/graphics/frame_diagnostics.cpp"
    PROPERTIES COMPILE_OPTIONS "-O2")
target_compile_definitions(harmonios PRIVATE _GNU_SOURCE HM_SIGNAL_ROUTER_PIN_MODULE=1)
# Guest dispatch spends most of its time in C++ signal routing, object-call
# shims and memory ownership checks. Optimize those paths in the debug HSP
# while retaining frame pointers and debug info for device-side traces.
if(CMAKE_BUILD_TYPE STREQUAL "Debug")
    target_compile_options(harmonios PRIVATE -O2 -fno-omit-frame-pointer)
endif()
if(DEFINED ENV{HM_CA_SNAPSHOT_CANDIDATE})
    # The input header may bundle more than one recorded specialization.
    target_compile_definitions(harmonios PRIVATE HM_CA_SNAPSHOT_CANDIDATE="$ENV{HM_CA_SNAPSHOT_CANDIDATE}")
endif()
# Publish pending presentation-modifier groups before each frame. Without it
# the switch thumb keeps the previous state's position: measured 0/10 correct
# on the clean build versus 6/7 and 4/5 with this walk. It only runs when the
# QuartzCore instruction signature matches, so other cache builds keep the
# untouched path, and it never requests framebuffer fetch.
# Set HM_CA_NO_PENDING_BITMAP=1 to build the former behaviour.
if(NOT DEFINED ENV{HM_CA_NO_PENDING_BITMAP})
    target_compile_definitions(harmonios PRIVATE HM_CA_PENDING_BITMAP_PROBE)
endif()
if(HM_RUST_TARGET STREQUAL "aarch64-unknown-linux-ohos")
    target_compile_definitions(harmonios PRIVATE HM_HAS_AOT_TARGET=1)
endif()
if(DEFINED HM_DARWIN_DIR)
    target_include_directories(harmonios PRIVATE "${HM_DARWIN_DIR}")
endif()
if(DEFINED HM_BOOTSTRAP_DIR)
    target_include_directories(harmonios PRIVATE "${HM_BOOTSTRAP_DIR}")
    target_link_options(harmonios PRIVATE "-Wl,-T,${HM_BOOTSTRAP_DIR}/packed_bootstrap.ld")
    set_property(TARGET harmonios APPEND PROPERTY LINK_DEPENDS "${HM_BOOTSTRAP_DIR}/packed_bootstrap.ld")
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
if(HM_HAS_SWIFTDATA_OVERLAY_FLAG)
    target_compile_definitions(harmonios PRIVATE HM_HAS_SWIFTDATA_OVERLAY=1)
endif()
target_include_directories(harmonios PRIVATE "${HM_ROOT}/include" "${HM_ROOT}/native/include"
    "${HM_ROOT}/native/platform" "${HM_ROOT}/native/graphics")
set(HM_CACHE_ELF "${HM_ROOT}/artifacts/ios27-aot/libhm_ioscache.so")
if(HM_RUST_TARGET STREQUAL "aarch64-unknown-linux-ohos" AND EXISTS "${HM_CACHE_ELF}")
    target_compile_definitions(harmonios PRIVATE HM_HAS_IOS_CACHE=1)
    target_link_options(harmonios PRIVATE "-L${HM_ROOT}/artifacts/ios27-aot"
        "-Wl,--no-as-needed" "-lhm_ioscache" "-Wl,--as-needed")
endif()
target_link_libraries(harmonios PRIVATE harmonios_runtime libace_napi.z.so libhilog_ndk.z.so
    native_window libnative_drawing.so dl m)
target_link_options(harmonios PRIVATE "-Wl,--exclude-libs,ALL")
