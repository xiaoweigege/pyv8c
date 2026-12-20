#pragma once
#include "resource_abi.h"
#include <cstring>
#include <optional>
#include <string_view>
#include <utility>
#include <vector>

// Borrowed from OperationReply. Destroy views before freeing its data.
struct HttpResponseView {
  std::uint16_t status;
  std::string_view url, body;
  std::vector<std::pair<std::string_view, std::string_view>> headers;
  static std::optional<HttpResponseView> Decode(const OperationReply&);
};
