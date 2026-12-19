use std::{env, path::PathBuf};
fn main() {
    println!("cargo:rerun-if-changed=native");
    if env::var("TARGET").unwrap() != "x86_64-pc-windows-msvc" {
        return;
    }
    let mut build = cc::Build::new();
    build.cpp(true).std("c++20").flag("/EHsc").flag("/utf-8");
    build.file("native/launch.cpp").compile("launch");
    for lib in ["userenv", "advapi32"] {
        println!("cargo:rustc-link-lib={lib}");
    }
    let source =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("native/worker.cpp");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    // Separate static-CRT program, embedded in shnir. Never load a third-party DLL.
    let result = build
        .get_compiler()
        .to_command()
        .current_dir(out)
        .args([
            "/nologo",
            "/std:c++20",
            "/EHsc",
            "/utf-8",
            "/O2",
            "/MT",
            "/W4",
            "/guard:cf",
        ])
        .arg(source)
        .args([
            "dbghelp.lib",
            "advapi32.lib",
            "ws2_32.lib",
            "/Fe:shnir-worker.exe",
            "/link",
            "/guard:cf",
            "/DYNAMICBASE",
            "/NXCOMPAT",
            "/INCREMENTAL:NO",
        ])
        .status()
        .unwrap();
    assert!(result.success(), "shnir-worker build failed");
}
