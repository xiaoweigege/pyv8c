#pragma once
#include "host_action_abi.h"
struct SignalState;
struct ResponseState;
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
ResponseState* pyv8c_response_new(std::uint32_t, HostBytes, HostBytes);
void pyv8c_response_drop(ResponseState*);
std::uint32_t pyv8c_response_status(const ResponseState*);
HostBytes pyv8c_response_url(const ResponseState*);
bool pyv8c_response_used(const ResponseState*);
bool pyv8c_response_take(ResponseState*, HostBytes*);
void pyv8c_response_release_body(ResponseState*);
EventState* pyv8c_event_new(bool, bool, bool, bool);
void pyv8c_event_drop(EventState*);
std::uint32_t pyv8c_event_state(EventState*, EventField);
}
