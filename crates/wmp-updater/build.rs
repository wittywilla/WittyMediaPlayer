//! The updater's Windows details and manifest. The manifest matters: Windows takes a program with
//! "update" in its name for an installer and asks for an administrator unless it says `asInvoker`.
fn main() {
    wmp_winres::embed(&wmp_winres::Program {
        description: "WittyMediaPlayer updater",
        original_filename: "wittymediaplayer-updater.exe",
        manifest: "resources/updater.manifest",
    });
}
