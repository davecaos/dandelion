use tauri_build::{Attributes, WindowsAttributes};

fn main() {
    // embed_migrations! does not notice new migrations by itself.
    println!("cargo:rerun-if-changed=migrations");

    let mut attributes = Attributes::new();
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        // Tauri adds the manifest only to the app, and without it the tests do not start:
        // https://github.com/tauri-apps/tauri/issues/13419
        attributes = attributes.windows_attributes(WindowsAttributes::new_without_app_manifest());
        let manifest = std::path::absolute("windows-app-manifest.xml").unwrap();
        println!("cargo:rerun-if-changed={}", manifest.display());
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", manifest.display());
    }
    tauri_build::try_build(attributes).expect("running the Tauri build script");
}
