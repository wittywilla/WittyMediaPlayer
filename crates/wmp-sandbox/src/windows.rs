//! Windows: a Job object (memory caps, one process, killed when the job closes, no error dialogs, no
//! desktop access), and a token that cannot write user files.
//!
//! - `no_network: true`: the child runs in an AppContainer with no capabilities. That is what takes the
//!   network away (no `internetClient`), loopback included, and it also stops it writing or reading user
//!   files. The container is granted read and execute on the executable itself, nothing else.
//! - `no_network: false`: a restricted token (all privileges removed) at low integrity: it cannot write
//!   user files, but the network is open.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::time::Duration;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::*;
use windows_sys::Win32::Security::Isolation::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::Storage::FileSystem::{FILE_GENERIC_EXECUTE, FILE_GENERIC_READ};
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::*;

use crate::{Exit, Limits, words_from_stderr};

pub(crate) const NEEDS_HANDSHAKE: bool = false;

const PROC_THREAD_ATTRIBUTE_HANDLE_LIST: usize = 0x0002_0002;
const PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES: usize = 0x0002_0009;
const SE_GROUP_INTEGRITY: u32 = 0x0000_0020;
const CONTAINER_NAME: &str = "WittyMediaPlayer.DiscSandbox";

pub(crate) struct Spawned {
    pub process: Process,
    pub stdin: File,
    pub stdout: File,
    pub stderr: File,
}

/// An owned raw handle.
struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe { CloseHandle(self.0) };
        }
    }
}

pub(crate) struct Process {
    process: Handle,
    job: Option<Handle>,
    pid: u32,
    memory_bytes: u64,
    cpu_limited: bool,
}

// A process handle is usable from any thread.
unsafe impl Send for Process {}

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

fn last_error() -> io::Error {
    io::Error::last_os_error()
}

fn ok(what: &str, b: windows_sys::core::BOOL) -> io::Result<()> {
    if b == 0 {
        let e = last_error();
        Err(io::Error::new(e.kind(), format!("{what}: {e}")))
    } else {
        Ok(())
    }
}

fn quote_arg(arg: &OsStr, out: &mut Vec<u16>) {
    let units: Vec<u16> = arg.encode_wide().collect();
    let plain = !units.is_empty()
        && !units
            .iter()
            .any(|&c| c == b' ' as u16 || c == b'\t' as u16 || c == b'"' as u16);
    if plain {
        out.extend(units);
        return;
    }
    out.push(b'"' as u16);
    let mut slashes = 0usize;
    for c in units {
        if c == b'\\' as u16 {
            slashes += 1;
        } else if c == b'"' as u16 {
            out.extend(std::iter::repeat_n(b'\\' as u16, slashes * 2 + 1));
            out.push(c);
            slashes = 0;
        } else {
            out.extend(std::iter::repeat_n(b'\\' as u16, slashes));
            out.push(c);
            slashes = 0;
        }
    }
    out.extend(std::iter::repeat_n(b'\\' as u16, slashes * 2));
    out.push(b'"' as u16);
}

/// A pipe: the parent's end as a `File` (not inherited), the child's end as a raw handle (inheritable).
fn pipe(parent_reads: bool) -> io::Result<(File, Handle)> {
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: null_mut(),
        bInheritHandle: 1,
    };
    let (mut r, mut w): (HANDLE, HANDLE) = (null_mut(), null_mut());
    ok("CreatePipe", unsafe { CreatePipe(&mut r, &mut w, &sa, 0) })?;
    let (r, w) = (Handle(r), Handle(w));
    let (parent, child) = if parent_reads { (r, w) } else { (w, r) };
    ok("SetHandleInformation", unsafe {
        SetHandleInformation(parent.0, HANDLE_FLAG_INHERIT, 0)
    })?;
    let raw = parent.0;
    std::mem::forget(parent);
    Ok((
        File::from(unsafe { OwnedHandle::from_raw_handle(raw) }),
        child,
    ))
}

