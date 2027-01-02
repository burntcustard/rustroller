use std::env;

fn main() {
    let target = |key| env::var(format!("CARGO_CFG_TARGET_{key}")).unwrap_or_default();
    let (os, arch) = (target("OS"), target("ARCH"));
    let abi = if os == "linux" && target("FEATURE").split(',').any(|f| f == "crt-static") {
        "static".to_owned()
    } else {
        target("ENV")
    };

    println!("cargo::rustc-env=RUSTROLLER_TARGET={os}:{arch}:{abi}");
    println!("cargo::rerun-if-changed=build.rs");
}
