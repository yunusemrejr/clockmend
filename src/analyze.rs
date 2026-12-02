//! Reading the two files, pairing signals, estimating the clock difference
//! and gathering the evidence a report needs.

use crate::ffi::{self, Estimate, Failure, Options, Segment, Series, Stretch};
use crate::words;
use plantbench::table::{self, RawOptions, SeriesOptions, Table};
use std::cmp::Ordering;
use std::path::Path;

/// Default search range for the offset, in seconds.
pub const DEFAULT_MAX_OFFSET: f64 = 7200.0;
/// Longest range a user may ask for: thirty days.
pub const LONGEST_MAX_OFFSET: f64 = 30.0 * 86400.0;
/// A signal needs this many readings to take part in pairing.
const MIN_READINGS: usize = 16;
/// Search range of the check that runs on the corrected file.
const RESIDUAL_SEARCH: f64 = 30.0;
/// Candidate positions tried for the before/after excerpt.
const EXCERPT_CANDIDATES: usize = 120;
/// The excerpt is this many offsets wide, and never narrower than this many sample steps.
const EXCERPT_OFFSETS: f64 = 6.0;
const EXCERPT_STEPS: f64 = 40.0;
/// Points drawn per series in the excerpt.
const EXCERPT_POINTS: usize = 1200;
/// The correlation curve draws at most this many lags.
const CURVE_LAGS: f64 = 1500.0;
/// Grid steps of the slower file between points of the curve.
const CURVE_STEPS: f64 = 4.0;
/// Cells per correlation on the curve.
const CURVE_CELLS: f64 = 4096.0;
/// An offset this close to the search limit may be cut off by it.
const EDGE_FRACTION: f64 = 0.98;
/// Residual after correction that is reported as a warning, seconds.
const RESIDUAL_WARNING: f64 = 2.0;
/// A gap that marks a clock set is searched this many sample steps beyond the
/// size of the jump, must be at least this many steps wide, and at least this
/// fraction of the jump.
const GAP_REACH_STEPS: f64 = 10.0;
const GAP_MIN_STEPS: f64 = 3.0;
const GAP_MIN_FRACTION: f64 = 0.5;
/// Times below this are elapsed seconds, not calendar times (one year).
const ELAPSED_LIMIT: f64 = 31_536_000.0;

/// How the input was laid out, so the corrected copy can follow it.
pub struct Layout {
    pub delimiter: char,
    pub comma_decimal: bool,
    pub time_header: String,
    pub elapsed: bool,
}

/// One signal with its missing readings removed.
pub struct Prepared {
    pub name: String,
    pub time: Vec<f64>,
    pub value: Vec<f64>,
}

