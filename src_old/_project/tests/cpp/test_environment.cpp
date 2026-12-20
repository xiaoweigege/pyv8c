#include <cwctype>
#include <iostream>
#include <string>
#include <windows.h>
#include <tlhelp32.h>
#include "test_support.h"
namespace pyv8c::tests {
bool NoPythonModulesLoaded() {
  HANDLE snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, GetCurrentProcessId());
  if (snapshot == INVALID_HANDLE_VALUE) return false;
  MODULEENTRY32W entry{};
  entry.dwSize = sizeof(entry);
  bool ok = Module32FirstW(snapshot, &entry) != FALSE;
  if (ok) {
    do {
      std::wstring name(entry.szModule);
      for (auto& ch : name) ch = static_cast<wchar_t>(std::towlower(ch));
      if (name.find(L"python") != std::wstring::npos || name.ends_with(L".pyd")) {
        std::cerr << "unexpected Python module loaded\n";
        ok = false;
        break;
      }
    } while (Module32NextW(snapshot, &entry));
    if (ok && GetLastError() != ERROR_NO_MORE_FILES) ok = false;
  }
  CloseHandle(snapshot);
  return ok;
}

}
