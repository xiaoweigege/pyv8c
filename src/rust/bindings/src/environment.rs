//! Resolve only Profile-owned properties, never IDL visibility.
use pyv8c_web::environment::Environment;
use serde_json::Value;

pub fn supports(interface: &str, key: &str) -> bool {
    Environment::supports(
        if interface == "WorkerNavigator" {
            "Navigator"
        } else {
            interface
        },
        key,
    )
}

pub fn value(env: &Environment, interface: &str, key: &str) -> Option<Value> {
    env.value(
        if interface == "WorkerNavigator" {
            "Navigator"
        } else {
            interface
        },
        key,
    )
    .cloned()
}
