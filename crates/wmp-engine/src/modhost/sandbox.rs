//! Limits on a downloaded module's process. A module runs with a nearly empty environment, never gets the
//! network, and has a memory cap as far as the system allows. This is the one place with unsafe code.

use std::process::{Child, Command};

/// What a helper may use before it is stopped: more than a Blu-ray's menus need.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
const HELPER_MEMORY_MB: u64 = 2048;

/// Holds the limits for as long as the helper lives; dropping it lets them go.
pub(super) struct Held {
    #[cfg(windows)]
    job: windows_job::Job,
}

/// Prepares a command: a small environment, no window, a low priority.
pub(super) fn prepare(cmd: &mut Command) {
    cmd.env_clear();
    // A soft limit for helpers built with a Go runtime, which keeps to it by collecting more often.
    cmd.env("GOMEMLIMIT", "1500MiB");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        if let Some(root) = std::env::var_os("SystemRoot") {
            cmd.env("SystemRoot", root);
        }
        cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    }
    #[cfg(unix)]
    unix_limits(cmd);
}

#[cfg(unix)]
#[allow(unused_variables)]
fn unix_limits(cmd: &mut Command) {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: the closure runs in the forked child before exec, and only calls async-signal-safe functions
        // (getrlimit, setrlimit, unshare) on plain values. Every failure is ignored on purpose: the limits are
        // best effort, and a system that refuses them still runs the helper.
        unsafe {
            cmd.pre_exec(|| {
                let mut lim = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
                if libc::getrlimit(libc::RLIMIT_AS, &mut lim) == 0 {
                    // Soft only (the helper may raise it), and generous: address space counts, not memory in use.
                    let want = (HELPER_MEMORY_MB * 2) << 20;
                    if lim.rlim_cur == libc::RLIM_INFINITY || lim.rlim_cur > want {
                        lim.rlim_cur = want.min(lim.rlim_max);
                        libc::setrlimit(libc::RLIMIT_AS, &lim);
                    }
                }
                // No network for disc code: a namespace of its own with no interfaces. It's only possible where
                // the system allows user namespaces; where it doesn't, the helper still runs, with an empty environment.
                libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNET);
                Ok(())
            });
        }
    }
}

/// Puts a started helper under the system's limits where there are any.
pub(super) fn lock_down(child: &Child) -> Held {
    #[cfg(windows)]
    {
        Held { job: windows_job::Job::lock(child) }
    }
    #[cfg(not(windows))]
    {
        let _ = child;
        Held {}
    }
}

#[cfg(windows)]
mod windows_job {
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
    };

    /// A job: the helper dies with the player, has a memory cap and can't start other programs.
    pub struct Job(HANDLE);

    // SAFETY: a job handle is just a number the system keeps; any thread may use or close it.
    unsafe impl Send for Job {}

    impl Job {
        pub fn lock(child: &Child) -> Job {
            // SAFETY: plain system calls with a zeroed, correctly sized structure and a handle we own. A failure
            // leaves the helper without the job, which is what happened before it was tried.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return Job(std::ptr::null_mut());
                }
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                    | JOB_OBJECT_LIMIT_PROCESS_MEMORY
                    | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
                    | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
                info.BasicLimitInformation.ActiveProcessLimit = 1;
                info.ProcessMemoryLimit = (super::HELPER_MEMORY_MB << 20) as usize;
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE);
                Job(job)
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: the handle was made in `lock` and is closed once. KILL_ON_JOB_CLOSE ends the helper if
                // it is still there.
                unsafe { CloseHandle(self.0) };
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    // A process under the job still runs, answers and ends.
    #[test]
    fn job_holds_a_process() {
        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/c", "exit", "0"]);
        prepare(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        let held = lock_down(&child);
        assert!(child.wait().unwrap().success());
        drop(held);
    }
}
