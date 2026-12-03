fn main() {
    println!("cargo:rerun-if-changed=icon.ico");
    println!("cargo:rerun-if-changed=app.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("icon.ico")
            .set_manifest_file("app.manifest")
            .set("ProductName", "Cursor Trail")
            .set("FileDescription", "Cursor Trail")
            .set("LegalCopyright", "Cursor Trail contributors")
            .compile()
            .expect("Failed to embed Windows icon and manifest");
    }
}
