#include "support/web_session.h"
#include "web_state_abi.h"
#include "runtime/operation_reply.h"
#include "test_support.h"
#include <iostream>
#include <stdexcept>

namespace pyv8c::tests {
bool ExerciseWrapperFailure(V8Runtime& host) {
  const auto page = MakeTestPage(host);
  {
    WebSession session(host);
    const auto context = host.GetRealm(page.realm);
    if (!session.Install(context)) return false;
    v8::Context::Scope scope(context);
    const auto baseline = session.Stats();
    auto* runtime = host.AttachSession();
    if (!runtime) return false;
    DomReply reply{};
    // A detached foreign-Realm node remains alive through an explicit test pin.
    DomRequest request{DomOperation::CreateDocument, 0, UINT64_MAX};
    auto status = pyv8c_dom_call(runtime, &request, &reply, nullptr);
    const auto document = reply.node;
    pyv8c_dom_reply_free(&reply);
    const std::uint16_t name[] = {'d','i','v'};
    request = {DomOperation::CreateElement, document};
    request.first = {name, 3};
    status |= pyv8c_dom_call(runtime, &request, &reply, nullptr);
    const auto node = reply.node;
    pyv8c_dom_reply_free(&reply);
    request = {DomOperation::RetainObject, node};
    status |= pyv8c_dom_call(runtime, &request, &reply, nullptr);
    if (reply.node != UINT64_MAX || reply.number != static_cast<std::uint64_t>(idl_abi::Receiver::Div)) status = 1;
    pyv8c_dom_reply_free(&reply);
    bool rejected = false;
    try { WebSessionTestAccess::Wrap(session, node); }
    catch (const std::out_of_range&) { rejected = true; }
    request = {DomOperation::ReleaseObject, node};
    status |= pyv8c_dom_call(runtime, &request, &reply, nullptr);
    pyv8c_dom_reply_free(&reply);
    host.DetachSession();
    const auto after = session.Stats();
    if (status || !rejected || baseline.size() != 3 || after.size() != 3 || after[2] != baseline[2]) {
      std::cerr << "failed wrapper creation retained an extra Rust pin\n";
      return false;
    }
    auto* isolate = host.isolate();
    auto get = [&](const char* name) {
      return context->Global()->Get(context, v8::String::NewFromUtf8(isolate, name).ToLocalChecked()).ToLocalChecked();
    };
    if (!WebSessionTestAccess::Evaluate(session, context, "globalThis.kept=document.createElement('div'); 'ok'", "ok")) return false;
    auto kept = get("kept").As<v8::Object>();
    auto id = WebSessionTestAccess::Id(session, kept);
    if (!id || WebSessionTestAccess::Id(session, kept->Clone())) return false;
    auto foreign = v8::ObjectTemplate::New(isolate);
    foreign->SetInternalFieldCount(1);
    auto other = foreign->NewInstance(context).ToLocalChecked();
    other->SetAlignedPointerInInternalField(0, &session, 1);
    if (WebSessionTestAccess::Id(session, other)) return false;

    v8::Global<v8::Object> weak;
    {
      v8::HandleScope temporary(isolate);
      if (!WebSessionTestAccess::Evaluate(session, context,
          "globalThis.batch=Array.from({length:256},()=>document.createElement('div')); 'ok'", "ok")) return false;
      auto batch = get("batch").As<v8::Array>();
      weak.Reset(isolate, batch->Get(context, 0).ToLocalChecked().As<v8::Object>());
      weak.SetWeak();
      if (!WebSessionTestAccess::Evaluate(session, context, "batch=null; 'ok'", "ok")) return false;
    }
    isolate->LowMemoryNotification();
    const auto reclaimed = session.Stats();
    if (!weak.IsEmpty() || reclaimed[2] != baseline[2] + 1 || WebSessionTestAccess::Id(session, kept) != id)
      return false;
    // Only a collection, not its detached owner wrapper, crosses the first GC.
    {
      v8::HandleScope temporary(isolate);
      if (!WebSessionTestAccess::Evaluate(session, context,
          "globalThis.live=(()=>{const e=document.createElement('div');"
          "e.appendChild(document.createElement('span'));e.className='a b';globalThis.tokens=e.classList;return e.children})(); 'ok'", "ok")) return false;
    }
    isolate->LowMemoryNotification();
    if (session.Stats()[2] != baseline[2] + 3) return false;
    {
      v8::HandleScope temporary(isolate);
      if (!WebSessionTestAccess::Evaluate(session, context,
          "live[0].parentNode.children===live && tokens===live[0].parentNode.classList && tokens[1]==='b' && (live=tokens=null,true)", "true")) return false;
    }
    isolate->LowMemoryNotification();
    if (session.Stats()[2] != baseline[2] + 1) return false;
    auto& objects = WebSessionTestAccess::Objects(session);
    auto* owner = WebSessionTestAccess::RuntimeOf(session);
    auto create = [&] {
      std::uint64_t response = 0;
      if (pyv8c_response_create(owner, page.realm, 200, HostBytes::From("https://test.invalid/"),
                                 HostBytes::From("body"), &response)) return std::uint64_t{0};
      return response;
    };
    auto released = [&](std::uint64_t response) {
      ScopedOperationReply body;
      return pyv8c_response_take(owner, response, &body) == static_cast<int>(RuntimeStatus::UnknownObject);
    };
    const auto ephemeral = create();
    {
      v8::HandleScope temporary(isolate);
      auto response = objects.Wrap(ephemeral, ObjectRegistry::Kind::Native);
      if (response.IsEmpty() || objects.Wrap(ephemeral, ObjectRegistry::Kind::Native) != response ||
          objects.Unwrap(response, false) != ephemeral || objects.Unwrap(response, true)) return false;
      bool kind_rejected = false;
      try { (void)objects.Wrap(ephemeral, ObjectRegistry::Kind::Node); }
      catch (const std::logic_error&) { kind_rejected = true; }
      if (!kind_rejected) return false;
      weak.Reset(isolate, response);
      weak.SetWeak();
    }
    isolate->LowMemoryNotification();
    if (!weak.IsEmpty() || !released(ephemeral)) return false;
    const auto retained = create();
    auto response = objects.Wrap(retained, ObjectRegistry::Kind::Native);
    if (response.IsEmpty() || retained == ephemeral || !session.Close() ||
        WebSessionTestAccess::Id(session, kept) || objects.Unwrap(response, false) ||
        !released(retained) || create()) return false;
  }
  return host.CloseObject(page.browser) == 0;
}
}
