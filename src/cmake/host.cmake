add_library(pyv8c_engine SHARED cpp/runtime/host.cpp)
target_include_directories(pyv8c_engine PRIVATE abi)
target_link_libraries(pyv8c_engine PRIVATE pyv8c_bindings)
# The opaque profile lease is implemented directly by Rust, with no V8 entry.
target_link_options(pyv8c_engine PRIVATE /EXPORT:nr_engine_catalog_idl /EXPORT:nr_engine_profile_create /EXPORT:nr_engine_profile_destroy)
if(PYV8C_NAVIGATION)
  target_compile_definitions(pyv8c_engine PRIVATE PYV8C_NAVIGATION)
endif()
set_target_properties(pyv8c_engine PROPERTIES
  RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/sdk"
  ARCHIVE_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/sdk")
add_custom_command(TARGET pyv8c_engine POST_BUILD
  COMMAND "${CMAKE_COMMAND}" -E copy_if_different "${V8_ICU}" "$<TARGET_FILE_DIR:pyv8c_engine>/icudtl.dat"
  VERBATIM)
