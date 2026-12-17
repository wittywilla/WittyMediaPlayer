//! The Windows icon, manifest and version resource. Nothing on other systems.
fn main() {
    println!("cargo:rerun-if-changed=../../resources/WittyMediaPlayer.ico");
    println!("cargo:rerun-if-changed=../../resources/windows/wittymediaplayer.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../resources/WittyMediaPlayer.ico")
            .set_manifest_file("../../resources/windows/wittymediaplayer.manifest")
            .set("ProductName", "WittyMediaPlayer")
            .set("FileDescription", "WittyMediaPlayer")
            .set("InternalName", "WittyMediaPlayer")
            .set("OriginalFilename", "wittymediaplayer.exe")
            .set("CompanyName", "WittyWilla")
            .set("LegalCopyright", "Copyright WittyWilla and contributors");
        res.compile().expect("windows resources");
    }
}
