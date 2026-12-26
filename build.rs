//! Compiles the Objective-C helpers on macOS.

fn main() {
    println!("cargo:rerun-if-changed=src/mac_media.m");
    println!("cargo:rerun-if-changed=src/mac_pane.m");
    println!("cargo:rerun-if-changed=src/mac_record.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    cc::Build::new().file("src/mac_media.m").file("src/mac_pane.m").file("src/mac_record.m").flag("-fobjc-arc").flag("-Wno-deprecated-declarations").compile("neo_mac_media");
    for framework in ["AppKit", "AVFoundation", "CoreMedia", "CoreVideo", "CoreGraphics", "Foundation"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    // Not there before macOS 12.3, where NeoCap starts all the same and
    // says it cannot record the computer's sound.
    println!("cargo:rustc-link-arg=-Wl,-weak_framework,ScreenCaptureKit");
}