fn make_job(limits: &Limits) -> io::Result<Handle> {
    let job = Handle(unsafe { CreateJobObjectW(null(), null()) });
    if job.0.is_null() {
        return Err(last_error());
    }
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    let mem = usize::try_from(limits.memory_bytes).unwrap_or(usize::MAX);
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY
        | JOB_OBJECT_LIMIT_JOB_MEMORY
        | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION
        | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    info.BasicLimitInformation.ActiveProcessLimit = limits.processes.max(1);
    info.ProcessMemoryLimit = mem;
    info.JobMemoryLimit = mem;
    if let Some(s) = limits.cpu_seconds {
        info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_PROCESS_TIME;
        info.BasicLimitInformation.PerProcessUserTimeLimit =
            (s.min(i64::MAX as u64 / 10_000_000) as i64) * 10_000_000;
    }
    ok("SetInformationJobObject", unsafe {
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    })?;
    let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
        UIRestrictionsClass: JOB_OBJECT_UILIMIT_DESKTOP
            | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
            | JOB_OBJECT_UILIMIT_EXITWINDOWS
            | JOB_OBJECT_UILIMIT_GLOBALATOMS
            | JOB_OBJECT_UILIMIT_HANDLES
            | JOB_OBJECT_UILIMIT_READCLIPBOARD
            | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
            | JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
    };
    ok("SetInformationJobObject", unsafe {
        SetInformationJobObject(
            job.0,
            JobObjectBasicUIRestrictions,
            (&ui as *const JOBOBJECT_BASIC_UI_RESTRICTIONS).cast(),
            size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>() as u32,
        )
    })?;
    Ok(job)
}

/// The AppContainer's SID, creating its (empty) profile the first time.
fn container_sid() -> io::Result<PSID> {
    // Creating the profile is not safe to do from two places at once.
    static CREATING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one_at_a_time = CREATING.lock().unwrap_or_else(|e| e.into_inner());
    let mut last = 0;
    for attempt in 0..5 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(50 * attempt));
        }
        match container_sid_once() {
            Ok(sid) => return Ok(sid),
            Err(hr) => last = hr,
        }
    }
    Err(io::Error::other(format!(
        "cannot create the sandbox container (HRESULT {last:#x})"
    )))
}

fn container_sid_once() -> Result<PSID, i32> {
    let name = wide(CONTAINER_NAME);
    let text = wide("WittyMediaPlayer disc sandbox");
    let mut sid: PSID = null_mut();
    let hr = unsafe {
        CreateAppContainerProfile(
            name.as_ptr(),
            text.as_ptr(),
            text.as_ptr(),
            null(),
            0,
            &mut sid,
        )
    };
    if hr >= 0 {
        return Ok(sid);
    }
    // Already there (or made a moment ago by another process): use it.
    let again = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid) };
    if again >= 0 { Ok(sid) } else { Err(hr) }
}

/// Lets the container read and run `exe` (its own files are the only ones it may touch).
fn grant_container_read(exe: &Path, sid: PSID) -> io::Result<()> {
    let mut path = wide(std::path::absolute(exe)?);
    let mut old: *mut ACL = null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    let rc = unsafe {
        GetNamedSecurityInfoW(
            path.as_mut_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut old,
            null_mut(),
            &mut sd,
        )
    };
    if rc != 0 {
        return Err(io::Error::from_raw_os_error(rc as i32));
    }
    let ea = EXPLICIT_ACCESS_W {
        grfAccessPermissions: FILE_GENERIC_READ | FILE_GENERIC_EXECUTE,
        grfAccessMode: SET_ACCESS,
        grfInheritance: NO_INHERITANCE,
        Trustee: TRUSTEE_W {
            pMultipleTrustee: null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
            ptstrName: sid.cast(),
        },
    };
    let mut new: *mut ACL = null_mut();
    let mut rc = unsafe { SetEntriesInAclW(1, &ea, old, &mut new) };
    if rc == 0 {
        rc = unsafe {
            SetNamedSecurityInfoW(
                path.as_mut_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                new,
                null_mut(),
            )
        };
    }
    unsafe {
        LocalFree(sd);
        LocalFree(new.cast());
    }
    if rc != 0 {
        Err(io::Error::from_raw_os_error(rc as i32))
    } else {
        Ok(())
    }
}

/// Lets a program of low integrity write in `dir`.
fn allow_low_writes(dir: &Path) -> io::Result<()> {
    let mut sd: PSECURITY_DESCRIPTOR = null_mut();
    // A mandatory label of low integrity, for the folder and what is made in it.
    ok("the label", unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide("S:(ML;OICI;NW;;;LW)").as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            null_mut(),
        )
    })?;
    let (mut present, mut defaulted) = (0, 0);
    let mut sacl: *mut ACL = null_mut();
    let got = ok("the label's list", unsafe {
        GetSecurityDescriptorSacl(sd, &mut present, &mut sacl, &mut defaulted)
    });
    let mut path = wide(std::path::absolute(dir)?);
    let rc = got.map(|()| unsafe {
        SetNamedSecurityInfoW(
            path.as_mut_ptr(),
            SE_FILE_OBJECT,
            LABEL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            null(),
            sacl,
        )
    });
    unsafe { LocalFree(sd) };
    match rc? {
        0 => Ok(()),
        e => Err(io::Error::from_raw_os_error(e as i32)),
    }
}

