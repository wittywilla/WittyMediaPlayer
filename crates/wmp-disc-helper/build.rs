//! The disc helper's Windows details and manifest.
fn main() {
    wmp_winres::embed(&wmp_winres::Program {
        description: "WittyMediaPlayer disc reader",
        original_filename: "wmp-disc-helper.exe",
        manifest: "resources/helper.manifest",
    });
}
