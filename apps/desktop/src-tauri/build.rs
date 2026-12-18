//! Declares the application's command set to Tauri's access-control layer.
//!
//! `commands.list` is the single source: every command named there gets an
//! `allow-<command>` permission, and a window can only invoke commands its
//! capability file (capabilities/default.json) grants. A command missing from
//! the list cannot be called from the webview at all.

fn main() {
    println!("cargo:rerun-if-changed=commands.list");
    let list = std::fs::read_to_string("commands.list").expect("commands.list is readable");
    let commands: Vec<&'static str> = list
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| &*Box::leak(l.to_string().into_boxed_str()))
        .collect();
    let commands: &'static [&'static str] = Box::leak(commands.into_boxed_slice());
    let attributes = tauri_build::Attributes::new()
        .app_manifest(tauri_build::AppManifest::new().commands(commands));
    tauri_build::try_build(attributes).expect("failed to run tauri-build");
}
