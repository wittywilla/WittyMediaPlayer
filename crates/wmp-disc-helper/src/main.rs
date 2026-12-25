//! WittyMediaPlayer's disc reader: the DVD and Blu-ray engines in a program of their own, started and held down by the
//! window (`wmp_engine::remote`), which it answers over its standard input and output. It has nothing to say to a
//! person, so started by one it ends at once.

use wmp_engine::disc::Engines;
use wmp_engine::helper::Config;

#[global_allocator]
static ALLOC: wmp_sandbox::CappedAlloc = wmp_sandbox::CappedAlloc;

fn main() -> std::process::ExitCode {
    if let Err(e) = wmp_sandbox::enter_child_sandbox() {
        eprintln!("no sandbox: {e}");
        return std::process::ExitCode::FAILURE;
    }
    wmp_engine::remote::take_window();
    wmp_engine::remote::serve(
        std::io::stdin().lock(),
        std::io::stdout(),
        Config::new(env!("CARGO_PKG_VERSION"), Engines::builtin()),
    );
    // Whatever a disc left running ends here too.
    std::process::exit(0)
}