/// One input file, read and ready.
pub struct Input {
    pub file: String,
    pub table: Table,
    pub layout: Layout,
    pub signals: Vec<Prepared>,
    pub skipped: usize,
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Read one recording. The error text says what was expected and found.
pub fn load(path: &Path) -> Result<Input, String> {
    let table = table::read_series(path, &SeriesOptions::default()).map_err(|e| e.to_string())?;
    let raw = table::read_raw(path, &RawOptions::default()).map_err(|e| e.to_string())?;
    let time_header = raw
        .rows
        .first()
        .and_then(|row| {
            raw.headers
                .iter()
                .zip(row)
                .find(|(_, cell)| table::parse_timestamp(cell, false).is_some())
                .map(|(h, _)| h.clone())
        })
        .or_else(|| raw.headers.first().cloned())
        .unwrap_or_else(|| "time".to_string());
    let layout = Layout {
        delimiter: raw.delimiter.as_char(),
        comma_decimal: matches!(raw.decimal, table::Decimal::Comma),
        time_header,
        elapsed: table.time.first().is_some_and(|&t| t.abs() < ELAPSED_LIMIT),
    };
    let mut signals = Vec::new();
    let mut skipped = 0;
    for s in &table.series {
        let mut time = Vec::new();
        let mut value = Vec::new();
        for (&t, &v) in table.time.iter().zip(&s.values) {
            if t.is_finite() && v.is_finite() {
                time.push(t);
                value.push(v);
            }
        }
        if time.len() >= MIN_READINGS {
            signals.push(Prepared {
                name: s.name.clone(),
                time,
                value,
            });
        } else {
            skipped += 1;
        }
    }
    if signals.is_empty() {
        return Err(format!(
            "{}: expected at least one signal with {MIN_READINGS} readings, found none",
            path.display()
        ));
    }
    Ok(Input {
        file: file_name(path),
        table,
        layout,
        signals,
        skipped,
    })
}

/// What the user asked for.
pub struct Settings {
    pub max_offset: f64,
    pub pairs: Vec<(String, String)>,
}

/// A summary of one file for the report.
pub struct FileSummary {
    pub name: String,
    pub signals: usize,
    pub skipped: usize,
    pub rows: usize,
    pub start: f64,
    pub end: f64,
    pub step: f64,
}

/// A pair of signals the estimate rests on.
pub struct PairUsed {
    pub reference: String,
    pub other: String,
    pub offset: f64,
    pub drift_per_day: f64,
    pub scatter: f64,
    pub peak: f64,
}

/// Offset that remains when the corrected signals are compared again.
pub struct Residual {
    pub offset: f64,
}

/// The correlation of the best pair at every time shift.
pub struct LagCurve {
    /// (offset in seconds, correlation), by offset.
    pub points: Vec<(f64, f64)>,
    /// Correlation at the estimated offset, and the highest one at any shift
    /// more than three grid steps away from it.
    pub at_peak: f64,
    pub elsewhere: f64,
}

/// Normalised excerpt of the best pair, before and after the correction.
pub struct Overlay {
    pub reference_name: String,
    pub other_name: String,
    pub reference_x: Vec<f64>,
    pub reference_y: Vec<f64>,
    pub before_x: Vec<f64>,
    pub after_x: Vec<f64>,
    pub other_y: Vec<f64>,
}

pub struct Analysis {
    pub reference: FileSummary,
    pub other: FileSummary,
    pub estimate: Estimate,
    pub pairs: Vec<PairUsed>,
    pub lead: usize,
    pub max_offset: f64,
    pub warnings: Vec<String>,
    pub residual: Option<Residual>,
    pub lag: LagCurve,
    pub overlay: Option<Overlay>,
    pub verdict: String,
    pub corrected_time: Vec<f64>,
}

/// The estimate could not be trusted: nothing is corrected.
pub struct Refusal {
    pub reference: FileSummary,
    pub other: FileSummary,
    pub max_offset: f64,
    pub kind: &'static str,
    pub reason: String,
}

pub enum Outcome {
    Aligned(Box<Analysis>),
    Refused(Box<Refusal>),
}

fn median_step(times: &[f64]) -> f64 {
    let mut steps: Vec<f64> = times.windows(2).map(|w| w[1] - w[0]).collect();
    if steps.is_empty() {
        return 0.0;
    }
    steps.sort_by(f64::total_cmp);
    steps[steps.len() / 2]
}

fn summarise(input: &Input) -> FileSummary {
    let t = &input.table.time;
    FileSummary {
        name: input.file.clone(),
        signals: input.signals.len(),
        skipped: input.skipped,
        rows: t.len(),
        start: t.first().copied().unwrap_or(0.0),
        end: t.last().copied().unwrap_or(0.0),
        step: median_step(t),
    }
}

fn find_signal(input: &Input, wanted: &str) -> Result<usize, String> {
    let key = wanted.trim().to_lowercase();
    input
        .signals
        .iter()
        .position(|s| s.name.trim().to_lowercase() == key)
        .ok_or_else(|| {
            let mut names: Vec<&str> = input
                .signals
                .iter()
                .take(8)
                .map(|s| s.name.as_str())
                .collect();
            if input.signals.len() > 8 {
                names.push("...");
            }
            format!(
                "--pair: {} has no signal named \"{}\"; it has {}",
                input.file,
                wanted,
                names.join(", ")
            )
        })
}

fn as_series(list: &[Prepared]) -> Vec<Series<'_>> {
    list.iter()
        .map(|s| Series {
            name: &s.name,
            time: &s.time,
            value: &s.value,
        })
        .collect()
}

