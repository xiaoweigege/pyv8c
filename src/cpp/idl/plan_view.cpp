#include "idl/plan_view.h"
#include <algorithm>
#include <stdexcept>

namespace window_plan {
namespace {
template<class T>
std::span<const T> Borrow(idl_abi::Slice slice) {
  if (slice.stride != sizeof(T) || (!slice.data && slice.count) ||
      reinterpret_cast<std::uintptr_t>(slice.data) % alignof(T))
    throw std::invalid_argument("invalid IDL slice");
  return {static_cast<const T*>(slice.data), slice.count};
}
}
BindingPlanView::BindingPlanView(const idl_abi::WindowPlan& plan) {
  if (plan.version != idl_abi::kVersion || plan.size != sizeof(plan))
    throw std::invalid_argument("incompatible IDL view");
  interfaces = Borrow<Interface>(plan.interfaces);
  members = Borrow<Member>(plan.members);
  strings = Borrow<char>(plan.strings);
  object_types = Borrow<std::uint16_t>(plan.object_types);
  globals = Borrow<GlobalAccessor>(plan.globals);
  template_rows = Borrow<std::uint16_t>(plan.template_rows);
  anchors = Borrow<std::uint16_t>(plan.anchors);
  auto invalid = [&](auto index) { return index >= interfaces.size(); };
  if (strings.empty() || strings.back() || anchors.size() != static_cast<unsigned>(Anchor::Count) ||
      std::ranges::any_of(anchors, invalid) || std::ranges::any_of(object_types, invalid)) throw std::invalid_argument("invalid IDL indices");
  for (const auto& type : interfaces) {
    if (std::size_t(type.first) + type.count > members.size() ||
        type.prototype_start + type.prototype_count > type.count ||
        std::size_t(type.template_first) + type.template_count > template_rows.size() ||
        std::ranges::any_of(template_rows.subspan(type.template_first, type.template_count),
                            [&](auto index) { return index >= type.count; }))
      throw std::invalid_argument("invalid IDL installation range");
  }
}
}  // namespace window_plan
