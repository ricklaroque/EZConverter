fn main() {
    println!("cargo:rerun-if-changed=assets/ezconverter.ico");
    println!("cargo:rerun-if-changed=assets/ezconverter.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/ezconverter.ico")
            .set_manifest_file("assets/ezconverter.manifest")
            .set("ProductName", "EZConverter")
            .set("FileDescription", "EZConverter")
            .set("OriginalFilename", "EZConverter.exe")
            .compile_for("EZConverter")
            .expect("compile EZConverter resources");
    }
}
