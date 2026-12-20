cmake_minimum_required(VERSION 3.24)
project(pyv8c_native LANGUAGES CXX)
include(CTest)

if(NOT WIN32 OR NOT MSVC)
  message(FATAL_ERROR "This bootstrap currently targets the local Windows/MSVC V8 build")
endif()
if(NOT CMAKE_BUILD_TYPE STREQUAL "Release")
  message(FATAL_ERROR "Use -DCMAKE_BUILD_TYPE=Release to match the V8 SDK CRT")
endif()

set(V8_ROOT "" CACHE PATH "Path to the V8 source checkout")
if(NOT V8_ROOT)
  message(FATAL_ERROR "Set V8_ROOT to the V8 source checkout")
endif()
set(PYV8C_SHARED_TEST_BUILD "" CACHE PATH
  "Existing BUILD_TESTING tree whose C++ support archive and generated IDL header may be reused by a production build")
if(PYV8C_SHARED_TEST_BUILD)
  get_filename_component(PYV8C_SHARED_TEST_BUILD "${PYV8C_SHARED_TEST_BUILD}" ABSOLUTE)
  if(NOT EXISTS "${PYV8C_SHARED_TEST_BUILD}/v8_host_support.lib")
    message(FATAL_ERROR "PYV8C_SHARED_TEST_BUILD has no v8_host_support.lib: ${PYV8C_SHARED_TEST_BUILD}")
  endif()
  if(NOT EXISTS "${PYV8C_SHARED_TEST_BUILD}/generated/binding_abi.h")
    message(FATAL_ERROR "PYV8C_SHARED_TEST_BUILD has no generated binding ABI header: ${PYV8C_SHARED_TEST_BUILD}")
  endif()
endif()
set(V8_OUT "${V8_ROOT}/out/pyv8-x64.release" CACHE PATH "V8 GN output directory")
set(V8_MONOLITH "${V8_OUT}/obj/v8_monolith.lib")
foreach(required_file IN ITEMS "${V8_ROOT}/include/v8.h" "${V8_MONOLITH}" "${V8_OUT}/icudtl.dat" "${V8_OUT}/args.gn")
  if(NOT EXISTS "${required_file}")
    message(FATAL_ERROR "Required V8 build input not found: ${required_file}")
  endif()
endforeach()

# Read the ABI evidence from the actual SDK rather than defaulting a layout flag.
file(READ "${V8_OUT}/obj/v8_base_without_compiler.ninja" V8_COMPILE_METADATA)
if(V8_COMPILE_METADATA MATCHES "-DV8_CPPGC_MICROTASK_QUEUE([ \r\n]|$)")
  set(V8_CPPGC_MICROTASK_QUEUE ON)
else()
  message(FATAL_ERROR "This bootstrap requires the cppgc queue ABI used by V8 15.4.68")
endif()
file(READ "${V8_OUT}/args.gn" V8_GN_ARGS)
foreach(flag IN ITEMS v8_enable_pointer_compression v8_enable_sandbox v8_use_external_startup_data)
  if(NOT V8_GN_ARGS MATCHES "${flag} = false")
    message(FATAL_ERROR "This bootstrap requires ${flag} = false; select the matching V8 SDK")
  endif()
endforeach()
# V8's monolith already contains libplatform and libbase. Temporal additionally
# needs the Rust inputs recorded by V8's own linker edge and its matching LLD.
set(CMAKE_LINKER "${V8_ROOT}/third_party/llvm-build/Release+Asserts/bin/lld-link.exe")
if(NOT EXISTS "${CMAKE_LINKER}")
  message(FATAL_ERROR "Matching V8 lld-link not found: ${CMAKE_LINKER}")
endif()
file(STRINGS "${V8_OUT}/obj/mksnapshot.ninja" V8_RLIB_LINE REGEX "^  rlibs = ")
if(NOT V8_RLIB_LINE)
  message(FATAL_ERROR "Could not read V8 Rust link inputs from obj/mksnapshot.ninja")
