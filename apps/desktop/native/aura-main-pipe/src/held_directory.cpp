#include "held_directory.hpp"
#include <windows.h>
#include <filesystem>
#include <iterator>
#include <memory>
#include <string>
#include <vector>

namespace aura_main_pipe {
namespace {
struct HeldDirectories {
  std::vector<HANDLE> handles;
  ~HeldDirectories() { Close(); }
  void Close() {
    for (auto it = handles.rbegin(); it != handles.rend(); ++it) CloseHandle(*it);
    handles.clear();
  }

  bool Add(const std::filesystem::path& path) {
    const auto name = path.wstring();
    const auto absolute = name.starts_with(L"\\\\")
        ? L"\\\\?\\UNC\\" + name.substr(2) : L"\\\\?\\" + name;
    const HANDLE h = CreateFileW(absolute.c_str(), FILE_TRAVERSE | FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ, nullptr, OPEN_EXISTING,
        FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS, nullptr);
    if (h == INVALID_HANDLE_VALUE) return false;
    handles.push_back(h);
    FILE_ATTRIBUTE_TAG_INFO type{};
    return GetFileInformationByHandleEx(h, FileAttributeTagInfo, &type, sizeof(type)) &&
        (type.FileAttributes & FILE_ATTRIBUTE_DIRECTORY) &&
        !(type.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT);
  }
};

napi_value Release(napi_env env, napi_callback_info info) {
  napi_value self{}, result{};
  void* ptr = nullptr;
  if (napi_get_cb_info(env, info, nullptr, nullptr, &self, nullptr) != napi_ok ||
      napi_unwrap(env, self, &ptr) != napi_ok || !ptr) {
    napi_throw_type_error(env, nullptr, "invalid directory binding");
    return nullptr;
  }
  static_cast<HeldDirectories*>(ptr)->Close();
  napi_get_undefined(env, &result);
  return result;
}

bool AddText(napi_env env, napi_value object, const char* key, const std::string& text) {
  napi_value value{};
  return napi_create_string_utf8(env, text.data(), text.size(), &value) == napi_ok &&
      napi_set_named_property(env, object, key, value) == napi_ok;
}

napi_value Open(napi_env env, const std::wstring& input) {
  if (input.starts_with(L"\\\\?\\") || input.starts_with(L"\\\\.\\") ||
      input.find(L'\0') != std::wstring::npos) return nullptr;
  const std::filesystem::path target(input);
  if (!target.is_absolute()) return nullptr;
  auto held = std::make_unique<HeldDirectories>();
  auto current = target.root_path();
  const auto tail = target.relative_path();
  held->handles.reserve(static_cast<size_t>(std::distance(tail.begin(), tail.end())) + 1);
  auto part = tail.begin();
  if (current.native().starts_with(L"\\\\")) {
    if (part == tail.end()) return nullptr;
    current /= *part++;
  }
  if (!held->Add(current)) return nullptr;
  for (; part != tail.end(); ++part) {
    if (part->empty()) continue;
    if (*part == L"." || *part == L"..") return nullptr;
    current /= *part;
    if (!held->Add(current)) return nullptr;
  }

  const HANDLE leaf = held->handles.back();
  FILE_ID_INFO id{};
  const DWORD needed = GetFinalPathNameByHandleW(leaf, nullptr, 0, VOLUME_NAME_DOS);
  if (!needed || needed > 32768 || !GetFileInformationByHandleEx(leaf, FileIdInfo, &id, sizeof(id)))
    return nullptr;
  std::wstring path(needed, L'\0');
  const DWORD length = GetFinalPathNameByHandleW(leaf, path.data(), needed, VOLUME_NAME_DOS);
  if (!length || length >= needed) return nullptr;
  static constexpr char hex[] = "0123456789abcdef";
  std::string file_id;
  for (const auto byte : id.FileId.Identifier) {
    file_id.push_back(hex[byte >> 4]);
    file_id.push_back(hex[byte & 15]);
  }

  napi_value object{}, final_path{}, close{};
  if (napi_create_object(env, &object) != napi_ok ||
      !AddText(env, object, "volume_serial_number", std::to_string(id.VolumeSerialNumber)) ||
      !AddText(env, object, "file_id", file_id) ||
      napi_create_string_utf16(env, reinterpret_cast<const char16_t*>(path.data()), length, &final_path) != napi_ok ||
      napi_set_named_property(env, object, "path", final_path) != napi_ok ||
      napi_create_function(env, "release", NAPI_AUTO_LENGTH, Release, nullptr, &close) != napi_ok ||
      napi_set_named_property(env, object, "release", close) != napi_ok ||
      napi_wrap(env, object, held.get(), [](napi_env, void* p, void*) {
        delete static_cast<HeldDirectories*>(p);
      }, nullptr, nullptr) != napi_ok) return nullptr;
  held.release();
  return object;
}
}  // namespace

napi_value HoldDirectory(napi_env env, napi_callback_info info) {
  size_t count = 1, length = 0;
  napi_value arg{};
  if (napi_get_cb_info(env, info, &count, &arg, nullptr, nullptr) == napi_ok && count == 1 &&
      napi_get_value_string_utf16(env, arg, nullptr, 0, &length) == napi_ok &&
      length > 0 && length <= 32767) {
    try {
      std::u16string text(length + 1, u'\0');
      if (napi_get_value_string_utf16(env, arg, text.data(), text.size(), &length) == napi_ok) {
        auto value = Open(env, std::wstring(reinterpret_cast<const wchar_t*>(text.data()), length));
        if (value) return value;
      }
    } catch (const std::exception&) {
      // Path conversion and allocation failures must return through the same closed boundary.
    }
  }
  napi_throw_error(env, "ERR_AURA_DIRECTORY_CHANGED", "directory identity could not be verified");
  return nullptr;
}
}  // namespace aura_main_pipe
