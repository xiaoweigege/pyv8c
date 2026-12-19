#pragma once

#include <cstddef>
#include <cstdint>

#include "runtime_abi.h"

inline constexpr std::uint32_t kDomAbiVersion = 16;
static_assert(kDomAbiVersion == 16);

// RetainObject returns the creation Realm and generated IDL receiver brand.
enum class DomOperation : std::uint32_t {
  CreateDocument = 1,
  CreateElement = 2,
  RetainObject = 3,
  ReleaseObject = 4,
  ReadNodeProperty = 5,
  ReadNodeName = 6,
  ReadAttribute = 7,
  SetAttribute = 8,
  RemoveAttribute = 9,
  AppendChild = 10,
  RemoveChild = 11,
  AdoptNode = 12,
  QuerySelector = 13,
  ReadDomStats = 14,
  DisconnectObserver = 16,
  TakeObserverRecords = 17,
  CollectGarbage = 18,
  TextContent = 21,
  ReadyState = 24,
  DocumentUrl = 25,
  SetScriptText = 26,
  ScriptAsync = 27,
  SetScriptAsync = 28,
  ScriptSrc = 29,
  CurrentScript = 30,
  DetachNode = 31,
  DeliverObservers = 34,
};

enum class DomNodeProperty : std::uint64_t {
  NodeType = 0,
  OwnerDocument = 1,
  Parent = 2,
  FirstChild = 3,
  LastChild = 4,
  NextSibling = 5,
  PreviousSibling = 6,
  Realm = 7,
  IsConnected = 8,
  FirstElementChild = 9,
  Body = 10,
  Head = 11,
};

// first/second are borrowed UTF-16 views, valid only during dom_call.
// number is an operation-specific flag/enum value documented by the operation.
struct DomText {
  const std::uint16_t* data;
  std::size_t len;
};

// Arguments are borrowed for one synchronous call. Unused payloads are zero.
enum class WebTag : std::uint32_t { Missing=0, Null=1, String=2, Boolean=3, Node=4, UnsignedLong=5 };
struct WebArgument {
  WebTag tag;
  std::uint64_t scalar;
  DomText text;
};
static_assert(sizeof(WebArgument) == 32 && alignof(WebArgument) == 8);
static_assert(offsetof(WebArgument, scalar) == 8 && offsetof(WebArgument, text) == 16);

// Borrowed preorder stream. Arrays contain count values; objects contain
// count (string key, value) pairs. No pointer outlives the result callback.
enum class ResultTag : std::uint32_t {
  Undefined=0, Null=1, Boolean=2, Number=3, String=4, Node=5, Array=6, Object=7, Native=8
};
struct WebItem {
  ResultTag tag;
  std::uint32_t count;
  std::uint64_t bits;
  const std::uint16_t* text;
};
static_assert(sizeof(WebItem) == 24 && alignof(WebItem) == 8);
static_assert(offsetof(WebItem, count)==4 && offsetof(WebItem, bits)==8 && offsetof(WebItem, text)==16);
using WebReturn = std::int32_t (*)(void*, const WebItem*, std::size_t);

struct DomRequest {
  DomOperation op;
  std::uint64_t target;
  std::uint64_t related;
  std::uint64_t number;
  DomText first;
  DomText second;
};

// Each non-null buffer belongs to this DLL and must be released exactly once
// with pyv8c_dom_reply_free. Node IDs returned in ids may carry explicit pins.
struct DomReply {
  std::uint64_t node;
  std::uint64_t number;
  std::uint16_t* text;
  std::size_t text_len;
  std::uint64_t* ids;
  std::size_t ids_len;
};

struct DomAbiInfo {
  std::uint32_t version;
  std::uint32_t request_size;
  std::uint32_t reply_size;
  std::uint32_t text_size;
};

extern "C" {
std::int32_t pyv8c_dom_observe(Runtime*, std::uint64_t observer, std::uint64_t target,
                                std::uint64_t flags, std::uint64_t owner, std::uint64_t callback_realm,
                                const DomText* filter, std::size_t count);
std::uint32_t pyv8c_dom_abi_version();
std::int32_t pyv8c_dom_abi_info(DomAbiInfo*);
struct WebHost;
std::int32_t pyv8c_dom_call(Runtime*, const DomRequest*, DomReply*, const WebHost*);
const char* pyv8c_dom_error_name(std::int32_t);
std::int32_t pyv8c_web_call(Runtime*, std::uint64_t target, std::uint32_t operation,
                             const WebArgument*, std::size_t count, void*, WebReturn, const WebHost*);
void pyv8c_dom_reply_free(DomReply*);
}

