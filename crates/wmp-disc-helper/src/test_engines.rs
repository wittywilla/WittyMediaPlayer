//! The disc helper with engines that do what the disc's name says, for `tests/helper.rs`. Never shipped.

use std::sync::Arc;
use std::time::Duration;

use wmp_engine::disc::fake::FakeDisc;
use wmp_engine::disc::{
    DiscEngine, DiscError, DiscFs, DiscSession, Engines, Kind, ModuleInfo, Prefs,
};
use wmp_engine::helper::Config;

#[global_allocator]
static ALLOC: wmp_sandbox::CappedAlloc = wmp_sandbox::CappedAlloc;

struct Hostile(Arc<dyn DiscEngine>);

#[allow(unconditional_recursion)]
fn deeper(n: u64) -> u64 {
    let block = std::hint::black_box([n; 512]);
    deeper(n + 1) + block[3]
}

impl DiscEngine for Hostile {
    fn kind(&self) -> Kind {
        self.0.kind()
    }
    fn module(&self) -> ModuleInfo {
        self.0.module()
    }
    fn open(
        &self,
        fs: Box<dyn DiscFs>,
        drive: bool,
        prefs: Prefs,
    ) -> Result<Box<dyn DiscSession>, DiscError> {
        match fs.label() {
            "abort" => std::process::abort(),
            "overflow" => {
                std::hint::black_box(deeper(1));
            }
            "memory" => {
                let mut kept = Vec::new();
                loop {
                    kept.push(std::hint::black_box(vec![1u8; 64 << 20]));
                }
            }
            "panic" => panic!("a bad sector table"),
            "slow" => std::thread::sleep(Duration::from_secs(60)),
            "later" => {
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_millis(300));
                    std::process::abort();
                });
            }
            "write" => {
                // In the viewer's own folder, where a program held down on Windows may not write.
                let home = std::env::var_os("USERPROFILE");
                let wrote = home.is_some_and(|h| {
                    let p = std::path::Path::new(&h).join("wmp-left-behind");
                    let wrote = std::fs::write(&p, b"x").is_ok();
                    let _ = std::fs::remove_file(p);
                    wrote
                });
                if cfg!(windows) && wrote {
                    std::process::abort();
                }
            }
            "network" => {
                let open = std::net::TcpListener::bind("127.0.0.1:0").is_ok();
                if cfg!(unix) && open {
                    std::process::abort();
                }
            }
            _ => {}
        }
        self.0.open(fs, drive, prefs)
    }
    fn check_protected(&self, fs: Box<dyn DiscFs>, drive: bool) -> Result<(), DiscError> {
        if fs.label() == "abort-check" {
            std::process::abort();
        }
        self.0.check_protected(fs, drive)
    }
}

fn main() -> std::process::ExitCode {
    if let Err(e) = wmp_sandbox::enter_child_sandbox() {
        eprintln!("no sandbox: {e}");
        return std::process::ExitCode::FAILURE;
    }
    let engines = Engines::new().with(Arc::new(Hostile(
        FakeDisc::dvd().title(1, 60.0, 4).main(1).engine(),
    )));
    wmp_engine::remote::serve(
        std::io::stdin().lock(),
        std::io::stdout(),
        Config::new("test", engines),
    );
    std::process::exit(0)
}
