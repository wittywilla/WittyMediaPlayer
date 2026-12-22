//! Which speakers a sound is given to: the output's own, or fewer when the sound has fewer. Nothing is made up: a
//! mono or stereo source plays on the front pair and the other speakers stay silent; a surround source keeps its
//! channels on an output that has them, and is mixed down only when the output has fewer.

use ffmpeg_next::util::channel_layout::ChannelLayout;

/// The layout to resample a source of `source` channels to for an output of `output` channels, and how many
/// channels that is. At most 2 for a source of 1 or 2 (a mono source is centred on both), else the fewer of the two.
pub(crate) fn target(source: usize, output: usize) -> (ChannelLayout, usize) {
    let n = if source <= 2 { 2 } else { source.min(output) };
    if n == 2 {
        (ChannelLayout::STEREO, 2)
    } else {
        (ChannelLayout::default(n as i32), n)
    }
}

/// Packed 16-bit little-endian frames of `width` channels, as frames of `output` channels (silence in the rest),
/// appended to `out`.
pub(crate) fn widen(bytes: &[u8], width: usize, output: usize, out: &mut Vec<i16>) {
    let mut samples = bytes
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]));
    if width >= output {
        out.extend(samples);
        return;
    }
    let frames = bytes.len() / 2 / width;
    for _ in 0..frames {
        out.extend(samples.by_ref().take(width));
        out.extend(std::iter::repeat_n(0, output - width));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_and_stereo_stay_on_the_front_pair() {
        assert_eq!(target(1, 6).1, 2);
        assert_eq!(target(2, 8).1, 2);
        assert_eq!(target(2, 2).1, 2);
    }

    #[test]
    fn surround_keeps_its_channels_or_is_mixed_down_to_what_there_is() {
        assert_eq!(target(6, 6).1, 6);
        assert_eq!(target(6, 8).1, 6);
        assert_eq!(target(8, 8).1, 8);
        assert_eq!(target(8, 6).1, 6);
        assert_eq!(target(6, 2).1, 2);
    }

    #[test]
    fn narrow_frames_are_padded_with_silence() {
        let bytes: Vec<u8> = [1i16, 2, 3, 4]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let mut out = Vec::new();
        widen(&bytes, 2, 4, &mut out);
        assert_eq!(out, vec![1, 2, 0, 0, 3, 4, 0, 0]);
        out.clear();
        widen(&bytes, 2, 2, &mut out);
        assert_eq!(out, vec![1, 2, 3, 4]);
    }
}
