fn main() {
    println!("cargo:rerun-if-env-changed=PYV8C_RUNTIME_SDK");
    let sdk = std::env::var("PYV8C_RUNTIME_SDK").expect("Set PYV8C_RUNTIME_SDK to the native SDK");
    let import = std::path::Path::new(&sdk).join("pyv8c_engine.lib");
    println!("cargo:rerun-if-changed={}", import.display());
    println!("cargo:rustc-link-search=native={sdk}");
    println!("cargo:rustc-link-lib=dylib=pyv8c_engine");
}
