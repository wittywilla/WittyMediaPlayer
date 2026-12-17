//! Unpacking a release: no links, nothing climbing out of its folder, nothing bigger than it should be.

use super::MAX_UNPACKED;
use crate::modhost::Error;
use std::io::{Cursor, Read};
use std::path::Path;

/// Takes a path in an archive to one under its top folder, or refuses it.
pub fn safe_name(name: &str, top: &str) -> Result<String, Error> {
    let name = name.replace('\\', "/");
    let rel = name.strip_prefix(&format!("{top}/")).filter(|r| !r.is_empty());
    let Some(rel) = rel else {
        return Err(Error::new(format!("{name:?} isn't where it should be in the release")));
    };
    for part in rel.split('/') {
        if part == ".." || part == "." || part.is_empty() || part.contains(':') {
            return Err(Error::new(format!("{name:?} is an unsafe name in the release")));
        }
    }
    Ok(rel.to_string())
}

pub fn unpack(arc: &[u8], top: &str, dest: &Path) -> Result<(), Error> {
    if arc.len() > 2 && arc[0] == b'P' && arc[1] == b'K' { unzip(arc, top, dest) } else { untar(arc, top, dest) }
}

fn write_file(dest: &Path, rel: &str, r: &mut impl Read, left: &mut u64) -> Result<(), Error> {
    let p = rel.split('/').fold(dest.to_path_buf(), |p, part| p.join(part));
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o755);
    let mut f = opts.open(&p)?;
    let n = std::io::copy(&mut r.take(*left + 1), &mut f)?;
    if n > *left {
        return Err(Error::new("that release unpacks to more than it should"));
    }
    *left -= n;
    Ok(())
}

fn zip_err(e: zip::result::ZipError) -> Error {
    Error::new(e.to_string())
}

fn unzip(arc: &[u8], top: &str, dest: &Path) -> Result<(), Error> {
    let mut z = zip::ZipArchive::new(Cursor::new(arc)).map_err(zip_err)?;
    let mut left = MAX_UNPACKED;
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(zip_err)?;
        if f.is_dir() {
            continue;
        }
        if f.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) {
            return Err(Error::new("links aren't allowed in a release"));
        }
        let rel = safe_name(f.name(), top)?;
        write_file(dest, &rel, &mut f, &mut left)?;
    }
    Ok(())
}

fn untar(arc: &[u8], top: &str, dest: &Path) -> Result<(), Error> {
    let gz = flate2::read::GzDecoder::new(arc);
    let mut t = tar::Archive::new(gz);
    let mut left = MAX_UNPACKED;
    for e in t.entries()? {
        let mut e = e?;
        let kind = e.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        if !kind.is_file() {
            return Err(Error::new("links aren't allowed in a release"));
        }
        let name = String::from_utf8_lossy(&e.path_bytes()).into_owned();
        let rel = safe_name(&name, top)?;
        write_file(dest, &rel, &mut e, &mut left)?;
    }
    Ok(())
}
