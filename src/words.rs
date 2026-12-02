//! The sentences people read: durations, the verdict, warnings and the
//! "what this means" paragraphs, each written from the numbers of the finding.

use crate::analyze::{Analysis, FileSummary};
use plantbench::table::format_timestamp;

/// A length of time the way a person says it: "38 ms", "3 min 12.4 s", "1 h 2 min".
pub fn duration(seconds: f64) -> String {
    let s = seconds.abs();
    let ms = (s * 1000.0).round();
    if ms < 1000.0 {
        return format!("{ms:.0} ms");
    }
    let tenths = (s * 10.0).round() as u64;
    let rest = (tenths % 600) as f64 / 10.0;
    let minutes = tenths / 600;
    if minutes == 0 {
        format!("{rest:.1} s")
    } else if minutes < 60 {
        format!("{minutes} min {rest:.1} s")
    } else if minutes < 1440 {
        if rest == 0.0 {
            format!("{} h {} min", minutes / 60, minutes % 60)
        } else {
            format!("{} h {} min {rest:.1} s", minutes / 60, minutes % 60)
        }
    } else {
        format!(
            "{} d {} h {} min",
            minutes / 1440,
            (minutes % 1440) / 60,
            minutes % 60
        )
    }
}

/// A drift rate: "2.0 s per day".
pub fn drift(per_day: f64) -> String {
    let d = per_day.abs();
    if d < 0.005 {
        "0 s per day".to_string()
    } else if d < 1.0 {
        format!("{d:.2} s per day")
    } else {
        format!("{d:.1} s per day")
    }
}

/// A calendar time, or elapsed seconds when the file has no calendar.
pub fn moment(unix: f64, elapsed: bool) -> String {
    if elapsed {
        format!("{} after the start", duration(unix))
    } else {
        format_timestamp(unix)
    }
}

fn behind_or_ahead(offset: f64) -> &'static str {
    if offset > 0.0 {
        "behind"
    } else {
        "ahead of"
    }
}

fn is_elapsed(a: &Analysis) -> bool {
    a.estimate.origin.abs() < 31_536_000.0
}

/// How the first stretch of the other clock runs against the reference.
fn drift_clause(a: &Analysis) -> String {
    let s = &a.estimate.stretches[0];
    if s.drift_significant {
        let verb = if s.drift_per_day > 0.0 {
            "loses"
        } else {
            "gains"
        };
        format!("{verb} {}", drift(s.drift_per_day))
    } else if s.windows < 3 {
        "could not be checked for drift on this short a record".to_string()
    } else {
        "shows no measurable drift".to_string()
    }
}

/// Where the clock was set: the time on the other clock and the size.
fn jumps(a: &Analysis) -> Vec<(f64, f64, bool)> {
    a.estimate
        .stretches
        .iter()
        .zip(&a.estimate.segments)
        .skip(1)
        .map(|(s, seg)| (seg.start, s.step, s.step_timezone_like))
        .collect()
}

fn jump_clause(a: &Analysis) -> String {
    let elapsed = is_elapsed(a);
    let list = jumps(a);
    match list.len() {
        0 => String::new(),
        1 => {
            let (at, step, _) = list[0];
            format!(
                "; at {} on its own clock it was set {} {}",
                moment(at, elapsed),
                duration(step),
                if step < 0.0 { "forward" } else { "back" }
            )
        }
        n => {
            let (at, step, _) = list
                .iter()
                .copied()
                .max_by(|x, y| x.1.abs().total_cmp(&y.1.abs()))
                .unwrap_or(list[0]);
            format!(
                "; it was set {n} times, the largest {} {} at {} on its own clock",
                duration(step),
                if step < 0.0 { "forward" } else { "back" },
                moment(at, elapsed)
            )
        }
    }
}

/// The one sentence that carries the main result.
pub fn verdict(a: &Analysis) -> String {
    let s = &a.estimate.stretches[0];
    format!(
        "The other file's clock is {} {} the reference and {}{}.",
        duration(s.offset),
        behind_or_ahead(s.offset),
        drift_clause(a),
        jump_clause(a)
    )
}

