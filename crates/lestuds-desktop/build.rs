//! Compile the Swift calendar helper on macOS.
//!
//! `EventKit` lives only in that helper (see the M7 design). When this is not a
//! macOS build, or `swiftc` is missing or fails, the build emits a warning and no
//! path, and the app reports the calendar as unavailable. The build never fails
//! because of the helper.

use std::env;
use std::path::PathBuf;
use std::process::Command;

const SOURCE: &str = "helper/lestuds-calendar-helper.swift";
const PLIST: &str = "helper/Info.plist";
const NAME: &str = "lestuds-calendar-helper";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={SOURCE}");
    println!("cargo:rerun-if-changed={PLIST}");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let Some(out_dir) = env::var_os("OUT_DIR").map(PathBuf::from) else {
        return;
    };
    let Some(manifest_dir) = env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from) else {
        return;
    };
    let output = out_dir.join(NAME);
    let result = Command::new("swiftc")
        .arg("-O")
        .arg(manifest_dir.join(SOURCE))
        .arg("-o")
        .arg(&output)
        .arg("-Xlinker")
        .arg("-sectcreate")
        .arg("-Xlinker")
        .arg("__TEXT")
        .arg("-Xlinker")
        .arg("__info_plist")
        .arg("-Xlinker")
        .arg(manifest_dir.join(PLIST))
        .output();
    match result {
        Ok(done) if done.status.success() => {
            println!("cargo:rustc-env=LESTUDS_CALENDAR_HELPER_BUILT={}", output.display());
        }
        Ok(_) => println!("cargo:warning=swiftc could not build the calendar helper; calendar awareness will be unavailable"),
        Err(_) => println!("cargo:warning=swiftc not found; calendar awareness will be unavailable"),
    }
}
