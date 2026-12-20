#include "resources/http_response.h"
#include <limits>
#include <vector>
std::optional<HttpResponseView> HttpResponseView::Decode(const OperationReply& reply) {
  RustHttpResponseView decoded{};
  if (pyv8c_http_response_view(&reply, &decoded) != 0 || decoded.reserved != 0 ||
      decoded.status > std::numeric_limits<std::uint16_t>::max()) return {};
  HttpResponseView view{};
  view.status = static_cast<std::uint16_t>(decoded.status);
  view.url = {reinterpret_cast<const char*>(decoded.url.data), decoded.url.len};
  view.body = {reinterpret_cast<const char*>(decoded.body.data), decoded.body.len};
  if (decoded.header_count > std::numeric_limits<std::size_t>::max()) return {};
  std::vector<RustHttpResponseHeaderView> headers(static_cast<std::size_t>(decoded.header_count));
  if (pyv8c_http_response_headers(&reply, headers.data(), headers.size()) != 0) return {};
  view.headers.reserve(headers.size());
  for (const auto& header : headers)
    view.headers.emplace_back(
        std::string_view(reinterpret_cast<const char*>(header.name.data), header.name.len),
        std::string_view(reinterpret_cast<const char*>(header.value.data), header.value.len));
  return view;
}
