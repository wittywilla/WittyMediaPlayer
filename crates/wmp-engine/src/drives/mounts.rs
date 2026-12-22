//! Where the system has mounted the discs in its drives: `/proc/mounts` on Linux, `/sbin/mount` on macOS. This asks
//! only about file systems; the drives themselves are the helper's.

use std::path::Path;

use witty_disc_drive::Drive as Found;

use super::Drive;

/// One mounted device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub device: String,
    pub at: String,
}

/// Reads Linux's list: `device mount-point type ...`, with spaces written `\040`.
pub fn parse_proc(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            let (device, at) = (f.next()?, f.next()?);
            device.starts_with("/dev/").then(|| Mount {
                device: device.to_string(),
                at: at.replace("\\040", " ").replace("\\011", "\t"),
            })
        })
        .collect()
}

/// Reads what macOS's `mount` prints: `device on mount-point (type, ...)`.
pub fn parse_bsd(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|line| {
            let (device, rest) = line.split_once(" on ")?;
            let (at, _) = rest.rsplit_once(" (")?;
            device.starts_with("/dev/").then(|| Mount {
                device: device.to_string(),
                at: at.to_string(),
            })
        })
        .collect()
}

/// What is mounted now.
pub fn current() -> Vec<Mount> {
    if cfg!(target_os = "macos") {
        std::process::Command::new("/sbin/mount")
            .output()
            .map(|o| parse_bsd(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_default()
    } else if cfg!(windows) {
        Vec::new()
    } else {
        std::fs::read_to_string("/proc/mounts")
            .map(|t| parse_proc(&t))
            .unwrap_or_default()
    }
}

/// The device's name with links followed, and macOS's raw form of a disk made the plain one.
pub(super) fn device_name(path: &str) -> String {
    let real = std::fs::canonicalize(path)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_string());
    real.replacen("/dev/rdisk", "/dev/disk", 1)
}

/// The helper's drives as the player lists them: a disc with files is opened where it is mounted, an audio CD by its
/// device. On Windows a drive's letter is both.
pub fn place(found: Vec<Found>, mounts: &[Mount]) -> Vec<Drive> {
    found
        .into_iter()
        .map(|f| {
            if f.path.ends_with('\\') {
                return Drive {
                    name: f.path.trim_end_matches('\\').to_string(),
                    path: f.path,
                    label: f.label,
                    media: f.media,
                    audio: f.audio,
                };
            }
            let device = device_name(&f.path);
            let at = mounts
                .iter()
                .find(|m| device_name(&m.device) == device)
                .map(|m| m.at.clone());
            let mut label = f.label;
            if label.is_empty()
                && let Some(n) = at.as_deref().and_then(|a| Path::new(a).file_name())
            {
                label = n.to_string_lossy().into_owned();
            }
            // A data disc nothing has mounted can't be opened.
            let media = f.media && (f.audio || at.is_some());
            Drive {
                path: at.filter(|_| !f.audio).unwrap_or_else(|| f.path.clone()),
                name: f.path,
                label,
                media,
                audio: f.audio,
            }
        })
        .collect()
}

/// Says a path is on a mounted optical disc (Linux's `sr` and `cdrom` devices).
pub fn is_drive(p: &str) -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    let Ok(abs) = std::path::absolute(p) else {
        return false;
    };
    on_disc(&abs.to_string_lossy(), &current())
}

fn on_disc(path: &str, mounts: &[Mount]) -> bool {
    mounts.iter().any(|m| optical(&m.device) && holds(m, path))
}

/// Linux's names for optical drives.
fn optical(device: &str) -> bool {
    let base = device.rsplit('/').next().unwrap_or("");
    base.starts_with("sr") || base.starts_with("cdrom")
}

fn holds(m: &Mount, path: &str) -> bool {
    path == m.at || path.starts_with(&format!("{}/", m.at.trim_end_matches('/')))
}

/// The device whose disc a path is on: an optical drive on Linux; on macOS any disk but the one the system runs from,
/// since nothing in the name tells a drive.
#[cfg_attr(windows, allow(dead_code))]
pub(super) fn device_at(path: &str, mounts: &[Mount]) -> Option<String> {
    let m = mounts
        .iter()
        .filter(|m| holds(m, path))
        .max_by_key(|m| m.at.len())?;
    let fits = if cfg!(target_os = "macos") {
        m.at != "/"
    } else {
        optical(&m.device)
    };
    fits.then(|| device_name(&m.device))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(path: &str, media: bool, audio: bool) -> Found {
        Found {
            path: path.into(),
            name: "Made Up Drive".into(),
            label: String::new(),
            media,
            audio,
        }
    }

    // Was: engine/internal/drives/mounts_test.go:TestParseMounts
    #[test]
    fn mounts_are_read_and_optical_ones_picked_out() {
        let m = parse_proc(
            "/dev/sda1 / ext4 rw 0 0\n/dev/sr0 /media/me/MY\\040DISC udf ro 0 0\nproc /proc proc rw 0 0\n",
        );
        assert_eq!(m.len(), 2, "{m:?}");
        assert_eq!(m[1].at, "/media/me/MY DISC");
        assert!(on_disc("/media/me/MY DISC/a/b", &m));
        assert!(!on_disc("/media/me/MY DISCS", &m));
        assert_eq!(
            device_at("/media/me/MY DISC", &m).as_deref(),
            Some("/dev/sr0")
        );
        assert_eq!(
            device_at("/media/me/MY DISC/VIDEO_TS", &m).as_deref(),
            Some("/dev/sr0")
        );
        assert_eq!(device_at("/home/me/film", &m), None);
        assert!(!on_disc("/etc", &m));
    }

    #[test]
    fn macos_mount_lines() {
        let m = parse_bsd(
            "/dev/disk1s1 on / (apfs, local)\ndevfs on /dev (devfs)\n/dev/disk4 on /Volumes/My (Disc) (udf, local, read-only)\n",
        );
        assert_eq!(m.len(), 2);
        assert_eq!(m[1].at, "/Volumes/My (Disc)");
    }

    #[test]
    fn a_disc_is_opened_where_it_is_mounted_and_an_audio_cd_by_its_device() {
        let mounts = [
            Mount {
                device: "/dev/sr9".into(),
                at: "/media/me/FILMS".into(),
            },
            Mount {
                device: "/dev/disk9".into(),
                at: "/Volumes/Audio CD".into(),
            },
        ];
        let l = place(
            vec![
                found("/dev/sr9", true, false),
                found("/dev/rdisk9", true, true),
                found("/dev/sr8", true, false),
                found("D:\\", true, true),
            ],
            &mounts,
        );
        assert_eq!(
            (l[0].path.as_str(), l[0].label.as_str(), l[0].media),
            ("/media/me/FILMS", "FILMS", true)
        );
        assert_eq!(l[0].name, "/dev/sr9");
        assert_eq!(l[1].path, "/dev/rdisk9");
        assert!(l[1].media && l[1].audio);
        assert!(!l[2].media, "not mounted");
        assert_eq!((l[3].path.as_str(), l[3].name.as_str()), ("D:\\", "D:"));
    }
}