/// Things the reader should know before relying on the correction.
pub fn warnings(a: &Analysis, edge: f64, residual_limit: f64) -> Vec<String> {
    let mut out = Vec::new();
    if a.estimate.disagreement {
        out.push(
            "The signal pairs disagree about the offset by more than their own scatter. Two different physical signals can have a real delay between them in the process, which is not a clock error; use pairs that measure the same quantity (--pair)."
                .to_string(),
        );
    }
    if a.estimate
        .stretches
        .iter()
        .any(|s| s.offset.abs() >= edge * a.max_offset)
    {
        out.push(format!(
            "An offset lies at the edge of the search range of {}; the true offset may be larger. Widen the range with --max-offset.",
            duration(a.max_offset)
        ));
    }
    match &a.residual {
        Some(r) if r.offset.abs() > residual_limit => out.push(format!(
            "After the correction the best pair still differs by {}; the mapping does not fit this signal everywhere.",
            duration(r.offset)
        )),
        None => out.push(
            "The corrected file could not be checked against the reference within 30 s."
                .to_string(),
        ),
        _ => {}
    }
    if a.pairs.len() == 1 {
        out.push("Only one pair of signals supports this result.".to_string());
    }
    if a.estimate.peak < 0.8 {
        out.push(format!(
            "The best match is a correlation of {:.2}; below about 0.8 the offset is less certain.",
            a.estimate.peak
        ));
    }
    if a.corrected_time
        .windows(2)
        .any(|w| w[1].partial_cmp(&w[0]) != Some(std::cmp::Ordering::Greater))
    {
        out.push("After the correction some timestamps of the other file are out of order, as happens when a clock was set backwards. The rows keep their original order.".to_string());
    }
    for (file, skipped) in [
        (&a.reference, a.reference.skipped),
        (&a.other, a.other.skipped),
    ] {
        if skipped > 0 {
            out.push(format!(
                "{} signals of {} were left out because they have fewer than 16 readings.",
                skipped, file.name
            ));
        }
    }
    out
}

fn range(values: impl Iterator<Item = f64>) -> (f64, f64) {
    values.fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
}

fn pairs_phrase(a: &Analysis) -> String {
    let (lo, hi) = range(a.pairs.iter().map(|p| p.peak));
    if a.pairs.len() == 1 {
        format!("one signal pair (correlation {lo:.2})")
    } else if format!("{lo:.2}") == format!("{hi:.2}") {
        format!("{} signal pairs (correlation {lo:.2} each)", a.pairs.len())
    } else {
        format!(
            "{} signal pairs (correlations {lo:.2} to {hi:.2})",
            a.pairs.len()
        )
    }
}

/// What the offset means for someone comparing the two files.
pub fn meaning_offset(a: &Analysis) -> String {
    let s = &a.estimate.stretches[0];
    let origin = a.estimate.origin;
    let elapsed = is_elapsed(a);
    let d = duration(s.offset);
    let (earlier, direction) = if s.offset > 0.0 {
        ("earlier", "before")
    } else {
        ("later", "after")
    };
    let mut text = format!(
        "{other} stamps every event {d} {earlier} than {reference} does: an event that {reference} records at {at_ref} appears in {other} at {at_oth}. Laid side by side without a correction, an effect in {other} can seem to happen {direction} its cause in {reference}, so the order of events comes out wrong. The corrected copy adds the difference to every timestamp of {other}",
        other = a.other.name,
        reference = a.reference.name,
        at_ref = moment(origin, elapsed),
        at_oth = moment(origin - s.offset, elapsed),
    );
    if s.drift_significant {
        text.push_str(&format!(
            " and follows the drift of {}",
            drift(s.drift_per_day)
        ));
    }
    text.push_str(&format!(
        ". The match rests on {}. Single windows of the record differ from the fitted line by about {}; the offset itself rests on all of them together and is fixed more closely than that.",
        pairs_phrase(a),
        duration(s.scatter.max(0.0005))
    ));
    if s.timezone_like {
        text.push_str(&format!(
            " The gap is {} h, a whole number of half hours, which is how a time zone or daylight-saving setting looks; a clock that drifted would not land on one. Check the time zone setting of the device that wrote {}.",
            s.offset.abs() / 3600.0,
            a.other.name
        ));
    } else {
        text.push_str(&format!(
            " On the device that wrote {}, check where its clock takes the time from: a time server (NTP) that is not reachable, a clock set by hand, or a battery clock that was never synchronised.",
            a.other.name
        ));
    }
    text
}

