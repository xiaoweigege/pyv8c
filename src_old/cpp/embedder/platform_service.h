#pragma once
#include "embedder/v8_platform.h"

[[nodiscard]] V8Platform::Lease AcquireV8Platform();
