use std::env;
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rustc-check-cfg=cfg(has_mysofa)");
    println!("cargo:rerun-if-changed=wrapper.h");
    println!("cargo:rerun-if-env-changed=OPEN_HEADSTAGE_NO_MYSOFA");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let force_off = env::var_os("OPEN_HEADSTAGE_NO_MYSOFA").is_some();
    let has_header = target_os == "linux"
        && (Path::new("/usr/include/mysofa.h").is_file()
            || Path::new("/usr/local/include/mysofa.h").is_file());

    if force_off || !has_header {
        // Pure-Rust Apache-2.0 SADIE II ear model in `headstage-dsp` is used instead of C libmysofa.
        return;
    }

    println!("cargo:rustc-cfg=has_mysofa");
    println!("cargo:rustc-link-lib=mysofa");

    let bindings = bindgen::Builder::default()
        .header("wrapper.h")
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()))
        .allowlist_type("MYSOFA_EASY")
        .allowlist_type("MYSOFA_HRTF")
        .allowlist_type("MYSOFA_ATTRIBUTE")
        .allowlist_type("MYSOFA_LOOKUP")
        .allowlist_type("MYSOFA_NEIGHBORHOOD")
        .allowlist_function("mysofa_open")
        .allowlist_function("mysofa_close")
        .allowlist_function("mysofa_getfilter_float")
        .allowlist_function("mysofa_s2c")
        .allowlist_function("mysofa_c2s")
        .allowlist_function("mysofa_get_sampling_rate")
        .generate()
        .expect("Unable to generate libmysofa bindings");

    let out_path = PathBuf::from(env::var("OUT_DIR").unwrap());
    bindings
        .write_to_file(out_path.join("mysofa_bindings.rs"))
        .expect("Couldn't write bindings!");
}
