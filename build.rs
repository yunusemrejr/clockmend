use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("Cargo supplies CARGO_MANIFEST_DIR"),
    );
    let mut include = vec![manifest.join("core"), manifest.join("ml")];
    if let Some(extra) = std::env::var_os("DEP_PLANTBENCH_INCLUDE") {
        include.push(PathBuf::from(extra));
    }

    // The estimator (C++) is compiled before the kernel it builds on (C).
    let mut ml = cc::Build::new();
    ml.cpp(true)
        .file("ml/clockmend_ml.cpp")
        .warnings(true)
        .extra_warnings(true)
        .std("c++17");
    for dir in &include {
        ml.include(dir);
    }
    ml.compile("clockmend_ml");

    let mut core = cc::Build::new();
    core.file("core/clockmend_core.c")
        .warnings(true)
        .extra_warnings(true)
        .flag_if_supported("-std=c99");
    for dir in &include {
        core.include(dir);
    }
    core.compile("clockmend_core");

    for file in [
        "core/clockmend_core.c",
        "core/clockmend_core.h",
        "ml/clockmend_ml.cpp",
        "ml/clockmend_ml.h",
    ] {
        println!("cargo:rerun-if-changed={file}");
    }
}