endif()
string(REGEX REPLACE "^  rlibs = " "" V8_RLIBS_RELATIVE "${V8_RLIB_LINE}")
separate_arguments(V8_RLIBS_RELATIVE NATIVE_COMMAND "${V8_RLIBS_RELATIVE}")
set(V8_RLIBS)
foreach(rlib IN LISTS V8_RLIBS_RELATIVE)
  get_filename_component(rlib_path "${V8_OUT}/${rlib}" ABSOLUTE)
  if(NOT EXISTS "${rlib_path}")
    message(FATAL_ERROR "V8 Rust link input not found: ${rlib_path}")
  endif()
  list(APPEND V8_RLIBS "${rlib_path}")
endforeach()
file(STRINGS "${V8_OUT}/obj/mksnapshot.ninja" V8_LIB_LINE REGEX "^  libs = ")
string(REGEX MATCH "[^ ]*clang_rt\\.builtins[^ ]*\\.lib" V8_BUILTINS_RELATIVE "${V8_LIB_LINE}")
get_filename_component(V8_BUILTINS "${V8_OUT}/${V8_BUILTINS_RELATIVE}" ABSOLUTE)
if(NOT V8_BUILTINS_RELATIVE OR NOT EXISTS "${V8_BUILTINS}")
  message(FATAL_ERROR "Could not find the compiler builtins from V8's link metadata")
endif()

