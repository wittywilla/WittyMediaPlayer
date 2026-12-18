//! A disc title's clock. A title is one stream made of stretches that may each restart the timestamps; the disc's
//! time runs on across them. Without this a player counts from the stream's first timestamp, which is only the
//! disc's time for a title that is one stretch starting at zero.

/// One stretch of a title.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeSegment {
    /// Where it starts on the disc's timeline, in seconds.
    pub start_sec: f64,
    /// Its length in seconds.
    pub duration_sec: f64,
    /// Its first timestamp on a 90 kHz clock, -1 when the stream has to show it.
    pub base_pts: i64,
}

/// Turns the player's time (seconds since the stream's first timestamp) into the disc's, and back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timeline {
    segments: Vec<TimeSegment>,
}

/// Timestamps further than this from a stretch's end are not in it (a little slack for the last frames).
const SLACK: f64 = 0.5;

impl Timeline {
    pub fn new(segments: Vec<TimeSegment>) -> Timeline {
        Timeline { segments }
    }

    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    fn base(seg: &TimeSegment, first: f64, index: usize) -> Option<f64> {
        if seg.base_pts >= 0 {
            Some(seg.base_pts as f64 / 90_000.0)
        } else if index == 0 {
            Some(first)
        } else {
            None
        }
    }

    /// The disc's time for a stream time. `first` is the stream's first timestamp in seconds.
    pub fn disc_time(&self, stream_sec: f64, first: f64) -> f64 {
        let Some(head) = self.segments.first() else {
            return stream_sec;
        };
        let at = stream_sec + first;
        let mut found = None;
        for (i, g) in self.segments.iter().enumerate() {
            if let Some(b) = Self::base(g, first, i)
                && at >= b - SLACK
                && at < b + g.duration_sec + SLACK
            {
                found = Some(g.start_sec + (at - b));
                break;
            }
        }
        found.unwrap_or(head.start_sec + stream_sec)
    }

    /// The stream time for a disc time.
    pub fn stream_time(&self, disc_sec: f64, first: f64) -> f64 {
        if self.segments.is_empty() {
            return disc_sec;
        }
        let k = self
            .segments
            .iter()
            .rposition(|g| g.start_sec <= disc_sec)
            .unwrap_or(0);
        let g = &self.segments[k];
        match Self::base(g, first, k) {
            Some(b) => b + (disc_sec - g.start_sec) - first,
            None => disc_sec - self.segments[0].start_sec,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(start: f64, dur: f64, base: i64) -> TimeSegment {
        TimeSegment {
            start_sec: start,
            duration_sec: dur,
            base_pts: base,
        }
    }

    #[test]
    fn no_segments_is_the_streams_own_time() {
        let t = Timeline::default();
        assert_eq!(t.disc_time(12.0, 3.0), 12.0);
        assert_eq!(t.stream_time(12.0, 3.0), 12.0);
    }

    #[test]
    fn a_clock_that_restarts_runs_on() {
        // Two stretches of 10 s and 20 s; the second's timestamps start again at 5 s.
        let t = Timeline::new(vec![seg(0.0, 10.0, 900_000), seg(10.0, 20.0, 450_000)]);
        // First stretch: stream time counts from its first timestamp (10 s).
        assert!((t.disc_time(4.0, 10.0) - 4.0).abs() < 1e-9);
        // The second's timestamps are 5..25 s, which is the first stretch's 10 s mark and on... they overlap the
        // first's span only past 10 s, so a timestamp of 20 s (stream time 10) is in the first stretch's slack-free end.
        assert!(
            (t.disc_time(-5.0, 10.0) - 10.0).abs() < 1e-9,
            "5 s stamp is the second stretch's start"
        );
        // And back.
        assert!((t.stream_time(10.0, 10.0) - -5.0).abs() < 1e-9);
        assert!((t.stream_time(4.0, 10.0) - 4.0).abs() < 1e-9);
        assert!((t.stream_time(15.0, 10.0) - 0.0).abs() < 1e-9);
    }

    #[test]
    fn an_unknown_first_base_is_the_streams_start() {
        let t = Timeline::new(vec![seg(100.0, 50.0, -1)]);
        assert!((t.disc_time(7.0, 3.0) - 107.0).abs() < 1e-9);
        assert!((t.stream_time(107.0, 3.0) - 7.0).abs() < 1e-9);
    }
}
