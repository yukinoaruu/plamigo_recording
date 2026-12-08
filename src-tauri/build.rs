use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();

    if target_os == "macos" {
        let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
        let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

        let swift_src = manifest_dir.join("swift").join("sck_bridge.swift");
        let obj_file = out_dir.join("sck_bridge.o");
        let lib_file = out_dir.join("libsc_audio.a");

        println!("cargo:rerun-if-changed={}", swift_src.display());

        // Compile Swift file without async/await concurrency runtime
        let swiftc_status = Command::new("swiftc")
            .args(&[
                "-parse-as-library",
                "-O",
                "-c",
                swift_src.to_str().unwrap(),
                "-o",
                obj_file.to_str().unwrap(),
            ])
            .status()
            .expect("Failed to execute swiftc");

        if !swiftc_status.success() {
            panic!("swiftc failed to compile sck_bridge.swift");
        }

        // Create static library archive with ar
        let ar_status = Command::new("ar")
            .args(&[
                "rcs",
                lib_file.to_str().unwrap(),
                obj_file.to_str().unwrap(),
            ])
            .status()
            .expect("Failed to execute ar");

        if !ar_status.success() {
            panic!("ar failed to create libsc_audio.a");
        }

        println!("cargo:rustc-link-search=native={}", out_dir.display());
        println!("cargo:rustc-link-lib=static=sc_audio");
        println!("cargo:rustc-link-lib=framework=ScreenCaptureKit");
        println!("cargo:rustc-link-lib=framework=CoreMedia");
        println!("cargo:rustc-link-lib=framework=CoreAudio");
        println!("cargo:rustc-link-lib=framework=AVFoundation");

        // RPaths for Swift runtime
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
        println!("cargo:rustc-link-arg=-Wl,-rpath,/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib/swift/macosx");
        println!("cargo:rustc-link-arg=-Wl,-rpath,/Library/Developer/CommandLineTools/usr/lib/swift/macosx");
    }

    tauri_build::build()
}
