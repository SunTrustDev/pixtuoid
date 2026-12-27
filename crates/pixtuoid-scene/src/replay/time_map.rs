//! Which moment of the day each moment of the replay shows.

use std::ops::Range;
use std::time::Duration;

/// The longest a stretch with nothing going on is shown for, so a night doesn't
/// eat the replay.
const SKIP_SECS: f64 = 1.0;

/// A day laid on the replay's length: straight between its knots, so it only
/// ever goes forward and reads both ways.
#[derive(Debug)]
pub(super) struct TimeMap {
    /// The day's epoch ms and the seconds into the replay that show it, both
    /// rising.
    knots: Vec<(u64, f64)>,
}

impl TimeMap {
    /// `day` shown in `length`, each stretch outside `busy` in [`SKIP_SECS`] at
    /// most and all the rest at one pace.
    pub(super) fn new(day: Range<u64>, mut busy: Vec<Range<u64>>, length: Duration) -> Self {
        busy.sort_unstable_by_key(|stretch| stretch.start);
        // Where each stretch ends, how long it is, and whether it is a quiet one.
        let mut stretches: Vec<(u64, f64, bool)> = Vec::new();
        let mut at = day.start;
        for stretch in busy {
            let (start, end) = (stretch.start.max(at), stretch.end.min(day.end));
            if end <= start {
                continue;
            }
            if start > at {
                stretches.push((start, (start - at) as f64, true));
            }
            stretches.push((end, (end - start) as f64, false));
            at = end;
        }
        if day.end > at {
            stretches.push((day.end, (day.end - at) as f64, true));
        }

        // Each stretch cut to the skip leaves its time to the others, which may
        // take the next longest past the skip in turn.
        let mut quiet: Vec<f64> = (stretches.iter())
            .filter_map(|&(_, span, quiet)| quiet.then_some(span))
            .collect();
        quiet.sort_unstable_by(|a, b| b.total_cmp(a));
        let mut left = length.as_secs_f64();
        let mut span: f64 = stretches.iter().map(|(_, span, _)| span).sum();
        for longest in quiet {
            if longest * left <= SKIP_SECS * span {
                break;
            }
            left -= SKIP_SECS;
            span -= longest;
        }
        let pace = if span > 0.0 { left / span } else { 0.0 };

        let mut shown = 0.0;
        let mut knots = vec![(day.start, shown)];
        for (end, span, quiet) in stretches {
            let takes = span * pace;
            shown += if quiet { takes.min(SKIP_SECS) } else { takes };
            knots.push((end, shown));
        }
        Self { knots }
    }

    /// How far into the replay `day_ms` shows; the nearest end for one outside
    /// the day.
    pub(super) fn shown(&self, day_ms: u64) -> Duration {
        let next = self.knots.partition_point(|&(day, _)| day <= day_ms);
        let secs = match (
            next.checked_sub(1).map(|i| self.knots[i]),
            self.knots.get(next),
        ) {
            (Some((d0, s0)), Some(&(d1, s1))) => {
                s0 + (s1 - s0) * (day_ms - d0) as f64 / (d1 - d0) as f64
            }
            (Some((_, s)), None) | (None, Some(&(_, s))) => s,
            (None, None) => 0.0,
        };
        Duration::from_secs_f64(secs.max(0.0))
    }

    /// The day's moment `shown` into the replay, in epoch ms.
    pub(super) fn day(&self, shown: Duration) -> u64 {
        let secs = shown.as_secs_f64();
        let next = self.knots.partition_point(|&(_, at)| at <= secs);
        match (
            next.checked_sub(1).map(|i| self.knots[i]),
            self.knots.get(next),
        ) {
            (Some((d0, s0)), Some(&(d1, s1))) => {
                d0 + ((secs - s0) / (s1 - s0) * (d1 - d0) as f64).round() as u64
            }
            (Some((d, _)), None) | (None, Some(&(d, _))) => d,
            (None, None) => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: u64 = 60_000;
    const HOUR: u64 = 60 * MINUTE;
    const START: u64 = 1_800_000_000_000;
    const LENGTH: Duration = Duration::from_secs(60);

    fn at(hours: u64) -> u64 {
        START + hours * HOUR
    }

    /// Two hours at noon and three in the evening, around long nothings.
    fn two_shifts() -> TimeMap {
        let busy = vec![at(18)..at(21), at(12)..at(13), at(12)..at(14)];
        TimeMap::new(at(0)..at(24), busy, LENGTH)
    }

    #[test]
    fn it_only_goes_forward_and_maps_back() {
        let map = two_shifts();
        let mut last = None;
        for minute in 0..=24 * 60 {
            let day = START + minute * MINUTE;
            let shown = map.shown(day);
            assert!(last < Some(shown), "{minute} min");
            assert!(map.day(shown).abs_diff(day) <= 1, "{minute} min");
            last = Some(shown);
        }
        assert_eq!(map.day(Duration::ZERO), at(0));
        assert_eq!(map.day(LENGTH), at(24));
    }

    #[test]
    fn nothing_going_on_takes_a_second_and_the_rest_one_pace() {
        let map = two_shifts();
        let takes = |from, to| (map.shown(at(to)) - map.shown(at(from))).as_secs_f64();
        for (from, to) in [(0, 12), (14, 18), (21, 24)] {
            assert!((takes(from, to) - SKIP_SECS).abs() < 1e-6, "{from}-{to}");
        }
        let hour = (LENGTH.as_secs_f64() - 3.0 * SKIP_SECS) / 5.0;
        assert!((takes(12, 14) - 2.0 * hour).abs() < 1e-6);
        assert!((takes(18, 21) - 3.0 * hour).abs() < 1e-6);
    }

    #[test]
    fn a_short_break_keeps_the_pace_of_the_work_around_it() {
        let busy = vec![at(0)..at(12), at(12) + MINUTE..at(24)];
        let map = TimeMap::new(at(0)..at(24), busy, LENGTH);
        let noon = map.shown(at(12)).as_secs_f64();
        assert!((noon - LENGTH.as_secs_f64() / 2.0).abs() < 1e-6);
    }

    #[test]
    fn many_nights_still_fit_the_length() {
        let busy = (0..200).map(|day| at(day * 24)..at(day * 24) + MINUTE);
        let map = TimeMap::new(at(0)..at(200 * 24), busy.collect(), LENGTH);
        assert!((map.shown(at(200 * 24)).as_secs_f64() - LENGTH.as_secs_f64()).abs() < 1e-6);
    }
}
