use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=PYV8C_RUNTIME_SDK");
    if let Some(sdk) = env::var_os("PYV8C_RUNTIME_SDK") {
        println!(
            "cargo:rustc-link-search=native={}",
            PathBuf::from(sdk).display()
        );
    }
    let abi = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../abi");
    let host = abi.join("host_abi.h");
    let runtime = abi.join("runtime_abi.h");
    println!("cargo:rerun-if-changed={}", host.display());
    println!("cargo:rerun-if-changed={}", runtime.display());
    let host = fs::read_to_string(host).expect("read Host ABI header");
    // Match declarations independently of indentation, line breaks and comments.
    fn compact(header: &str) -> String {
        header
            .lines()
            .flat_map(|line| line.split("//").next().unwrap().chars())
            .filter(|c| !c.is_whitespace())
            .collect()
    }
    let host = compact(&host);
    let version = host
        .split_once("kHostAbiVersion=")
        .and_then(|(_, s)| s.split_once(';'))
        .expect("missing Host ABI version")
        .0
        .parse::<u32>()
        .expect("invalid Host ABI version");
    let runtime = compact(&fs::read_to_string(runtime).expect("read Runtime ABI header"));
    let body = runtime
        .split_once("enumclassRuntimeStatus:std::int32_t{")
        .and_then(|(_, s)| s.split_once('}'))
        .expect("missing RuntimeStatus")
        .0;
    let mut generated = format!(
        "pub const HOST_ABI_VERSION: u32 = {version};\n#[repr(i32)]\n#[derive(Clone, Copy, Debug, PartialEq, Eq)]\npub enum Status {{\n"
    );
    for line in body.split(',').filter(|line| !line.is_empty()) {
        let (name, value) = line
            .split_once('=')
            .expect("RuntimeStatus member must have an explicit value");
        let value: i32 = value.parse().expect("RuntimeStatus value must be i32");
        generated.push_str(&format!("    {name} = {value},\n"));
    }
    generated.push_str("}\n");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("protocol.rs"),
        generated,
    )
    .expect("write Host protocol bindings");
}
