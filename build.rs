//! Builds the app again when a migration was added, as they are part of it, and builds the part
//! that is in Swift.

use std::env;
use std::error::Error;
use std::path::Path;
use std::process::Command;

const SPEECH: &str = "src/audio/macos/speech.swift";

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=migrations");
    println!("cargo:rerun-if-changed={SPEECH}");

    let out = env::var("OUT_DIR")?;
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") | Err(_) => "arm64".to_owned(),
        Ok(other) => other.to_owned(),
    };
    let library = Path::new(&out).join("libmicropop_speech.a");
    let built = Command::new("xcrun")
        .args([
            "swiftc",
            "-parse-as-library",
            "-emit-library",
            "-static",
            "-O",
        ])
        .args(["-module-name", "MicropopSpeech", "-target"])
        .arg(format!("{arch}-apple-macosx26.0"))
        .arg("-o")
        .arg(library)
        .arg(SPEECH)
        .status()
        .map_err(|error| format!("Xcode or its Command Line Tools are needed: {error}"))?;
    if !built.success() {
        return Err(format!("{SPEECH} could not be built").into());
    }

    let sdk = Command::new("xcrun").arg("--show-sdk-path").output()?;
    let sdk = String::from_utf8_lossy(&sdk.stdout).trim().to_owned();
    println!("cargo:rustc-link-search=native={out}");
    // Swift itself is part of macOS.
    println!("cargo:rustc-link-search=native={sdk}/usr/lib/swift");
    println!("cargo:rustc-link-lib=static=micropop_speech");
    Ok(())
}