/// This process's token with every privilege removed and its integrity lowered.
fn low_token() -> io::Result<Handle> {
    let mut own: HANDLE = null_mut();
    ok("OpenProcessToken", unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT,
            &mut own,
        )
    })?;
    let own = Handle(own);
    let mut restricted: HANDLE = null_mut();
    ok("CreateRestrictedToken", unsafe {
        CreateRestrictedToken(
            own.0,
            DISABLE_MAX_PRIVILEGE,
            0,
            null(),
            0,
            null(),
            0,
            null(),
            &mut restricted,
        )
    })?;
    let restricted = Handle(restricted);
    let mut low: PSID = null_mut();
    ok("ConvertStringSidToSidW", unsafe {
        ConvertStringSidToSidW(wide("S-1-16-4096").as_ptr(), &mut low)
    })?;
    let label = TOKEN_MANDATORY_LABEL {
        Label: SID_AND_ATTRIBUTES {
            Sid: low,
            Attributes: SE_GROUP_INTEGRITY,
        },
    };
    let size = size_of::<TOKEN_MANDATORY_LABEL>() as u32 + unsafe { GetLengthSid(low) };
    let set = ok("SetTokenInformation", unsafe {
        SetTokenInformation(
            restricted.0,
            TokenIntegrityLevel,
            (&label as *const TOKEN_MANDATORY_LABEL).cast(),
            size,
        )
    });
    unsafe { LocalFree(low.cast()) };
    set?;
    Ok(restricted)
}

pub(crate) fn spawn(exe: &Path, args: &[OsString], limits: &Limits) -> io::Result<Spawned> {
    let job = make_job(limits)?;
    for dir in &limits.writable {
        allow_low_writes(dir)?;
    }
    let (stdin_parent, stdin_child) = pipe(false)?;
    let (stdout_parent, stdout_child) = pipe(true)?;
    let (stderr_parent, stderr_child) = pipe(true)?;

    let mut cmdline: Vec<u16> = Vec::new();
    quote_arg(exe.as_os_str(), &mut cmdline);
    for a in args {
        cmdline.push(b' ' as u16);
        quote_arg(a, &mut cmdline);
    }
    cmdline.push(0);
    let app = wide(std::path::absolute(exe)?);
    let cwd = wide(
        Path::new(&std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
            .join("System32"),
    );

    // Which handles the child inherits: exactly its three standard ones.
    let mut inherit = [stdin_child.0, stdout_child.0, stderr_child.0];

    let mut sid: PSID = null_mut();
    let mut caps = SECURITY_CAPABILITIES {
        AppContainerSid: null_mut(),
        Capabilities: null_mut(),
        CapabilityCount: 0,
        Reserved: 0,
    };
    let token = if limits.no_network {
        sid = container_sid()?;
        grant_container_read(exe, sid)?;
        caps.AppContainerSid = sid;
        None
    } else {
        Some(low_token()?)
    };

    let attrs = if limits.no_network { 2 } else { 1 };
    let mut size = 0usize;
    unsafe { InitializeProcThreadAttributeList(null_mut(), attrs, 0, &mut size) };
    let mut storage = vec![0u64; size.div_ceil(8)];
    let list: LPPROC_THREAD_ATTRIBUTE_LIST = storage.as_mut_ptr().cast();
    ok("InitializeProcThreadAttributeList", unsafe {
        InitializeProcThreadAttributeList(list, attrs, 0, &mut size)
    })?;
    let built = (|| {
        ok("UpdateProcThreadAttribute", unsafe {
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                inherit.as_mut_ptr().cast(),
                size_of_val(&inherit),
                null_mut(),
                null(),
            )
        })?;
        if limits.no_network {
            ok("UpdateProcThreadAttribute", unsafe {
                UpdateProcThreadAttribute(
                    list,
                    0,
                    PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
                    (&mut caps as *mut SECURITY_CAPABILITIES).cast(),
                    size_of::<SECURITY_CAPABILITIES>(),
                    null_mut(),
                    null(),
                )
            })?;
        }
        Ok::<(), io::Error>(())
    })();

    let mut si: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
    si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    si.StartupInfo.hStdInput = stdin_child.0;
    si.StartupInfo.hStdOutput = stdout_child.0;
    si.StartupInfo.hStdError = stderr_child.0;
    si.lpAttributeList = list;
    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let flags = EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | CREATE_NO_WINDOW;
    let created = built.and_then(|()| {
        ok("CreateProcess", unsafe {
            match &token {
                None => CreateProcessW(
                    app.as_ptr(),
                    cmdline.as_mut_ptr(),
                    null(),
                    null(),
                    1,
                    flags,
                    null(),
                    cwd.as_ptr(),
                    &si.StartupInfo,
                    &mut pi,
                ),
                Some(t) => CreateProcessAsUserW(
                    t.0,
                    app.as_ptr(),
                    cmdline.as_mut_ptr(),
                    null(),
                    null(),
                    1,
                    flags,
                    null(),
                    cwd.as_ptr(),
                    &si.StartupInfo,
                    &mut pi,
                ),
            }
        })
    });
    unsafe {
        DeleteProcThreadAttributeList(list);
        if !sid.is_null() {
            FreeSid(sid);
        }
    }
    created?;
    let (process, thread) = (Handle(pi.hProcess), Handle(pi.hThread));
    // Into the job while it is still suspended, then let it run.
    let started = ok("AssignProcessToJobObject", unsafe {
        AssignProcessToJobObject(job.0, process.0)
    })
    .and_then(|()| {
        if unsafe { ResumeThread(thread.0) } == u32::MAX {
            Err(last_error())
        } else {
            Ok(())
        }
    });
    if let Err(e) = started {
        unsafe { TerminateProcess(process.0, 1) };
        return Err(e);
    }
    Ok(Spawned {
        process: Process {
            process,
            job: Some(job),
            pid: pi.dwProcessId,
            memory_bytes: limits.memory_bytes,
            cpu_limited: limits.cpu_seconds.is_some(),
        },
        stdin: stdin_parent,
        stdout: stdout_parent,
        stderr: stderr_parent,
    })
}