/// What the drift, or the clock settings, mean.
pub fn meaning_over_time(a: &Analysis) -> String {
    let s = &a.estimate.stretches[0];
    let list = jumps(a);
    let elapsed = is_elapsed(a);
    let mut text = String::new();
    if s.drift_significant {
        let per_hour = s.drift_per_day.abs() / 24.0;
        let slower = if s.drift_per_day > 0.0 {
            "slower"
        } else {
            "faster"
        };
        text.push_str(&format!(
            "The other clock runs {slower} than the reference by {} (between {} and {} at 95 % confidence), which is {} per hour. At this rate the two clocks move apart by {} after one day and by {} after a week, so a fixed correction that is right today is wrong next week. The corrected copy applies the drift.",
            drift(s.drift_per_day),
            drift(s.drift_low),
            drift(s.drift_high),
            duration(per_hour),
            duration(s.drift_per_day.abs()),
            duration(s.drift_per_day.abs() * 7.0),
        ));
    } else {
        text.push_str(&format!(
            "Across the record the offset stays within {} of one value, so a single fixed correction fits and no drift is applied (the interval for the drift, {} to {}, includes zero). A clock that drifts by a second or two a day needs a longer record than this to show.",
            duration(s.scatter.max(0.0005)),
            drift(s.drift_low),
            drift(s.drift_high),
        ));
    }
    if !list.is_empty() {
        text.push_str(" A clock set during a recording splits it in two: events before and after the change need different corrections. ");
        for (k, (at, step, zone)) in list.iter().enumerate() {
            text.push_str(&format!(
                "Jump {} happened at {} on the other clock and changed the correction by {}, as if the clock were set {}. ",
                k + 1,
                moment(*at, elapsed),
                duration(*step),
                if *step < 0.0 { "forward" } else { "back" },
            ));
            if *zone {
                text.push_str("That size is a whole number of half hours, which is how a change of time zone or of summer and winter time looks. ");
            }
        }
        text.push_str("Someone or something set the time at that moment, for example an operator, a time server that resynchronised, or a restart of the device; the event log of the device should show it.");
    }
    text.trim().to_string()
}

/// Why this answer can be trusted, or where it cannot.
pub fn meaning_trust(a: &Analysis) -> String {
    let peak = a.estimate.peak;
    let mut text = format!(
        "In its best time window the best pair ({} against {}) matches with a correlation of {peak:.2}. ",
        a.pairs[a.lead].reference, a.pairs[a.lead].other
    );
    if a.lag.at_peak.is_finite() && a.lag.elsewhere.is_finite() {
        text.push_str(&format!(
            "At the estimated shift the correlation of the changes is {:.2}; at every other shift in the search range it stays below {:.2}. A match by chance would not stand out like that. ",
            a.lag.at_peak, a.lag.elsewhere
        ));
    }
    if a.pairs.len() > 1 {
        text.push_str(&format!(
            "{} pairs were used and their offsets {}. ",
            a.pairs.len(),
            if a.estimate.disagreement {
                "disagree, so be careful"
            } else {
                "agree"
            }
        ));
    }
    if let Some(r) = &a.residual {
        text.push_str(&format!(
            "When the corrected signal is compared with the reference again, {} remains. ",
            if r.offset.abs() < 0.0005 {
                "no measurable offset".to_string()
            } else {
                format!("an offset of {}", duration(r.offset))
            }
        ));
    }
    text.push_str("The method sees movements that both systems recorded; if two signals only look alike but are different measurements, a real delay in the process would be mistaken for a clock difference. Compare the table of pairs below: pairs of the same physical signal should give the same offset.");
    text
}

pub fn refusal_no_overlap(reference: &FileSummary, other: &FileSummary) -> String {
    format!(
        "The two files do not cover a common period. {} runs from {} to {}, {} from {} to {}, with the offset search limited to the range given. Clockmend compares recordings of the same period, so a file from another day cannot be put on the clock of the first.",
        reference.name,
        format_timestamp(reference.start),
        format_timestamp(reference.end),
        other.name,
        format_timestamp(other.start),
        format_timestamp(other.end)
    )
}

pub fn refusal_no_match(max_offset: f64) -> String {
    format!(
        "No shared signal was found. No signal of the second file moves like any signal of the first at any time shift within {}, so there is nothing to measure the clocks against. Both files must record the same period of the same plant, and at least one measurement must be seen by both systems. If the clocks differ by more than {}, widen the range with --max-offset.",
        duration(max_offset),
        duration(max_offset)
    )
}

pub fn refusal_no_peak() -> String {
    "No sharp match was found. The signals fit about equally well at every time shift, which happens when two recordings share only a slow trend, such as a temperature that rises during the day. A slow trend cannot show where the clocks stand, and a correction taken from it would be a guess. Name signals that change quickly and are the same measurement with --pair, or use files that include a start-up or a process change."
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_like_a_person_says_them() {
        assert_eq!(duration(192.4), "3 min 12.4 s");
        assert_eq!(duration(-192.4), "3 min 12.4 s");
        assert_eq!(duration(0.038), "38 ms");
        assert_eq!(duration(5.0), "5.0 s");
        assert_eq!(duration(3600.0), "1 h 0 min");
        assert_eq!(duration(3725.5), "1 h 2 min 5.5 s");
        assert_eq!(duration(59.97), "1 min 0.0 s");
        assert_eq!(duration(0.9996), "1.0 s");
        assert_eq!(duration(90_000.0), "1 d 1 h 0 min");
    }

    #[test]
    fn drift_reads_as_seconds_per_day() {
        assert_eq!(drift(2.0), "2.0 s per day");
        assert_eq!(drift(-0.25), "0.25 s per day");
        assert_eq!(drift(0.0001), "0 s per day");
    }
}
