//! The terminal pane's demo. It hosts Ghostty's NSView, so it runs on the Mac only; elsewhere it does nothing.

#[cfg(target_os = "macos")]
#[path = "mac/demo.rs"]
mod mac;

fn main() {
    #[cfg(target_os = "macos")]
    mac::main();
    #[cfg(not(target_os = "macos"))]
    eprintln!("demo-terminal needs macOS (libghostty, AppKit)");
}
