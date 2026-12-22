//! A disc's table of contents as the drive helper gives it.

use witty_disc_drive::Toc as DiscToc;

use super::Toc;
use super::{CdError, Info, LEAD_IN, Track, info_of_toc};

/// The disc's description from the helper's table of contents, with its CD-TEXT names.
pub(super) fn info_of_disc(disc: &DiscToc) -> Result<Info, CdError> {
    let mut info = Info::new();
    info.drive = true;
    let text = |track: u8, field: &str| {
        disc.text
            .iter()
            .find(|t| t.track == track && t.field == field)
            .map(|t| t.value.clone())
            .unwrap_or_default()
    };
    info.title = text(0, "title");
    info.performer = text(0, "performer");
    for (i, t) in disc.tracks.iter().enumerate() {
        if t.end <= t.start {
            return Err(CdError::NoRead);
        }
        info.tracks.push(Track {
            number: i32::from(t.number),
            audio: t.audio,
            // A drive tells no pregaps, but all that lies before track 1 is its own.
            pregap: if i == 0 && t.audio {
                0.min(t.start)
            } else {
                t.start
            },
            start: t.start,
            end: t.end,
            title: text(t.number, "title"),
            performer: text(t.number, "performer"),
            isrc: t.isrc.clone(),
            pre_emphasis: t.pre_emphasis,
        });
    }
    let audio = info.audio_tracks();
    let (Some(f), Some(l)) = (audio.first(), audio.last()) else {
        return Err(CdError::Other("this disc has no audio tracks".into()));
    };
    let ids = Toc {
        first: i64::from(f.number),
        last: i64::from(l.number),
        lead_out: l.end + LEAD_IN,
        offsets: audio.iter().map(|a| a.start + LEAD_IN).collect(),
    };
    info_of_toc(&mut info, &ids);
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use witty_disc_drive::{Text, Track as DiscTrack};

    fn track(number: u8, start: i64, end: i64, audio: bool) -> DiscTrack {
        DiscTrack {
            number,
            start,
            end,
            audio,
            ..DiscTrack::default()
        }
    }

    // Was: engine/internal/cdrip/toc_test.go:TestDriveTOC
    #[test]
    fn a_drives_contents_become_the_discs_description() {
        let disc = DiscToc {
            tracks: vec![track(1, 0, 48600, true), track(2, 60000, 90000, false)],
            lead_out: 90000,
            text: vec![
                Text {
                    track: 0,
                    field: "title".into(),
                    value: "Made Up".into(),
                },
                Text {
                    track: 1,
                    field: "performer".into(),
                    value: "The Testers".into(),
                },
            ],
            mcn: String::new(),
        };
        let info = info_of_disc(&disc).unwrap();
        assert!(info.drive && !info.disc_id.is_empty() && !info.toc.is_empty());
        assert_eq!(info.title, "Made Up");
        assert_eq!(info.tracks[0].performer, "The Testers");
        assert_eq!(info.audio_tracks().len(), 1);
        assert!(!info.tracks[1].audio);
        assert_eq!((info.tracks[0].pregap, info.tracks[1].pregap), (0, 60000));
        let data = DiscToc {
            tracks: vec![track(1, 0, 9000, false)],
            lead_out: 9000,
            ..DiscToc::default()
        };
        assert!(
            info_of_disc(&data).is_err(),
            "a data disc isn't an audio CD"
        );
    }
}
