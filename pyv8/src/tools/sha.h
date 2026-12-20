#ifndef PYV8_SHA_H
#define PYV8_SHA_H

#include <cstddef>
#include <cstdint>
#include <vector>

// SHA-1 and the SHA-2 family (FIPS 180-4), for ``crypto.subtle.digest`` answered
// without the GIL (native_members.cpp).  Python's hashlib stays the reference: the
// tests compare the two on every length around each block boundary.
namespace sha {

enum class Algorithm { kSha1, kSha256, kSha384, kSha512 };

std::vector<uint8_t> digest(Algorithm algorithm, const uint8_t* data, size_t size);

}  // namespace sha

#endif