/// Compare two recordings. `Err` is a usage problem (exit code 2); a refusal
/// because the evidence is too weak is an `Ok(Outcome::Refused)`.
pub fn analyse(reference: &Input, other: &Input, settings: &Settings) -> Result<Outcome, String> {
    let mut pairs = Vec::new();
    for (r, o) in &settings.pairs {
        pairs.push((find_signal(reference, r)?, find_signal(other, o)?));
    }
    let options = Options {
        max_offset: settings.max_offset,
        ..Options::default()
    };
    let ref_series = as_series(&reference.signals);
    let oth_series = as_series(&other.signals);
    let refuse = |kind: &'static str, reason: String| {
        Ok(Outcome::Refused(Box::new(Refusal {
            reference: summarise(reference),
            other: summarise(other),
            max_offset: settings.max_offset,
            kind,
            reason,
        })))
    };
    let mut estimate = match ffi::estimate(&ref_series, &oth_series, &pairs, options) {
        Ok(e) => e,
        Err(Failure::NoOverlap) => {
            return refuse(
                "no_overlap",
                words::refusal_no_overlap(&summarise(reference), &summarise(other)),
            )
        }
        Err(Failure::NoMatch) => {
            return refuse(
                "no_shared_signal",
                words::refusal_no_match(settings.max_offset),
            )
        }
        Err(Failure::NoPeak) => return refuse("no_sharp_peak", words::refusal_no_peak()),
        Err(Failure::Input(m)) => return Err(format!("the files cannot be compared: {m}")),
        Err(Failure::Internal(m)) => return Err(format!("internal error: {m}")),
    };
    snap_to_gaps(
        &mut estimate.segments,
        &estimate.stretches,
        &other.table.time,
    );
    let used: Vec<PairUsed> = estimate
        .pairs
        .iter()
        .map(|p| PairUsed {
            reference: reference.signals[p.reference].name.clone(),
            other: other.signals[p.other].name.clone(),
            offset: p.offset,
            drift_per_day: p.drift_per_day,
            scatter: p.scatter,
            peak: p.peak,
        })
        .collect();
    let lead = (0..estimate.pairs.len())
        .max_by(|&a, &b| estimate.pairs[a].peak.total_cmp(&estimate.pairs[b].peak))
        .unwrap_or(0);
    let corrected_time = ffi::map_times(&other.table.time, &estimate.segments)
        .map_err(|e| format!("could not map the timestamps: {e}"))?;

    let lead_ref = &reference.signals[estimate.pairs[lead].reference];
    let lead_oth = &other.signals[estimate.pairs[lead].other];
    let residual = residual_after(lead_ref, lead_oth, &estimate);
    let lag = lag_curve(
        lead_ref,
        lead_oth,
        settings.max_offset,
        estimate.stretches[0].offset,
    );
    let overlay = overlay(lead_ref, lead_oth, &estimate);

    let mut analysis = Analysis {
        reference: summarise(reference),
        other: summarise(other),
        estimate,
        pairs: used,
        lead,
        max_offset: settings.max_offset,
        warnings: Vec::new(),
        residual,
        lag,
        overlay,
        verdict: String::new(),
        corrected_time,
    };
    analysis.warnings = words::warnings(&analysis, EDGE_FRACTION, RESIDUAL_WARNING);
    analysis.verdict = words::verdict(&analysis);
    Ok(Outcome::Aligned(Box::new(analysis)))
}

/// A clock set forward leaves a gap in the other file's timestamps, and the
/// mapping must change inside that gap: a start placed a second or two off
/// would send the readings around it a whole jump away. When the largest gap
/// near a jump is as wide as the jump, the segment starts at the first reading
/// after it.
fn snap_to_gaps(segments: &mut [Segment], stretches: &[Stretch], times: &[f64]) {
    let typical = median_step(times);
    for k in 1..segments.len() {
        let size = stretches[k].step.abs();
        let reach = size + GAP_REACH_STEPS * typical;
        let from = times.partition_point(|&t| t < segments[k].start - reach);
        let mut widest = (0.0, 0usize);
        for i in from..times.len().saturating_sub(1) {
            if times[i] > segments[k].start + reach {
                break;
            }
            let gap = times[i + 1] - times[i];
            if gap > widest.0 {
                widest = (gap, i + 1);
            }
        }
        let start = times.get(widest.1).copied().unwrap_or(f64::NAN);
        let after_previous = start > segments[k - 1].start;
        let before_next = segments.get(k + 1).is_none_or(|next| start < next.start);
        if widest.0 >= (GAP_MIN_STEPS * typical).max(GAP_MIN_FRACTION * size)
            && after_previous
            && before_next
        {
            segments[k].start = start;
        }
    }
}

/// Compare the best pair again after the correction: the offset left over.
fn residual_after(r: &Prepared, o: &Prepared, estimate: &Estimate) -> Option<Residual> {
    let time = ffi::map_times(&o.time, &estimate.segments).ok()?;
    let corrected = Series {
        name: &o.name,
        time: &time,
        value: &o.value,
    };
    let reference = Series {
        name: &r.name,
        time: &r.time,
        value: &r.value,
    };
    let options = Options {
        max_offset: RESIDUAL_SEARCH,
        ..Options::default()
    };
    let check = ffi::estimate(&[reference], &[corrected], &[(0, 0)], options).ok()?;
    let worst = check
        .stretches
        .iter()
        .map(|s| s.offset)
        .max_by(|a, b| a.abs().total_cmp(&b.abs()))?;
    Some(Residual { offset: worst })
}

