//! Test helper for wmp-sandbox's tests: does one bad (or ordinary) thing, chosen by its first argument.
//!
//! ok | alloc <MB> [hold_ms] | abort | stack | connect <host:port> | echo | idle <ms> | spin | sleep

use std::io::{Read, Write};
use std::time::Duration;

#[global_allocator]
static ALLOC: wmp_sandbox::CappedAlloc = wmp_sandbox::CappedAlloc;

#[inline(never)]
fn recurse(n: u64, pad: &mut [u8; 4096]) -> u64 {
    pad[(n % 4096) as usize] = n as u8;
    if std::hint::black_box(n) == u64::MAX {
        return 0;
    }
    let inner = recurse(n + 1, &mut { *pad });
    std::hint::black_box(inner) + u64::from(pad[0])
}

/// This process's own processor time so far, in milliseconds.
fn own_cpu_ms() -> u64 {
    #[cfg(unix)]
    {
        let mut u: libc::rusage = unsafe { std::mem::zeroed() };
        unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
        (u.ru_utime.tv_sec as u64 + u.ru_stime.tv_sec as u64) * 1000
            + (u.ru_utime.tv_usec as u64 + u.ru_stime.tv_usec as u64) / 1000
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        let z = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut c, mut e, mut k, mut u) = (z, z, z, z);
        unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) };
        let t =
            |f: FILETIME| (u64::from(f.dwHighDateTime) << 32 | u64::from(f.dwLowDateTime)) / 10_000;
        t(k) + t(u)
    }
}

fn main() {
    if let Err(e) = wmp_sandbox::enter_child_sandbox() {
        eprintln!("sandbox: {e}");
        std::process::exit(3);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out = std::io::stdout();
    match args.first().map(String::as_str) {
        Some("ok") => {}
        Some("alloc") => {
            let mb: usize = args[1].parse().expect("MB");
            let hold: u64 = args.get(2).map_or(0, |s| s.parse().expect("hold ms"));
            // Written to, so the memory is really used, not just reserved.
            let block = vec![0xABu8; mb * 1024 * 1024];
            std::hint::black_box(&block);
            writeln!(out, "allocated {mb}").unwrap();
            out.flush().unwrap();
            std::thread::sleep(Duration::from_millis(hold));
        }
        Some("abort") => std::process::abort(),
        Some("stack") => {
            let mut pad = [0u8; 4096];
            std::process::exit(recurse(0, &mut pad) as i32);
        }
        Some("connect") => {
            let line = match std::net::TcpStream::connect(&args[1]) {
                Ok(_) => "connected".to_string(),
                Err(e) => format!("denied: {e}"),
            };
            writeln!(out, "{line}").unwrap();
        }
        Some("echo") => {
            let mut buf = [0u8; 4096];
            let mut stdin = std::io::stdin();
            while let Ok(n) = stdin.read(&mut buf) {
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n]).unwrap();
                out.flush().unwrap();
            }
        }
        Some("idle") => {
            std::thread::sleep(Duration::from_millis(args[1].parse().expect("ms")));
            writeln!(out, "cpu_ms {}", own_cpu_ms()).unwrap();
        }
        Some("spin") => loop {
            std::hint::spin_loop();
        },
        Some("sleep") => std::thread::sleep(Duration::from_secs(60)),
        other => {
            eprintln!("unknown mode {other:?}");
            std::process::exit(2);
        }
    }
}
