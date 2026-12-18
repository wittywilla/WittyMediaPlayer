//! Reading a physical audio CD by sector on Windows, as any CD player would.

use std::fs::File;
use std::os::windows::io::AsRawHandle;

use windows_sys::Win32::System::IO::DeviceIoControl;

use super::toc::parse_toc;
use super::{CdError, CdSource, Info, ReadResult, SECTOR_BYTES};
use crate::drives::windows::{open_device, quietly};

const IOCTL_CDROM_READ_TOC: u32 = 0x0002_4000;
const IOCTL_CDROM_RAW_READ: u32 = 0x0002_403E;
/// CDDA in RAW_READ_INFO.
const TRACK_MODE_CDDA: u32 = 2;
/// What drives reliably take in one request.
const MAX_RAW_SECTORS: usize = 27;
const ERROR_NOT_READY: i32 = 21;
const ERROR_NO_MEDIA_IN_DRIVE: i32 = 1112;

struct DriveSource {
    f: File,
    info: Info,
}

pub(super) fn open_drive(root: &str) -> Result<Box<dyn CdSource>, CdError> {
    quietly();
    let f = open_device(root)
        .map_err(|e| CdError::Other(format!("Windows didn't allow reading this drive: {e}")))?;
    let mut info = read_toc(&f)?;
    info.path = format!("{}:\\", root[..1].to_ascii_uppercase());
    Ok(Box::new(DriveSource { f, info }))
}

fn gone(e: &std::io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(ERROR_NOT_READY | ERROR_NO_MEDIA_IN_DRIVE)
    )
}

/// Asks the drive for the table of contents: 4 bytes of header, then 8 per track.
fn read_toc(f: &File) -> Result<Info, CdError> {
    let mut buf = vec![0u8; 804];
    let mut got = 0u32;
    // SAFETY: the handle is open for the call; `buf` is writable for its length; `got` is writable.
    let ok = unsafe {
        DeviceIoControl(
            f.as_raw_handle(),
            IOCTL_CDROM_READ_TOC,
            std::ptr::null(),
            0,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
            &mut got,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(if gone(&std::io::Error::last_os_error()) {
            CdError::DiscGone
        } else {
            CdError::NoRead
        });
    }
    parse_toc(&buf[..got as usize])
}

impl CdSource for DriveSource {
    fn info(&self) -> &Info {
        &self.info
    }

    fn exact(&self) -> bool {
        false
    }

    /// Reads raw audio. Sectors before the disc's first or past its last can't be asked for, and offset correction
    /// can reach for them, so those are silence.
    fn read_sectors(&mut self, mut lba: i64, p: &mut [u8]) -> ReadResult {
        let end = self.info.tracks.iter().map(|t| t.end).max().unwrap_or(0);
        let mut done = 0;
        while done < p.len() {
            if lba < 0 || lba >= end {
                let n = (p.len() - done).min(SECTOR_BYTES);
                p[done..done + n].fill(0);
                done += n;
                lba += 1;
                continue;
            }
            let count = ((p.len() - done) / SECTOR_BYTES)
                .min(MAX_RAW_SECTORS)
                .min((end - lba) as usize);
            if count == 0 {
                break;
            }
            // RAW_READ_INFO: a 2048-byte offset, a sector count and a mode.
            let mut input = [0u8; 16];
            input[..8].copy_from_slice(&((lba as u64) * 2048).to_le_bytes());
            input[8..12].copy_from_slice(&(count as u32).to_le_bytes());
            input[12..16].copy_from_slice(&TRACK_MODE_CDDA.to_le_bytes());
            let mut got = 0u32;
            // SAFETY: the handle is open; `input` is 16 readable bytes; the output pointer has room for
            // `count * SECTOR_BYTES` bytes inside `p`, as `count` was limited by what is left of it.
            let ok = unsafe {
                DeviceIoControl(
                    self.f.as_raw_handle(),
                    IOCTL_CDROM_RAW_READ,
                    input.as_ptr().cast(),
                    input.len() as u32,
                    p[done..].as_mut_ptr().cast(),
                    (count * SECTOR_BYTES) as u32,
                    &mut got,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                let e = std::io::Error::last_os_error();
                if gone(&e) {
                    return ReadResult::failed(done, CdError::DiscGone);
                }
                return ReadResult::failed(
                    done,
                    CdError::Other(format!("the drive couldn't read sector {lba}: {e}")),
                );
            }
            if got == 0 {
                return ReadResult::failed(
                    done,
                    CdError::Other(format!("the drive gave nothing at sector {lba}")),
                );
            }
            done += got as usize;
            lba += i64::from(got) / SECTOR_BYTES as i64;
        }
        ReadResult::ok(done)
    }
}
