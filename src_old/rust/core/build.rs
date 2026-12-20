//! Internal wire discriminants come from the ABI declarations. No bindgen dependency.
use std::{env, fs, path::PathBuf};
fn main() {
    let mut out = String::new();
    for (file, name) in [
        ("dom", "WebTag"),
        ("dom", "ResultTag"),
        ("event", "ListenerOp"),
        ("web_state", "EventField"),
        ("web_state", "FetchOp"),
        ("execution", "EngineAction"),
    ] {
        let path = format!("../../abi/{file}_abi.h");
        println!("cargo:rerun-if-changed={path}");
        let source = fs::read_to_string(&path).unwrap();
        let marker = format!("enum class {name} : std::uint32_t {{");
        let (_, tail) = source
            .split_once(&marker)
            .unwrap_or_else(|| panic!("missing {name} in {path}"));
        let (values, _) = tail.split_once('}').unwrap();
        out.push_str(&format!("command_tags!({name}:u32 {{{values}}});\n"));
    }
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("commands.rs"),
        out,
    )
    .unwrap();
}
