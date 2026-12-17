//! Disc IDs come from the table of contents and nothing else: no audio, no names and no file paths leave the
//! computer to look a disc up. SHA-1 and base64 are done here (a few lines each) to keep the dependency list short.

/// A table of contents as disc ID services take it: audio tracks only, with the 2-second lead-in added to every offset.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Toc {
    pub first: i32,
    pub last: i32,
    pub lead_out: i64,
    /// Of tracks `first` to `last`.
    pub offsets: Vec<i64>,
}

impl Toc {
    /// The disc's ID in MusicBrainz: 28 characters, from the SHA-1 of the table of contents written in hexadecimal.
    pub fn music_brainz_id(&self) -> String {
        if self.last == 0 {
            return String::new();
        }
        let mut s = format!("{:02X}{:02X}{:08X}", self.first, self.last, self.lead_out);
        for i in 1..=99i32 {
            let n = i - self.first;
            let v = if n >= 0 { self.offsets.get(n as usize).copied().unwrap_or(0) } else { 0 };
            s.push_str(&format!("{v:08X}"));
        }
        base64(&sha1(s.as_bytes())).replace('+', ".").replace('/', "_").replace('=', "-")
    }

    /// The `toc=` value of a MusicBrainz lookup, which also finds a disc nobody has attached that exact ID to.
    pub fn lookup_string(&self) -> String {
        let mut parts = vec![self.first.to_string(), self.last.to_string(), self.lead_out.to_string()];
        parts.extend(self.offsets.iter().map(|o| o.to_string()));
        parts.join("+")
    }

    /// The older eight-digit disc ID. It is only shown, for matching a disc against other tools' logs.
    pub fn cddb_id(&self) -> String {
        if self.offsets.is_empty() {
            return String::new();
        }
        let mut sum = 0i64;
        for o in &self.offsets {
            let mut s = o / 75;
            while s > 0 {
                sum += s % 10;
                s /= 10;
            }
        }
        let length = self.lead_out / 75 - self.offsets[0] / 75;
        let id = ((sum % 255) as u32) << 24 | (length as u32) << 8 | self.offsets.len() as u32;
        format!("{id:08x}")
    }
}

pub(crate) fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for (i, c) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([c[0], c[1], c[2], c[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (i, x) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&x.to_be_bytes());
    }
    out
}

pub(crate) fn base64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                s.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// The CRC-32 (IEEE) of a stretch of samples, for comparing copies.
#[derive(Debug, Clone)]
pub(crate) struct Crc32(u32);

impl Crc32 {
    pub fn new() -> Crc32 {
        Crc32(!0)
    }
    pub fn update(&mut self, data: &[u8]) {
        for &b in data {
            let mut c = (self.0 ^ u32::from(b)) & 0xff;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            self.0 = c ^ (self.0 >> 8);
        }
    }
    pub fn finish(&self) -> u32 {
        !self.0
    }
}

pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut c = Crc32::new();
    c.update(data);
    c.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_and_base64_match_known_answers() {
        let hex: String = sha1(b"abc").iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn disc_ids_come_from_the_toc() {
        let toc = Toc { first: 1, last: 1, lead_out: 4650, offsets: vec![150] };
        assert_eq!(toc.cddb_id(), "02003c01");
        assert_eq!(toc.lookup_string(), "1+1+4650+150");
        let id = toc.music_brainz_id();
        assert_eq!(id.len(), 28);
        assert!(id.ends_with('-'));
        assert_eq!(Toc::default().music_brainz_id(), "");
    }
}
