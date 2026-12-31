fn main() {
    #[cfg(target_os = "macos")]
    {
        // Lint never links, so CI's Clippy step skips this slow build. A real build without it fails to link.
        println!("cargo:rerun-if-env-changed=TAKEAWAY_SKIP_SWIFT");
        if std::env::var_os("TAKEAWAY_SKIP_SWIFT").is_some() {
            return;
        }
        swift_rs::SwiftLinker::new("14.2")
            .with_package("notification-swift", "./swift-lib/")
            .link();
    }

    #[cfg(not(target_os = "macos"))]
    {
        println!("cargo:warning=Swift linking is only available on macOS");
    }
}
