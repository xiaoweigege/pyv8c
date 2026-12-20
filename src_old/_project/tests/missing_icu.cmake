# Run the complete executable without its ICU file. Initialization must fail
# explicitly before creating a platform or Isolate, rather than crashing.
file(MAKE_DIRECTORY "${WORK_DIR}")
file(COPY "${PROGRAM}" DESTINATION "${WORK_DIR}")
get_filename_component(program_name "${PROGRAM}" NAME)
execute_process(COMMAND "${WORK_DIR}/${program_name}"
  WORKING_DIRECTORY "${WORK_DIR}" TIMEOUT 10
  RESULT_VARIABLE result OUTPUT_VARIABLE output ERROR_VARIABLE error)
if(NOT "${result}" STREQUAL "7" OR NOT error MATCHES "ICU initialization failed")
  message(FATAL_ERROR "Expected ICU failure status 7; got ${result}: ${output} ${error}")
endif()