static_assert(sizeof(DomOperation) == sizeof(std::uint32_t));
static_assert(sizeof(DomNodeProperty) == sizeof(std::uint64_t));
#define PYV8C_ASSERT_DOM_OP(name, value) \
  static_assert(static_cast<std::uint32_t>(DomOperation::name) == value)
PYV8C_ASSERT_DOM_OP(CreateDocument, 1);
PYV8C_ASSERT_DOM_OP(CreateElement, 2);
PYV8C_ASSERT_DOM_OP(RetainObject, 3);
PYV8C_ASSERT_DOM_OP(ReleaseObject, 4);
PYV8C_ASSERT_DOM_OP(ReadNodeProperty, 5);
PYV8C_ASSERT_DOM_OP(ReadNodeName, 6);
PYV8C_ASSERT_DOM_OP(ReadAttribute, 7);
PYV8C_ASSERT_DOM_OP(SetAttribute, 8);
PYV8C_ASSERT_DOM_OP(RemoveAttribute, 9);
PYV8C_ASSERT_DOM_OP(AppendChild, 10);
PYV8C_ASSERT_DOM_OP(RemoveChild, 11);
PYV8C_ASSERT_DOM_OP(AdoptNode, 12);
PYV8C_ASSERT_DOM_OP(QuerySelector, 13);
PYV8C_ASSERT_DOM_OP(ReadDomStats, 14);
PYV8C_ASSERT_DOM_OP(DisconnectObserver, 16);
PYV8C_ASSERT_DOM_OP(TakeObserverRecords, 17);
PYV8C_ASSERT_DOM_OP(CollectGarbage, 18);
PYV8C_ASSERT_DOM_OP(TextContent, 21);
PYV8C_ASSERT_DOM_OP(DocumentUrl, 25);
PYV8C_ASSERT_DOM_OP(SetScriptText, 26);
PYV8C_ASSERT_DOM_OP(ScriptAsync, 27);
PYV8C_ASSERT_DOM_OP(SetScriptAsync, 28);
PYV8C_ASSERT_DOM_OP(ScriptSrc, 29);
PYV8C_ASSERT_DOM_OP(CurrentScript, 30);
PYV8C_ASSERT_DOM_OP(DetachNode, 31);
PYV8C_ASSERT_DOM_OP(ReadyState, 24);
PYV8C_ASSERT_DOM_OP(DeliverObservers, 34);
#undef PYV8C_ASSERT_DOM_OP
#define PYV8C_ASSERT_NODE_PROPERTY(name, value) \
  static_assert(static_cast<std::uint64_t>(DomNodeProperty::name) == value)
PYV8C_ASSERT_NODE_PROPERTY(NodeType, 0);
PYV8C_ASSERT_NODE_PROPERTY(OwnerDocument, 1);
PYV8C_ASSERT_NODE_PROPERTY(Parent, 2);
PYV8C_ASSERT_NODE_PROPERTY(FirstChild, 3);
PYV8C_ASSERT_NODE_PROPERTY(LastChild, 4);
PYV8C_ASSERT_NODE_PROPERTY(NextSibling, 5);
PYV8C_ASSERT_NODE_PROPERTY(PreviousSibling, 6);
PYV8C_ASSERT_NODE_PROPERTY(Realm, 7);
PYV8C_ASSERT_NODE_PROPERTY(IsConnected, 8);
PYV8C_ASSERT_NODE_PROPERTY(FirstElementChild, 9);
PYV8C_ASSERT_NODE_PROPERTY(Body, 10);
PYV8C_ASSERT_NODE_PROPERTY(Head, 11);
#undef PYV8C_ASSERT_NODE_PROPERTY
static_assert(sizeof(DomText) == (sizeof(void*) == 8 ? 16 : 8));
static_assert(alignof(DomText) == alignof(void*) && offsetof(DomText, data) == 0 &&
              offsetof(DomText, len) == sizeof(void*));
static_assert(offsetof(DomRequest, op) == 0);
static_assert(offsetof(DomRequest, target) == 8);
static_assert(offsetof(DomRequest, first) == 32);
static_assert(offsetof(DomRequest, second) == 32 + sizeof(DomText));
static_assert(offsetof(DomReply, node) == 0);
static_assert(offsetof(DomReply, text) == 16);
static_assert(offsetof(DomReply, ids) == 16 + sizeof(void*) + sizeof(std::size_t));
static_assert(sizeof(DomRequest) == 64);
static_assert(sizeof(DomReply) == 48);
static_assert(sizeof(DomAbiInfo) == 16);
