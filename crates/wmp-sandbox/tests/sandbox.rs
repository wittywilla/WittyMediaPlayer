//! Runs the test child under every limit and checks what the parent sees. The parent must survive all of it.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::time::{Duration, Instant};

use wmp_sandbox::{Exit, Limits, spawn};

const CHILD: &str = env!("CARGO_BIN_EXE_sandbox-test-child");
const MB: u64 = 1024 * 1024;
const WAIT: Duration = Duration::from_secs(60);

fn limits(no_network: bool) -> Limits {
    Limits {
        memory_bytes: 256 * MB,
        no_network,
        cpu_seconds: None,
        processes: 1,
        writable: Vec::new(),
    }
}

fn args(a: &[&str]) -> Vec<OsString> {
    a.iter().map(OsString::from).collect()
}

/// Runs the child to the end; its exit and everything it wrote to stdout.
fn run(a: &[&str], l: &Limits) -> (Exit, String) {
    let mut child = spawn(Path::new(CHILD), &args(a), l).expect("spawn");
    let exit = child.wait_timeout(WAIT).expect("child finished");
    let mut out = String::new();
    child
        .stdout()
        .read_to_string(&mut out)
        .expect("read stdout");
    (exit, out)
}

fn crashed(words: &str) -> Exit {
    Exit::Crashed(words.to_string())
}

fn gone(pid: u32) -> bool {
    #[cfg(unix)]
    {
        unsafe { libc::kill(pid as i32, 0) != 0 }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
        };
        let h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        h.is_null() || unsafe { WaitForSingleObject(h, 0) } == WAIT_OBJECT_0
    }
}

#[test]
fn ordinary_exit() {
    assert_eq!(run(&["ok"], &limits(true)).0, Exit::Ok);
    assert_eq!(run(&["no-such-mode"], &limits(true)).0, Exit::Failed(2));
}

#[test]
fn abort_is_named() {
    assert_eq!(run(&["abort"], &limits(true)).0, crashed("aborted"));
}

#[test]
fn stack_overflow_is_named() {
    assert_eq!(run(&["stack"], &limits(true)).0, crashed("stack overflow"));
}

#[test]
fn memory_below_the_cap_works() {
    let (exit, out) = run(&["alloc", "32"], &limits(true));
    assert_eq!(exit, Exit::Ok);
    assert!(out.contains("allocated 32"), "{out}");
}

#[test]
fn memory_above_the_cap_fails() {
    let (exit, out) = run(&["alloc", "600", "1500"], &limits(true));
    assert_eq!(exit, crashed("out of memory"));
    assert!(!out.contains("allocated"), "{out}");
}

#[test]
fn network_is_refused_when_asked() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let (exit, out) = run(&["connect", &addr], &limits(true));
    assert_eq!(exit, Exit::Ok);
    assert!(out.starts_with("denied"), "{out}");
    assert!(
        listener.accept().is_err(),
        "the sandboxed child reached the listener"
    );
}

#[test]
fn network_works_when_not_taken_away() {
    // The control for the test above: the listener really is reachable.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let (exit, out) = run(&["connect", &addr], &limits(false));
    assert_eq!(exit, Exit::Ok);
    assert!(out.starts_with("connected"), "{out}");
}

#[test]
fn echo_through_the_pipes() {
    let mut child = spawn(Path::new(CHILD), &args(&["echo"]), &limits(true)).unwrap();
    let msg = b"hello from the player window\n";
    child.stdin().write_all(msg).unwrap();
    child.stdin().flush().unwrap();
    let mut back = vec![0u8; msg.len()];
    child.stdout().read_exact(&mut back).unwrap();
    assert_eq!(back, msg);
    child.close_stdin();
    assert_eq!(child.wait_timeout(WAIT), Some(Exit::Ok));
}

#[test]
fn kill_ends_a_running_child() {
    let mut child = spawn(Path::new(CHILD), &args(&["sleep"]), &limits(true)).unwrap();
    assert_eq!(child.wait_timeout(Duration::from_millis(100)), None);
    child.kill();
    assert_eq!(child.wait_timeout(WAIT), Some(crashed("killed")));
}

#[test]
fn dropping_the_handle_ends_the_child() {
    let child = spawn(Path::new(CHILD), &args(&["sleep"]), &limits(true)).unwrap();
    let pid = child.id();
    assert!(!gone(pid));
    drop(child);
    let until = Instant::now() + Duration::from_secs(10);
    while !gone(pid) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(gone(pid), "the child outlived its handle");
}

#[test]
fn an_idle_child_uses_no_processor_time() {
    let (exit, out) = run(&["idle", "600"], &limits(true));
    assert_eq!(exit, Exit::Ok);
    let ms: u64 = out
        .trim()
        .strip_prefix("cpu_ms ")
        .expect(&out)
        .parse()
        .unwrap();
    assert!(ms < 150, "idle child used {ms} ms of processor time");
}

#[test]
fn processor_time_cap_ends_a_spinning_child() {
    let l = Limits {
        cpu_seconds: Some(1),
        processes: 1,
        writable: Vec::new(),
        ..limits(true)
    };
    let started = Instant::now();
    let (exit, _) = run(&["spin"], &l);
    assert_eq!(exit, crashed("used too much processor time"));
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn a_missing_program_is_an_error_not_a_crash() {
    assert!(spawn(Path::new("/no/such/program-wmp"), &[], &limits(true)).is_err());
}