impl Process {
    pub fn id(&self) -> u32 {
        self.pid
    }

    pub fn wait_timeout(&self, timeout: Duration) -> Option<u32> {
        let ms = timeout.as_millis().min(u128::from(INFINITE - 1)) as u32;
        if unsafe { WaitForSingleObject(self.process.0, ms) } != WAIT_OBJECT_0 {
            return None;
        }
        let mut code = 0u32;
        unsafe { GetExitCodeProcess(self.process.0, &mut code) };
        Some(code)
    }

    pub fn kill(&self) {
        unsafe { TerminateProcess(self.process.0, 1) };
    }

    /// Closing the job ends the child (KILL_ON_JOB_CLOSE); then wait for it to be gone.
    pub fn shutdown(&mut self) {
        self.job = None;
        unsafe { WaitForSingleObject(self.process.0, 5000) };
    }

    fn peak_memory(&self) -> u64 {
        let Some(job) = &self.job else { return 0 };
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            QueryInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&mut info as *mut JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                null_mut(),
            )
        };
        if ok == 0 {
            0
        } else {
            info.PeakProcessMemoryUsed as u64
        }
    }

    fn cpu_terminated(&self) -> bool {
        let Some(job) = &self.job else { return false };
        let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { std::mem::zeroed() };
        let ok = unsafe {
            QueryInformationJobObject(
                job.0,
                JobObjectBasicAccountingInformation,
                (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                null_mut(),
            )
        };
        ok != 0 && info.TotalTerminatedProcesses > 0
    }

    pub fn classify(&self, code: u32, stderr: &str, killed: bool) -> Exit {
        if code == 0 {
            return Exit::Ok;
        }
        if killed {
            return Exit::Crashed("killed".into());
        }
        if self.cpu_limited && self.cpu_terminated() {
            return Exit::Crashed("used too much processor time".into());
        }
        // NTSTATUS failure codes (0xC...) are crashes; anything else is the program's own exit code.
        if code < 0xC000_0000 {
            return Exit::Failed(code as i32);
        }
        let near_cap = self.memory_bytes > 0 && self.peak_memory() >= self.memory_bytes / 10 * 8;
        let words = if let Some(w) = words_from_stderr(stderr) {
            w.to_string()
        } else {
            match code {
                0xC000_00FD => "stack overflow".into(),
                0xC000_0017 | 0xC000_009A | 0xC000_0018 => "out of memory".into(),
                _ if near_cap => "out of memory".into(),
                0xC000_0409 => "aborted".into(),
                0xC000_0005 => "crashed (access violation)".into(),
                0xC000_001D => "crashed (illegal instruction)".into(),
                0xC000_0094 | 0xC000_0095 | 0xC000_008E | 0xC000_0090 => {
                    "crashed (arithmetic error)".into()
                }
                _ => format!("crashed (error {code:#010x})"),
            }
        };
        Exit::Crashed(words)
    }
}

/// Nothing to wait for: only the macOS handshake reads with a timeout.
pub(crate) fn readable_within(_file: &File, _timeout: Duration) -> bool {
    true
}

pub(crate) fn enter_child_sandbox() -> io::Result<()> {
    // Confined by the parent at creation: nothing to do here.
    Ok(())
}
