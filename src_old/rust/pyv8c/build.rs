fn main() {
    println!("cargo:rerun-if-env-changed=PYV8C_RUNTIME_SDK");
    let sdk = std::env::var("PYV8C_RUNTIME_SDK")
        .expect("Build native Host SDK first; set PYV8C_RUNTIME_SDK to its absolute directory");
    assert!(
        std::path::Path::new(&sdk)
            .join("pyv8c_runtime.lib")
            .is_file(),
        "Host import library missing"
    );
    println!("cargo:rustc-link-search=native={sdk}");
}
