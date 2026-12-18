//! The window's Windows icon, details and manifest. Nothing on other systems.
fn main() {
    wmp_winres::embed(&wmp_winres::Program {
        description: "WittyMediaPlayer",
        original_filename: "wittymediaplayer.exe",
        manifest: "../../resources/windows/wittymediaplayer.manifest",
    });
}
