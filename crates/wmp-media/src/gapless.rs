//! How much of an AAC file is the encoder's own silence, written into the file. The edit list FFmpeg writes says it too,
//! but many players only look for this tag, and without it they play a gap between two tracks of a disc.

use std::fs::OpenOptions;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// The most a file's index may be: hours of music and a big cover.
const MOST: u64 = 64 << 20;

/// The tag's text: the silence before the sound, the silence after it, and how many samples of sound lie between.
fn text(before: u32, after: u32, samples: u64) -> String {
    format!(" 00000000 {before:08X} {after:08X} {samples:016X}") + &" 00000000".repeat(8)
}

fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut b = (body.len() as u32 + 8).to_be_bytes().to_vec();
    b.extend_from_slice(kind);
    b.extend_from_slice(body);
    b
}

fn tag(before: u32, after: u32, samples: u64) -> Vec<u8> {
    let with = |head: &[u8], s: &str| [head, s.as_bytes()].concat();
    let parts = [
        boxed(b"mean", &with(&[0; 4], "com.apple.iTunes")),
        boxed(b"name", &with(&[0; 4], "iTunSMPB")),
        boxed(
            b"data",
            &with(&[0, 0, 0, 1, 0, 0, 0, 0], &text(before, after, samples)),
        ),
    ];
    boxed(b"----", &parts.concat())
}

/// Where the box `kind` is in `b[from..to]`: its first byte and its end.
fn find(b: &[u8], mut from: usize, to: usize, kind: &[u8; 4]) -> Option<(usize, usize)> {
    while from + 8 <= to {
        let size = u32::from_be_bytes(b[from..from + 4].try_into().ok()?) as usize;
        let end = from.checked_add(size).filter(|&e| size >= 8 && e <= to)?;
        if &b[from + 4..from + 8] == kind {
            return Some((from, end));
        }
        from = end;
    }
    None
}

/// The index with the tag added to its list of tags, or `None` when it has no such list.
fn tagged(mut moov: Vec<u8>, tag: &[u8]) -> Option<Vec<u8>> {
    let udta = find(&moov, 8, moov.len(), b"udta")?;
    let meta = find(&moov, udta.0 + 8, udta.1, b"meta")?;
    // This one has a version before what it holds.
    let ilst = find(&moov, meta.0 + 12, meta.1, b"ilst")?;
    for at in [0, udta.0, meta.0, ilst.0] {
        let size = u32::from_be_bytes(moov[at..at + 4].try_into().ok()?);
        let size = size.checked_add(u32::try_from(tag.len()).ok()?)?;
        moov[at..at + 4].copy_from_slice(&size.to_be_bytes());
    }
    moov.splice(ilst.1..ilst.1, tag.iter().copied());
    Some(moov)
}

/// Adds the tag to a finished `.m4a`. The file's index has to be the last thing in it, as FFmpeg leaves it, so that no
/// sound moves; any other file is left as it is.
pub(crate) fn tag_m4a(path: &Path, before: u32, after: u32, samples: u64) -> io::Result<()> {
    let mut f = OpenOptions::new().read(true).write(true).open(path)?;
    let len = f.metadata()?.len();
    let mut at = 0;
    while at + 8 <= len {
        let mut head = [0u8; 16];
        f.seek(SeekFrom::Start(at))?;
        let n = 16.min(len - at) as usize;
        f.read_exact(&mut head[..n])?;
        let mut size = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        if size == 1 && n == 16 {
            let (_, long) = head.split_at(8);
            size = long.iter().fold(0, |v, &b| v << 8 | u64::from(b));
        }
        if &head[4..8] != b"moov" {
            if size < 8 {
                return Ok(());
            }
            at = at.saturating_add(size);
            continue;
        }
        if size < 8 || at.checked_add(size) != Some(len) || size > MOST {
            return Ok(());
        }
        let mut moov = vec![0; size as usize];
        f.seek(SeekFrom::Start(at))?;
        f.read_exact(&mut moov)?;
        if let Some(new) = tagged(moov, &tag(before, after, samples)) {
            f.seek(SeekFrom::Start(at))?;
            f.write_all(&new)?;
        }
        return Ok(());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tag_goes_into_the_list_and_nothing_else_moves() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.m4a");
        let old = boxed(b"\xa9too", b"x");
        let ilst = boxed(b"ilst", &old);
        let meta = boxed(
            b"meta",
            &[&[0; 4][..], &boxed(b"hdlr", &[0; 25]), &ilst].concat(),
        );
        let moov = boxed(
            b"moov",
            &[boxed(b"mvhd", &[7; 100]), boxed(b"udta", &meta)].concat(),
        );
        let front = [boxed(b"ftyp", b"M4A "), boxed(b"mdat", &[9; 50])].concat();
        std::fs::write(&path, [&front[..], &moov].concat()).unwrap();
        tag_m4a(&path, 1024, 460, 588 * 75).unwrap();
        let b = std::fs::read(&path).unwrap();
        assert_eq!(b[..front.len()], front, "the sound stays where it was");
        let m = find(&b, front.len(), b.len(), b"moov").unwrap();
        assert_eq!(m.1, b.len());
        let u = find(&b, m.0 + 8, m.1, b"udta").unwrap();
        let t = find(&b, u.0 + 8, u.1, b"meta").unwrap();
        let l = find(&b, t.0 + 12, t.1, b"ilst").unwrap();
        assert_eq!(b[l.0 + 8..l.0 + 8 + old.len()], old);
        let ours = find(&b, l.0 + 8, l.1, b"----").unwrap();
        let words = String::from_utf8_lossy(&b[ours.0..ours.1]);
        assert!(
            words.contains("iTunSMPB")
                && words.contains(" 00000000 00000400 000001CC 000000000000AC44 00000000"),
            "{words}"
        );
    }

    #[test]
    fn another_kind_of_file_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.m4a");
        // The index first, so adding to it would move the sound.
        let first = [boxed(b"moov", &[0; 8]), boxed(b"mdat", &[1; 20])].concat();
        for bytes in [first, b"\0\0\0\0nonsense".to_vec(), Vec::new()] {
            std::fs::write(&path, &bytes).unwrap();
            tag_m4a(&path, 1, 2, 3).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
    }
}