/// Linear interpolation at `t`, holding the end values outside the range.
fn interpolate(time: &[f64], value: &[f64], t: f64, hint: &mut usize) -> f64 {
    if t <= time[0] {
        return value[0];
    }
    let last = time.len() - 1;
    if t >= time[last] {
        return value[last];
    }
    while *hint + 1 < last && time[*hint + 1] < t {
        *hint += 1;
    }
    while *hint > 0 && time[*hint] >= t {
        *hint -= 1;
    }
    let (t0, t1) = (time[*hint], time[*hint + 1]);
    value[*hint] + (value[*hint + 1] - value[*hint]) * (t - t0) / (t1 - t0)
}

/// Correlation of the best pair at every time shift across the search range.
/// The grid is placed so that the estimated offset is one of the shifts.
fn lag_curve(r: &Prepared, o: &Prepared, max_offset: f64, found: f64) -> LagCurve {
    let empty = LagCurve {
        points: Vec::new(),
        at_peak: f64::NAN,
        elsewhere: f64::NAN,
    };
    let lo = r.time[0].max(o.time[0]);
    let hi = r.time[r.time.len() - 1].min(o.time[o.time.len() - 1]);
    if hi.partial_cmp(&lo) != Some(Ordering::Greater) {
        return empty;
    }
    let slow = median_step(&r.time)
        .max(median_step(&o.time))
        .max(f64::MIN_POSITIVE);
    let range = max_offset.max(found.abs() * 1.5);
    let grid = (CURVE_STEPS * slow)
        .max((hi - lo) / CURVE_CELLS)
        .max(2.0 * range / CURVE_LAGS);
    let cells = ((hi - lo) / grid).floor() as usize;
    if cells < 32 {
        return empty;
    }
    // The other file's grid is moved by `shift` so that lag `-nearest` is exactly `found`.
    let nearest = (-found / grid).round();
    let shift = -found - nearest * grid;
    let differences = |s: &Prepared, moved: f64| -> Vec<f64> {
        let mut hint = 0;
        let mut previous = interpolate(&s.time, &s.value, lo + moved, &mut hint);
        (1..=cells)
            .map(|i| {
                let v = interpolate(&s.time, &s.value, lo + moved + grid * i as f64, &mut hint);
                let d = v - previous;
                previous = v;
                d
            })
            .collect()
    };
    let (dx, dy) = (differences(r, 0.0), differences(o, shift));
    let reach = (range / grid).floor() as i32;
    let mut points = Vec::new();
    for lag in -reach..=reach {
        if let Some(c) = ffi::correlation_lag(&dx, &dy, lag) {
            points.push((-(f64::from(lag) * grid + shift), c));
        }
    }
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    let at_peak = points
        .iter()
        .min_by(|a, b| (a.0 - found).abs().total_cmp(&(b.0 - found).abs()))
        .map_or(f64::NAN, |p| p.1);
    let elsewhere = points
        .iter()
        .filter(|p| (p.0 - found).abs() > 3.0 * grid)
        .map(|p| p.1)
        .fold(f64::NAN, f64::max);
    LagCurve {
        points,
        at_peak,
        elsewhere,
    }
}

fn normalise(v: &[f64]) -> Vec<f64> {
    let n = v.len() as f64;
    let mean = v.iter().sum::<f64>() / n;
    let sd = (v.iter().map(|x| (x - mean) * (x - mean)).sum::<f64>() / n).sqrt();
    let sd = if sd > 0.0 { sd } else { 1.0 };
    v.iter().map(|x| (x - mean) / sd).collect()
}

fn thin<T: Copy>(v: &[T], limit: usize) -> Vec<T> {
    let stride = v.len().div_ceil(limit.max(1)).max(1);
    v.iter().step_by(stride).copied().collect()
}

