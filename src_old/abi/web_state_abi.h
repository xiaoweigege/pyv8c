#pragma once
#include "host_action_abi.h"
struct SignalState;
struct OperationReply;
struct EventState;
enum class FetchOp : std::uint32_t { Signal=1, Register=2, Complete=3, Settle=4, Match=5 };
enum class FetchResult : std::uint64_t { Missing, Resolve, Reject, Abort };
enum class EventField : std::uint32_t {
  Bubbles=1, Cancelable=2, Composed=3, Trusted=4, Canceled=5, Phase=6, Prevent=7
};
extern "C" {
bool pyv8c_fetch_supported(HostBytes, std::uint32_t);
int pyv8c_fetch_state(Runtime*, FetchOp, std::uint64_t, std::uint64_t, std::uint64_t, std::uint64_t*);
SignalState* pyv8c_signal_new(std::uint64_t);
void pyv8c_signal_drop(SignalState*);
std::uint64_t pyv8c_signal_active(const SignalState*);
bool pyv8c_signal_abort(SignalState*);
int pyv8c_response_create(Runtime*, std::uint64_t realm, std::uint32_t status, HostBytes url,
                           HostBytes body, std::uint64_t* id);
int pyv8c_response_take(Runtime*, std::uint64_t id, OperationReply*);
EventState* pyv8c_event_new(bool, bool, bool, bool);
void pyv8c_event_drop(EventState*);
std::uint32_t pyv8c_event_state(EventState*, EventField);
}
