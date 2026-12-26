//! Compiles the Objective-C helpers on macOS.

fn main() {
    println!("cargo:rerun-if-changed=src/mac_media.m");
    println!("cargo:rerun-if-changed=src/mac_pane.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    cc::Build::new().file("src/mac_media.m").file("src/mac_pane.m").flag("-fobjc-arc").flag("-Wno-deprecated-declarations").compile("neo_mac_media");
    for framework in ["AppKit", "AVFoundation", "CoreMedia", "CoreGraphics", "Foundation"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