/// An excerpt of the best pair, at the busiest place of the first stretch of
/// the reference signal, normalised so that signals in different units overlay.
fn overlay(r: &Prepared, o: &Prepared, estimate: &Estimate) -> Option<Overlay> {
    let first = estimate.stretches.first()?;
    let offset = first.offset;
    let slow = median_step(&r.time).max(median_step(&o.time));
    let width = (EXCERPT_OFFSETS * offset.abs()).max(EXCERPT_STEPS * slow);
    let (lo, hi) = (first.start_reference, first.end_reference);
    if (hi - lo).partial_cmp(&(2.0 * width)) != Some(Ordering::Greater) {
        return None;
    }
    let activity = |t0: f64| -> f64 {
        let a = r.time.partition_point(|&t| t < t0);
        let b = r.time.partition_point(|&t| t < t0 + width);
        r.value[a..b.max(a)]
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .sum()
    };
    let mut best = (lo + width / 2.0, f64::MIN);
    for k in 0..EXCERPT_CANDIDATES {
        let t0 =
            lo + (hi - lo - 2.0 * width) * k as f64 / (EXCERPT_CANDIDATES - 1) as f64 + width / 2.0;
        let a = activity(t0);
        if a > best.1 {
            best = (t0, a);
        }
    }
    let (t0, t1) = (best.0, best.0 + width);
    let ra = r.time.partition_point(|&t| t < t0);
    let rb = r.time.partition_point(|&t| t < t1);
    let mapped = ffi::map_times(&o.time, &estimate.segments).ok()?;
    let oa = mapped.partition_point(|&t| t < t0);
    let ob = mapped.partition_point(|&t| t < t1);
    if rb < ra + 8 || ob < oa + 8 {
        return None;
    }
    Some(Overlay {
        reference_name: r.name.clone(),
        other_name: o.name.clone(),
        reference_x: thin(&r.time[ra..rb], EXCERPT_POINTS),
        reference_y: thin(&normalise(&r.value[ra..rb]), EXCERPT_POINTS),
        before_x: thin(&o.time[oa..ob], EXCERPT_POINTS),
        after_x: thin(&mapped[oa..ob], EXCERPT_POINTS),
        other_y: thin(&normalise(&o.value[oa..ob]), EXCERPT_POINTS),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolation_holds_the_ends_and_is_linear_inside() {
        let t = [0.0, 10.0, 20.0];
        let v = [0.0, 10.0, 0.0];
        let mut hint = 0;
        assert_eq!(interpolate(&t, &v, -5.0, &mut hint), 0.0);
        assert_eq!(interpolate(&t, &v, 5.0, &mut hint), 5.0);
        assert_eq!(interpolate(&t, &v, 15.0, &mut hint), 5.0);
        assert_eq!(interpolate(&t, &v, 5.0, &mut hint), 5.0);
        assert_eq!(interpolate(&t, &v, 99.0, &mut hint), 0.0);
    }

    #[test]
    fn normalise_gives_zero_mean_and_unit_spread() {
        let n = normalise(&[1.0, 2.0, 3.0, 4.0]);
        assert!(n.iter().sum::<f64>().abs() < 1e-12);
        let flat = normalise(&[5.0, 5.0, 5.0]);
        assert!(flat.iter().all(|&x| x == 0.0));
    }

    #[test]
    fn a_jump_start_snaps_into_the_gap_it_left() {
        let mut times: Vec<f64> = (0..100).map(f64::from).collect();
        for t in times.iter_mut().skip(50) {
            *t += 40.0;
        }
        let stretch = |step| Stretch {
            start_reference: 0.0,
            end_reference: 0.0,
            offset: 0.0,
            drift_per_day: 0.0,
            drift_low: 0.0,
            drift_high: 0.0,
            scatter: 0.0,
            step,
            drift_significant: false,
            timezone_like: false,
            step_timezone_like: false,
            windows: 0,
        };
        let segment = |start| Segment {
            start,
            origin: 0.0,
            correction: 0.0,
            drift: 0.0,
        };
        let mut segments = [segment(f64::MIN), segment(52.0)];
        snap_to_gaps(&mut segments, &[stretch(0.0), stretch(-40.0)], &times);
        assert_eq!(segments[1].start, 90.0);
        // Without a gap near it, a start stays where it was.
        let even: Vec<f64> = (0..100).map(f64::from).collect();
        let mut segments = [segment(f64::MIN), segment(52.0)];
        snap_to_gaps(&mut segments, &[stretch(0.0), stretch(-40.0)], &even);
        assert_eq!(segments[1].start, 52.0);
    }

    #[test]
    fn thin_keeps_the_first_point_and_the_limit() {
        let v: Vec<f64> = (0..5000).map(f64::from).collect();
        let t = thin(&v, 1200);
        assert!(t.len() <= 1200 && t[0] == 0.0);
    }
}