find_program(CARGO_EXECUTABLE cargo REQUIRED)
set(RUST_MANIFEST "${CMAKE_CURRENT_SOURCE_DIR}/Cargo.toml")
# C++ support objects can be shared between test and production, but their
# Rust feature sets differ (`test-probes` vs. production). Keep independent
# Cargo target directories so a production build never invalidates the test
# release cache used by daily incremental verification.
set(RUST_TARGET "${CMAKE_CURRENT_BINARY_DIR}/rust")
file(GLOB IDL_REGISTRY CONFIGURE_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/src/rust/idl/registry/*.rs"
  "${CMAKE_CURRENT_SOURCE_DIR}/src/rust/idl/codegen/*.rs"
  "${CMAKE_CURRENT_SOURCE_DIR}/src/rust/core/src/dom/web_api/*.rs")
file(GLOB_RECURSE RUST_SOURCES CONFIGURE_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/src/rust/core/src/*.rs"
  "${CMAKE_CURRENT_SOURCE_DIR}/src/rust/idl/*.rs")
list(APPEND RUST_SOURCES src/rust/idl/Cargo.toml src/abi/idl_plan.h idls/default.txt
  src/rust/core/build.rs src/abi/dom_abi.h src/abi/event_abi.h src/abi/web_state_abi.h src/abi/execution_abi.h)
set(CARGO_ARCHIVE "${RUST_TARGET}/x86_64-pc-windows-msvc/release/pyv8c_core.lib")
set(RUST_LIBRARY "${CMAKE_CURRENT_BINARY_DIR}/runtime_core.lib")
find_program(LLVM_AR llvm-ar REQUIRED)
find_program(LLVM_OBJCOPY llvm-objcopy REQUIRED)
set(RUST_FEATURE_ARGS)
if(BUILD_TESTING)
  list(APPEND RUST_FEATURE_ARGS --features test-probes)
endif()
add_custom_command(
  OUTPUT "${RUST_LIBRARY}"
  COMMAND "${CMAKE_COMMAND}" -E env "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS=-Ctarget-feature=+crt-static"
    "${CARGO_EXECUTABLE}" build --locked --target x86_64-pc-windows-msvc -p pyv8c-core --release ${RUST_FEATURE_ARGS} --target-dir "${RUST_TARGET}" --manifest-path "${RUST_MANIFEST}"
  COMMAND "${CMAKE_COMMAND}" "-DINPUT=${CARGO_ARCHIVE}" "-DOUTPUT=${RUST_LIBRARY}"
    "-DAR=${LLVM_AR}" "-DOBJCOPY=${LLVM_OBJCOPY}" -P "${CMAKE_CURRENT_SOURCE_DIR}/tools/isolate_std.cmake"
  WORKING_DIRECTORY "${CMAKE_CURRENT_SOURCE_DIR}"
  DEPENDS tools/isolate_std.cmake ${RUST_SOURCES} "${RUST_MANIFEST}" "${CMAKE_CURRENT_SOURCE_DIR}/Cargo.lock" "${CMAKE_CURRENT_SOURCE_DIR}/src/rust/core/Cargo.toml"
  VERBATIM)
add_custom_target(rust_core DEPENDS "${RUST_LIBRARY}")

if(PYV8C_SHARED_TEST_BUILD)
  set(BINDING_ABI "${PYV8C_SHARED_TEST_BUILD}/generated/binding_abi.h")
else()
  set(BINDING_ABI "${CMAKE_CURRENT_BINARY_DIR}/generated/binding_abi.h")
  add_custom_command(OUTPUT "${BINDING_ABI}"
    COMMAND "${CARGO_EXECUTABLE}" run --locked --quiet --release -p pyv8c-idl --example bindings
            --target-dir "${RUST_TARGET}" --manifest-path "${RUST_MANIFEST}" -- "${BINDING_ABI}"
    WORKING_DIRECTORY "${CMAKE_CURRENT_SOURCE_DIR}"
    DEPENDS ${IDL_REGISTRY} src/rust/idl/build.rs src/rust/idl/examples/bindings.rs src/rust/idl/Cargo.toml Cargo.lock
    VERBATIM)
  add_custom_target(binding_abi DEPENDS "${BINDING_ABI}")
endif()

set(V8_HOST_LINK_LIBRARIES
  "${RUST_LIBRARY}"
  "${V8_MONOLITH}"
  ${V8_RLIBS}
  "${V8_BUILTINS}"
  Dbghelp Shlwapi Winmm Advapi32 Ntdll Ws2_32 Userenv Bcrypt Crypt32
  Secur32 Iphlpapi Netapi32 User32 Gdi32 PowrProf Setupapi Cfgmgr32
  Ole32 OleAut32 Synchronization Dnsapi Winhttp Normaliz Ncrypt RuntimeObject Legacy_stdio_definitions)
if(PYV8C_SHARED_TEST_BUILD)
  # The support archive contains C++ objects only. Rust is linked by the final
  # DLL, so this avoids compiling every Web/V8 translation unit twice.
  add_library(v8_host_support STATIC IMPORTED GLOBAL)
  set_target_properties(v8_host_support PROPERTIES
    IMPORTED_LOCATION "${PYV8C_SHARED_TEST_BUILD}/v8_host_support.lib")
  target_include_directories(v8_host_support INTERFACE
    "${PYV8C_SHARED_TEST_BUILD}/generated"
    "${CMAKE_CURRENT_SOURCE_DIR}/src/cpp"
    "${CMAKE_CURRENT_SOURCE_DIR}/src/abi"
    "${V8_ROOT}/include"
    "${V8_OUT}/gen/include")
  target_compile_definitions(v8_host_support INTERFACE NOMINMAX WIN32_LEAN_AND_MEAN V8_CPPGC_MICROTASK_QUEUE)
  target_compile_features(v8_host_support INTERFACE cxx_std_20)
  target_compile_options(v8_host_support INTERFACE /EHsc /Zi /std:c++20 /Zc:__cplusplus)
  target_link_libraries(v8_host_support INTERFACE ${V8_HOST_LINK_LIBRARIES})
else()
add_library(v8_host_support STATIC
  src/cpp/embedder/v8_platform.cpp
  src/cpp/embedder/abi_validation.cpp
  src/cpp/runtime/v8_runtime.cpp
  src/cpp/runtime/realm_registry.cpp
  src/cpp/resources/http_response.cpp
  src/cpp/resources/resource_dispatcher.cpp
  src/cpp/runtime/operations.cpp
  src/cpp/runtime/execution.cpp
  src/cpp/runtime/script_executor.cpp
  src/cpp/runtime/watchdog.cpp
  src/cpp/runtime/callback_registry.cpp
  src/cpp/runtime/completion_queue.cpp
  src/cpp/runtime/inspector.cpp
  src/cpp/idl/installer.cpp
  src/cpp/idl/plan_view.cpp
  src/cpp/idl/members.cpp
  src/cpp/idl/receiver.cpp
  src/cpp/idl/policy.cpp
  src/cpp/idl/window_context.cpp
  src/cpp/idl/window_proxy.cpp
  src/cpp/web/bindings/dispatch.cpp
  src/cpp/web/document/document_engine.cpp
  src/cpp/web/document/document_loader.cpp
  src/cpp/web/document/frame_bindings.cpp
  src/cpp/web/document/frame_navigation.cpp
  src/cpp/web/dom/document_bindings.cpp
  src/cpp/web/dom/element_bindings.cpp
  src/cpp/web/dom/mutation_observer.cpp
  src/cpp/web/dom/object_registry.cpp
  src/cpp/web/dom/property_adapter.cpp
  src/cpp/web/dom/reply.cpp
  src/cpp/web/dom/web_result.cpp
  src/cpp/web/events/event_bindings.cpp
  src/cpp/web/events/event_registry.cpp
  src/cpp/web/fetch.cpp
  src/cpp/web/realm.cpp
  src/cpp/web/timers.cpp
  src/cpp/web/web_session.cpp)
add_dependencies(v8_host_support rust_core binding_abi)
target_compile_definitions(v8_host_support PUBLIC NOMINMAX WIN32_LEAN_AND_MEAN)
target_compile_features(v8_host_support PUBLIC cxx_std_20)
if(V8_CPPGC_MICROTASK_QUEUE)
  target_compile_definitions(v8_host_support PUBLIC V8_CPPGC_MICROTASK_QUEUE)
endif()
target_include_directories(v8_host_support PUBLIC
  "${CMAKE_CURRENT_BINARY_DIR}/generated"
  "${CMAKE_CURRENT_SOURCE_DIR}/src/cpp"
  "${CMAKE_CURRENT_SOURCE_DIR}/src/abi"
  "${V8_ROOT}/include"
  "${V8_OUT}/gen/include")
target_link_libraries(v8_host_support PUBLIC ${V8_HOST_LINK_LIBRARIES})
set_property(TARGET v8_host_support PROPERTY MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")
target_compile_options(v8_host_support PUBLIC /EHsc /Zi /std:c++20 /Zc:__cplusplus)
target_link_options(v8_host_support PUBLIC /DEBUG)
endif()
add_library(pyv8c_runtime SHARED
  src/cpp/embedder/platform_service.cpp
  src/cpp/engine/session.cpp)
target_compile_definitions(pyv8c_runtime PRIVATE PYV8C_V8_HOST_EXPORTS)
target_link_libraries(pyv8c_runtime PRIVATE v8_host_support)
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS src/abi/host_abi.h)
file(STRINGS "src/abi/host_abi.h" sdk_lines REGEX "^NR_API ")
foreach(line IN LISTS sdk_lines)
  string(REGEX MATCH "nr_[a-z_]+" symbol "${line}")
  target_link_options(pyv8c_runtime PRIVATE /EXPORT:${symbol})
endforeach()
set_property(TARGET pyv8c_runtime PROPERTY MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")
add_custom_command(TARGET pyv8c_runtime POST_BUILD
  COMMAND "${CMAKE_COMMAND}" -E copy_if_different "${V8_OUT}/icudtl.dat" "$<TARGET_FILE_DIR:pyv8c_runtime>/icudtl.dat"
  VERBATIM)
if(BUILD_TESTING)
# Exercise private host queue ownership without exporting test hooks.
add_executable(host_queue_tests tests/cpp/test_host_queue.cpp $<TARGET_OBJECTS:pyv8c_runtime>)
target_compile_definitions(host_queue_tests PRIVATE PYV8C_V8_HOST_EXPORTS)
target_link_libraries(host_queue_tests PRIVATE v8_host_support)
set_property(TARGET host_queue_tests PROPERTY MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")
add_test(NAME host_queue COMMAND host_queue_tests)
set_tests_properties(host_queue PROPERTIES TIMEOUT 15)
add_executable(native_runtime
  tests/cpp/main.cpp
  tests/cpp/test_runtime.cpp
  tests/cpp/test_dom.cpp
  tests/cpp/test_environment.cpp
  tests/cpp/test_host.cpp
  tests/cpp/test_lifecycle.cpp
  tests/cpp/test_operations.cpp
  tests/cpp/test_interrupts.cpp
  tests/cpp/test_commands.cpp
  tests/cpp/test_execution.cpp
  tests/cpp/test_agents.cpp
  tests/cpp/test_rejections.cpp
  tests/cpp/test_inspector.cpp
  tests/cpp/test_http.cpp
  tests/cpp/test_websocket.cpp
  tests/cpp/test_resources.cpp
  tests/cpp/support/fake_resource_provider.cpp
  tests/cpp/test_dispatch.cpp
  tests/cpp/test_wrapper_lifetime.cpp
  tests/cpp/test_support.cpp
  tests/cpp/support/counter_session.cpp)
target_include_directories(native_runtime PRIVATE tests/cpp)
target_sources(native_runtime PRIVATE $<TARGET_OBJECTS:pyv8c_runtime>)
target_link_libraries(native_runtime PRIVATE v8_host_support)
set_property(TARGET native_runtime PROPERTY MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")
add_custom_command(TARGET native_runtime POST_BUILD
  COMMAND "${CMAKE_COMMAND}" -E copy_if_different
    "${V8_OUT}/icudtl.dat" "$<TARGET_FILE_DIR:native_runtime>/icudtl.dat"
  VERBATIM)

find_package(Python3 REQUIRED COMPONENTS Interpreter)
add_test(NAME runtime_websocket COMMAND "${Python3_EXECUTABLE}"
  "${CMAKE_CURRENT_SOURCE_DIR}/tools/network-probe/fixture.py" --websocket
  --binary "$<TARGET_FILE:native_runtime>" --output "${CMAKE_CURRENT_BINARY_DIR}/websocket-results.json")
set_tests_properties(runtime_websocket PROPERTIES TIMEOUT 75)
add_test(NAME runtime_http COMMAND "${Python3_EXECUTABLE}"
  "${CMAKE_CURRENT_SOURCE_DIR}/tools/network-probe/fixture.py" --runtime
  --binary "$<TARGET_FILE:native_runtime>" --output "${CMAKE_CURRENT_BINARY_DIR}/http-results.json")
set_tests_properties(runtime_http PROPERTIES TIMEOUT 75)
add_test(NAME embedded_v8_calls_rust COMMAND native_runtime)
set_tests_properties(embedded_v8_calls_rust PROPERTIES TIMEOUT 30)
add_test(NAME rust_boundary_tests COMMAND "${CARGO_EXECUTABLE}" test --locked -p pyv8c-core -p pyv8c-idl --release
  --target-dir "${RUST_TARGET}" --manifest-path "${RUST_MANIFEST}")
set_tests_properties(rust_boundary_tests PROPERTIES TIMEOUT 300)
add_test(NAME missing_icu_fails_cleanly COMMAND "${CMAKE_COMMAND}"
  "-DPROGRAM=$<TARGET_FILE:native_runtime>"
  "-DWORK_DIR=${CMAKE_CURRENT_BINARY_DIR}/missing-icu"
  -P "${CMAKE_CURRENT_SOURCE_DIR}/tests/missing_icu.cmake")
set_tests_properties(missing_icu_fails_cleanly PROPERTIES TIMEOUT 15)

endif()
