#pragma once
#include <cstdint>
#include <span>
#include "idl_plan.h"

namespace window_plan {
using idl_abi::Byte;
using idl_abi::Callback;
using idl_abi::Kind;
using idl_abi::CallTarget;
using idl_abi::AdapterKind;
using idl_abi::Receiver;
using idl_abi::InstallPhase;
using idl_abi::TemplatePolicy;
using idl_abi::Destination;
using idl_abi::Fixed;
using idl_abi::GlobalKey;
using idl_abi::GlobalAccessor;
using idl_abi::Interface;
using idl_abi::Member;
// Rust owns the slices until browser destruction. No V8 handles or session state.
struct BindingPlanView {
  std::span<const Interface> interfaces;
  std::span<const Member> members;
  std::span<const char> strings;
  std::span<const std::uint16_t> object_types;

  std::span<const GlobalAccessor> globals;
  std::span<const std::uint16_t> template_rows, anchors;
  explicit BindingPlanView(const idl_abi::WindowPlan&);
  std::uint16_t Index(Anchor id) const { return anchors[static_cast<unsigned>(id)]; }
};
}  // namespace window_plan
