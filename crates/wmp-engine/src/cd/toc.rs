//! The table of contents a drive reports.

use super::Toc;
use super::{CdError, Info, LEAD_IN, Track, info_of_toc};

/// The unreadable stretch between a disc's music and a data session after it.
pub const SESSION_GAP: i64 = 11400;

/// Reads the table of contents a drive reports: 4 bytes of header, then 8 for each track and the lead-out. The
/// control nibble is the low one.
pub fn parse_toc(b: &[u8]) -> Result<Info, CdError> {
    if b.len() < 4 {
        return Err(CdError::NoRead);
    }
    let (first, last) = (i32::from(b[2]), i32::from(b[3]));
    struct Entry {
        number: i32,
        lba: i64,
        data: bool,
        pre: bool,
    }
    let mut es: Vec<Entry> = Vec::new();
    let mut i = 4;
    while i + 8 <= b.len() && (es.len() as i32) <= last - first + 1 {
        let control = b[i + 1] & 0x0f;
        let lba = i64::from(b[i + 5]) * 60 * 75 + i64::from(b[i + 6]) * 75 + i64::from(b[i + 7])
            - LEAD_IN;
        es.push(Entry {
            number: i32::from(b[i + 2]),
            lba,
            data: control & 4 != 0,
            pre: control & 1 != 0,
        });
        i += 8;
    }
    if es.len() < 2 || es[es.len() - 1].number != 0xAA {
        return Err(CdError::NoRead);
    }
    let mut info = Info::new();
    info.drive = true;
    for w in es.windows(2) {
        let (e, next) = (&w[0], &w[1]);
        let mut end = next.lba;
        if !e.data && next.data && next.number != 0xAA {
            end -= SESSION_GAP; // music, then a data session: the gap can't be read
        }
        if end <= e.lba {
            return Err(CdError::NoRead);
        }
        info.tracks.push(Track {
            number: e.number,
            audio: !e.data,
            pregap: e.lba,
            start: e.lba,
            end,
            pre_emphasis: e.pre,
            ..Track::default()
        });
    }
    let audio = info.audio_tracks();
    let (Some(f), Some(l)) = (audio.first(), audio.last()) else {
        return Err(CdError::Other("this disc has no audio tracks".into()));
    };
    let toc = Toc {
        first: i64::from(f.number),
        last: i64::from(l.number),
        lead_out: l.end + LEAD_IN,
        offsets: audio.iter().map(|a| a.start + LEAD_IN).collect(),
    };
    info_of_toc(&mut info, &toc);
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toc_entry(number: u8, control: u8, lba: i64) -> Vec<u8> {
        let lba = lba + LEAD_IN;
        vec![
            0,
            0x10 | control,
            number,
            0,
            0,
            (lba / 75 / 60) as u8,
            (lba / 75 % 60) as u8,
            (lba % 75) as u8,
        ]
    }

    // Was: engine/internal/cdrip/toc_test.go:TestDriveTOC
    #[test]
    fn drive_toc() {
        let mut b = vec![0, 0, 1, 3];
        b.extend(toc_entry(1, 0, 0));
        b.extend(toc_entry(2, 1, 15000));
        b.extend(toc_entry(3, 0, 30000));
        b.extend(toc_entry(0xAA, 0, 45000));
        let info = parse_toc(&b).unwrap();
        let t = &info.tracks;
        assert!(
            t.len() == 3
                && t[1].start == 15000
                && t[1].end == 30000
                && t[1].pre_emphasis
                && t[0].audio
                && !t[0].pre_emphasis,
            "{t:?}"
        );
        assert!(!info.disc_id.is_empty() && !info.toc.is_empty());
        // Music, then a data session: the gap between them isn't music, nor readable.
        let mut b = vec![0, 0, 1, 2];
        b.extend(toc_entry(1, 0, 0));
        b.extend(toc_entry(2, 4, 60000));
        b.extend(toc_entry(0xAA, 4, 90000));
        let info = parse_toc(&b).unwrap();
        let a = info.audio_tracks();
        assert!(
            a.len() == 1 && a[0].end == 60000 - SESSION_GAP,
            "{:?}",
            info.tracks
        );
        assert!(!info.tracks[1].audio, "track 2 is data");
        // Nothing but data, and nonsense.
        let mut b = vec![0, 0, 1, 1];
        b.extend(toc_entry(1, 4, 0));
        b.extend(toc_entry(0xAA, 4, 9000));
        assert!(parse_toc(&b).is_err(), "a data disc isn't an audio CD");
        assert!(matches!(parse_toc(&[1, 2]), Err(CdError::NoRead)));
    }
}
