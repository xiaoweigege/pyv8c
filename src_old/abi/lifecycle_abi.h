#pragma once
#include <cstddef>
#include "runtime_abi.h"

// Handles are scoped to a particular Runtime. All inputs are copied values;
// output storage belongs to the caller and is unchanged on failure.
struct ObjectHandle {
  std::uint64_t runtime;
  std::uint64_t id;
};
struct DocumentToken {
  ObjectHandle page;
  ObjectHandle document;
  std::uint64_t generation;
};
enum class ObjectKind : std::uint32_t { Browser = 1, Profile = 2, Page = 3, Document = 4 };
struct ObjectInfo {
  ObjectHandle object;
  ObjectHandle parent;
  std::uint64_t generation;
  std::uint64_t realm;
  std::uint32_t kind;
  std::uint32_t reserved;
};
struct LifecycleStats {
  std::uint64_t created, closed, live, browsers, profiles, pages, documents, realms;
};
static_assert(sizeof(ObjectHandle) == 16 && alignof(ObjectHandle) == 8);
static_assert(offsetof(ObjectHandle, runtime) == 0);
static_assert(offsetof(ObjectHandle, id) == 8);
static_assert(sizeof(DocumentToken) == 40 && alignof(DocumentToken) == 8);
static_assert(offsetof(DocumentToken, page) == 0);
static_assert(offsetof(DocumentToken, document) == 16 && offsetof(DocumentToken, generation) == 32);
static_assert(sizeof(ObjectInfo) == 56 && offsetof(ObjectInfo, parent) == 16);
static_assert(alignof(ObjectInfo) == 8 && offsetof(ObjectInfo, object) == 0);
static_assert(offsetof(ObjectInfo, generation) == 32 && offsetof(ObjectInfo, realm) == 40);
static_assert(offsetof(ObjectInfo, kind) == 48);
static_assert(offsetof(ObjectInfo, reserved) == 52);
static_assert(sizeof(LifecycleStats) == 64 && offsetof(LifecycleStats, realms) == 56);
static_assert(alignof(LifecycleStats) == 8);
static_assert(offsetof(LifecycleStats, created) == 0 && offsetof(LifecycleStats, closed) == 8);
static_assert(offsetof(LifecycleStats, live) == 16 && offsetof(LifecycleStats, browsers) == 24);
static_assert(offsetof(LifecycleStats, profiles) == 32 && offsetof(LifecycleStats, pages) == 40);
static_assert(offsetof(LifecycleStats, documents) == 48);
static_assert(sizeof(ObjectKind) == 4);
static_assert(static_cast<std::uint32_t>(ObjectKind::Browser) == 1);
static_assert(static_cast<std::uint32_t>(ObjectKind::Profile) == 2);
static_assert(static_cast<std::uint32_t>(ObjectKind::Page) == 3);
static_assert(static_cast<std::uint32_t>(ObjectKind::Document) == 4);
extern "C" {
std::int32_t pyv8c_browser_create(Runtime*, ObjectHandle*);
std::int32_t pyv8c_profile_create(Runtime*, ObjectHandle browser, ObjectHandle*);
std::int32_t pyv8c_page_create(Runtime*, ObjectHandle profile, ObjectHandle*);
std::int32_t pyv8c_page_document(Runtime*, ObjectHandle page, DocumentToken*);
std::int32_t pyv8c_page_replace_document(Runtime*, DocumentToken expected, DocumentToken*);
std::int32_t pyv8c_document_validate(Runtime*, DocumentToken);
std::int32_t pyv8c_document_bind_realm(Runtime*, DocumentToken, std::uint64_t realm);
std::int32_t pyv8c_document_unbind_realm(Runtime*, DocumentToken, std::uint64_t realm);
std::int32_t pyv8c_object_close(Runtime*, ObjectHandle);
std::int32_t pyv8c_object_info(Runtime*, ObjectHandle, ObjectInfo*);
std::int32_t pyv8c_lifecycle_stats(Runtime*, LifecycleStats*);
}
