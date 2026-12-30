fn main() {
    // embed_migrations! does not notice new migrations by itself.
    println!("cargo:rerun-if-changed=migrations");
    tauri_build::build()
}
