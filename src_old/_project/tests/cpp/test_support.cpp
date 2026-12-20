#include "test_support.h"
#include <stdexcept>

namespace pyv8c::tests {
TestPage MakeTestPage(V8Runtime& host) {
  TestPage result;
  if (host.CreateBrowser(&result.browser) != 0) throw std::runtime_error("test Browser creation failed");
  try {
    if (host.CreateProfile(result.browser, &result.profile) != 0 ||
        host.CreatePage(result.profile, &result.page) != 0 ||
        host.CurrentDocument(result.page, &result.document) != 0 ||
        !(result.realm = host.CreateRealm(result.document)))
      throw std::runtime_error("test Page/Realm creation failed");
  } catch (...) {
    host.CloseObject(result.browser);
    throw;
  }
  return result;
}
}
