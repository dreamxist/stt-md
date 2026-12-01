fn main() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "windows" {
        windows_resources();
        return;
    }
    if target_os != "macos" {
        return;
    }

    // screencapturekit links a Swift bridge that imports Swift Concurrency.
    // The Swift Concurrency runtime ships in /usr/lib/swift on macOS 12+, but
    // the dyld lookup uses @rpath, so the binary needs LC_RPATH entries
    // pointing at the system + Xcode toolchain directories. The crate's own
    // build.rs declares these but cargo:rustc-link-arg only applies to the
    // crate that emitted it — not consumer binaries — so we have to repeat
    // them here.
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");

    if let Ok(out) = std::process::Command::new("xcode-select").arg("-p").output()
        && out.status.success()
    {
        let xcode = String::from_utf8_lossy(&out.stdout).trim().to_string();
        println!(
            "cargo:rustc-link-arg=-Wl,-rpath,{xcode}/Toolchains/XcodeDefault.xctoolchain/usr/lib/swift-5.5/macosx"
        );
        println!(
            "cargo:rustc-link-arg=-Wl,-rpath,{xcode}/Toolchains/XcodeDefault.xctoolchain/usr/lib/swift/macosx"
        );
    }
}

/// The icon Explorer, the taskbar and the Start menu show for the .exe, and
/// the version its Properties tab lists.
#[cfg(windows)]
fn windows_resources() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico")
        .set("ProductName", "stt-md")
        .set("FileDescription", "stt-md: reuniones a notas en Markdown")
        .set("LegalCopyright", "MIT");
    if let Err(e) = res.compile() {
        // Without it the app still works, with the generic icon.
        println!("cargo:warning=could not embed the Windows icon: {e}");
    }
}

/// Built for Windows from another system: no resource compiler to ask.
#[cfg(not(windows))]
fn windows_resources() {}
