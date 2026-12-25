// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A channel between a parent and its boxed child beside standard input and output, over which open files can be
//! handed: a local socket pair the child is born with. Messages are one short line each.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::mem;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::Path;

use crate::{Child, Limits};

/// The child's end, by number: well above the three standard ones and what the system's own start-up opens.
pub(crate) const FD: RawFd = 100;
/// Says in the child's environment that it has a channel.
pub(crate) const ENV: &str = "WMP_SANDBOX_CHANNEL";
/// The longest message.
pub const LINE: usize = 512;
/// The most files one message carries.
const FILES: usize = 3;

/// [`spawn`](crate::spawn), with a channel: the parent's end is returned.
pub fn spawn_with_channel(
    exe: &Path,
    args: &[OsString],
    limits: &Limits,
) -> io::Result<(Child, UnixStream)> {
    let (ours, theirs) = UnixStream::pair()?;
    let child = crate::spawn_passing(exe, args, limits, Some(theirs.as_raw_fd()))?;
    drop(theirs);
    Ok((child, ours))
}

/// The child's end, once: `None` in a program that was given none.
pub fn take_channel() -> Option<UnixStream> {
    static TAKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    std::env::var_os(ENV)?;
    if TAKEN.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return None;
    }
    // SAFETY: the parent put a socket at this number for this program, and it is taken once.
    let owned = unsafe { OwnedFd::from_raw_fd(FD) };
    // Nothing this program starts gets it.
    // SAFETY: a flag on a descriptor this program owns.
    if unsafe { libc::fcntl(FD, libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
        return None;
    }
    Some(UnixStream::from(owned))
}

/// A message's room for the files, aligned as the system wants it.
#[repr(C, align(8))]
struct Control([u8; 64]);

/// Sends one line, and with it up to three open files.
pub fn send(to: &UnixStream, line: &str, files: &[BorrowedFd<'_>]) -> io::Result<()> {
    if line.len() >= LINE || line.contains('\n') || files.len() > FILES {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    let mut text = line.as_bytes().to_vec();
    text.push(b'\n');
    if files.is_empty() {
        let mut to = to;
        return to.write_all(&text);
    }
    let fds: Vec<RawFd> = files.iter().map(AsRawFd::as_raw_fd).collect();
    let bytes = mem::size_of_val(fds.as_slice());
    let mut control = Control([0; 64]);
    let mut iov = libc::iovec {
        iov_base: text.as_mut_ptr().cast(),
        iov_len: text.len(),
    };
    // SAFETY: an all-zero header is a valid one; every pointer set below outlives the call, and the control buffer
    // holds more than the space asked for three descriptors.
    let sent = unsafe {
        let mut msg: libc::msghdr = mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.0.as_mut_ptr().cast();
        msg.msg_controllen = libc::CMSG_SPACE(bytes as u32) as _;
        let header = libc::CMSG_FIRSTHDR(&msg);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(bytes as u32) as _;
        std::ptr::copy_nonoverlapping(fds.as_ptr().cast::<u8>(), libc::CMSG_DATA(header), bytes);
        libc::sendmsg(to.as_raw_fd(), &msg, 0)
    };
    match usize::try_from(sent) {
        Ok(n) if n == text.len() => Ok(()),
        Ok(_) => Err(io::Error::from(io::ErrorKind::WriteZero)),
        Err(_) => Err(io::Error::last_os_error()),
    }
}

/// Receives one line and the files that came with it; `None` when the other side has gone.
pub fn receive(from: &UnixStream) -> io::Result<Option<(String, Vec<File>)>> {
    let mut line = Vec::new();
    let mut files = Vec::new();
    loop {
        let mut byte = [0u8; LINE];
        let mut control = Control([0; 64]);
        // Only what is there up to the line's end is taken, so the next message keeps its files.
        // SAFETY: the buffer is this frame's, and its length is given.
        let seen = unsafe {
            libc::recv(
                from.as_raw_fd(),
                byte.as_mut_ptr().cast(),
                byte.len(),
                libc::MSG_PEEK,
            )
        };
        let seen = match usize::try_from(seen) {
            Ok(0) => return Ok(None),
            Ok(n) => n,
            Err(_) if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(io::Error::last_os_error()),
        };
        let take = byte[..seen]
            .iter()
            .position(|b| *b == b'\n')
            .map_or(seen, |at| at + 1);
        let mut iov = libc::iovec {
            iov_base: byte.as_mut_ptr().cast(),
            iov_len: take,
        };
        // SAFETY: as in `send`; the descriptors the system reports are new ones this program owns.
        let got = unsafe {
            let mut msg: libc::msghdr = mem::zeroed();
            msg.msg_iov = &mut iov;
            msg.msg_iovlen = 1;
            msg.msg_control = control.0.as_mut_ptr().cast();
            msg.msg_controllen = control.0.len() as _;
            let got = libc::recvmsg(from.as_raw_fd(), &mut msg, 0);
            if got > 0 {
                let mut header = libc::CMSG_FIRSTHDR(&msg);
                while !header.is_null() {
                    if (*header).cmsg_level == libc::SOL_SOCKET
                        && (*header).cmsg_type == libc::SCM_RIGHTS
                    {
                        let bytes = ((*header).cmsg_len as usize)
                            .saturating_sub(libc::CMSG_LEN(0) as usize);
                        let data = libc::CMSG_DATA(header);
                        for i in 0..bytes / mem::size_of::<RawFd>() {
                            let fd = std::ptr::read_unaligned(
                                data.add(i * mem::size_of::<RawFd>()).cast::<RawFd>(),
                            );
                            libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
                            files.push(File::from_raw_fd(fd));
                        }
                    }
                    header = libc::CMSG_NXTHDR(&msg, header);
                }
            }
            got
        };
        let got = usize::try_from(got).map_err(|_| io::Error::last_os_error())?;
        if got == 0 {
            return Ok(None);
        }
        line.extend_from_slice(&byte[..got]);
        if line.len() > LINE || files.len() > FILES {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        if line.last() == Some(&b'\n') {
            line.pop();
            let text =
                String::from_utf8(line).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
            return Ok(Some((text, files)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::fd::AsFd;

    #[test]
    fn a_line_and_its_files_arrive_together() {
        let (a, b) = UnixStream::pair().unwrap();
        let (mut r, w) = io::pipe().unwrap();
        send(&a, "first", &[]).unwrap();
        send(&a, "here", &[w.as_fd()]).unwrap();
        drop(w);
        let (line, files) = receive(&b).unwrap().unwrap();
        assert_eq!((line.as_str(), files.len()), ("first", 0));
        let (line, mut files) = receive(&b).unwrap().unwrap();
        assert_eq!((line.as_str(), files.len()), ("here", 1));
        files.pop().unwrap().write_all(b"x").unwrap();
        let mut got = String::new();
        r.read_to_string(&mut got).unwrap();
        assert_eq!(got, "x", "every other end of it is closed");
        drop(a);
        assert!(receive(&b).unwrap().is_none());
        assert!(send(&b, &"y".repeat(LINE), &[]).is_err());
    }
}
