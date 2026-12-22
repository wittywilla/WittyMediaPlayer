//! CD audio as a stream: PCM from a source, shown to FFmpeg as one WAV file so it plays, seeks and has a length.
//! (Was: src/media/cdstream.cpp, which read it from the helper program.)

use std::io::{self, Read, Seek, SeekFrom};
use wmp_core::words::tr;

/// Bytes in one CD sector of audio.
pub const SECTOR_BYTES: u64 = 2352;
/// Sectors in a second.
pub const SECTORS_PER_SECOND: u64 = 75;
const RATE: u32 = 44100;

/// Where CD audio comes from: 16-bit little-endian stereo at 44.1 kHz, addressable by byte. The disc engine
/// implements this over a drive or an image; tests use [`MemoryCd`].
pub trait CdPcmSource: Send + 'static {
    /// Length of the audio in bytes.
    fn size(&self) -> u64;
    /// Reads at most `buf.len()` bytes at `pos`. Ok(0) is the end. An error is a disc that stopped answering.
    fn read_at(&mut self, pos: u64, buf: &mut [u8]) -> io::Result<usize>;
}

/// A CD held in memory.
pub struct MemoryCd(pub Vec<u8>);

impl CdPcmSource for MemoryCd {
    fn size(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_at(&mut self, pos: u64, buf: &mut [u8]) -> io::Result<usize> {
        let Some(rest) = self.0.get(pos as usize..) else {
            return Ok(0);
        };
        let n = rest.len().min(buf.len());
        buf[..n].copy_from_slice(&rest[..n]);
        Ok(n)
    }
}

/// Largest read passed to a source in one go.
const MAX_READ: usize = 256 * 1024;

/// Reads a [`CdPcmSource`] as a WAV file (a 44 byte header made here, then the audio).
pub struct CdStream {
    source: Box<dyn CdPcmSource>,
    header: [u8; 44],
    pos: u64,
    size: u64,
}

impl CdStream {
    /// Fails when the source holds nothing.
    pub fn new(source: Box<dyn CdPcmSource>) -> Result<CdStream, String> {
        let data = source.size();
        if data == 0 {
            return Err(tr("This CD couldn't be read.").to_string());
        }
        let data32 = data.min(u32::MAX as u64 - 36) as u32;
        let mut h = [0u8; 44];
        h[0..4].copy_from_slice(b"RIFF");
        h[4..8].copy_from_slice(&(36 + data32).to_le_bytes());
        h[8..16].copy_from_slice(b"WAVEfmt ");
        h[16..20].copy_from_slice(&16u32.to_le_bytes());
        h[20..22].copy_from_slice(&1u16.to_le_bytes());
        h[22..24].copy_from_slice(&2u16.to_le_bytes());
        h[24..28].copy_from_slice(&RATE.to_le_bytes());
        h[28..32].copy_from_slice(&(RATE * 4).to_le_bytes());
        h[32..34].copy_from_slice(&4u16.to_le_bytes());
        h[34..36].copy_from_slice(&16u16.to_le_bytes());
        h[36..40].copy_from_slice(b"data");
        h[40..44].copy_from_slice(&data32.to_le_bytes());
        Ok(CdStream {
            source,
            header: h,
            pos: 0,
            size: 44 + data32 as u64,
        })
    }
}

impl Read for CdStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.size || buf.is_empty() {
            return Ok(0);
        }
        if self.pos < 44 {
            let n = (44 - self.pos as usize).min(buf.len());
            buf[..n].copy_from_slice(&self.header[self.pos as usize..self.pos as usize + n]);
            self.pos += n as u64;
            return Ok(n);
        }
        let want = buf.len().min(MAX_READ).min((self.size - self.pos) as usize);
        let n = self.source.read_at(self.pos - 44, &mut buf[..want])?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for CdStream {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let target = match from {
            SeekFrom::Start(p) => p as i128,
            SeekFrom::Current(d) => self.pos as i128 + d as i128,
            SeekFrom::End(d) => self.size as i128 + d as i128,
        };
        if target < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                tr("seek before the start"),
            ));
        }
        self.pos = target as u64;
        Ok(self.pos)
    }
}
