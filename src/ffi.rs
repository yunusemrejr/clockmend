//! Every `unsafe` block of clockmend lives in this file. The C core and the C++
//! estimator are reached through safe wrappers that check lengths first.

use std::ffi::{c_char, c_int, CString};
use std::fmt;

/// Capacities the C++ estimator requires from the caller.
const MAX_WINDOWS: usize = 24;
const MAX_SEGMENTS: usize = 8;

const CM_OK: c_int = 0;
const CM_ERR_ARGUMENT: c_int = 1;
const CM_ERR_DATA: c_int = 2;
const CM_ERR_FLAT: c_int = 3;
const CM_ERR_NO_OVERLAP: c_int = 4;
const CM_ERR_NO_MATCH: c_int = 5;
const CM_ERR_CAPACITY: c_int = 6;
const CM_ERR_MEMORY: c_int = 7;
const CM_ERR_NO_PEAK: c_int = 8;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CmSegment {
    start: f64,
    origin: f64,
    correction: f64,
    drift: f64,
}

#[repr(C)]
struct CmSeries {
    name: *const c_char,
    time: *const f64,
    value: *const f64,
    count: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CmPair {
    reference: usize,
    other: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CmWindow {
    time: f64,
    offset: f64,
    peak: f64,
    used: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CmPairResult {
    reference: usize,
    other: usize,
    offset: f64,
    drift_per_day: f64,
    scatter: f64,
    peak: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CmOptions {
    max_offset: f64,
    min_peak: f64,
    ambiguity_margin: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CmSegmentInfo {
    start_reference: f64,
    end_reference: f64,
    offset: f64,
    drift_per_day: f64,
    drift_low: f64,
    drift_high: f64,
    scatter: f64,
    step: f64,
    drift_significant: c_int,
    timezone_like: c_int,
    step_timezone_like: c_int,
    windows: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CmResult {
    origin: f64,
    offset: f64,
    drift_per_day: f64,
    drift_low: f64,
    drift_high: f64,
    scatter: f64,
    peak: f64,
    jump_time: f64,
    jump_size: f64,
    has_jump: c_int,
    drift_significant: c_int,
    timezone_like: c_int,
    disagreement: c_int,
    pair_count: usize,
    window_count: usize,
    segment_count: usize,
    jump_count: usize,
    segment_info: [CmSegmentInfo; MAX_SEGMENTS],
}

extern "C" {
    fn cm_map_time(time: f64, segments: *const CmSegment, count: usize, out: *mut f64) -> c_int;
    fn cm_correlation_lag(
        x: *const f64,
        y: *const f64,
        n: usize,
        lag: c_int,
        out: *mut f64,
    ) -> c_int;
    fn cm_default_options(out: *mut CmOptions);
    #[allow(clippy::too_many_arguments)]
    fn cm_estimate(
        reference: *const CmSeries,
        reference_count: usize,
        other: *const CmSeries,
        other_count: usize,
        pairs: *const CmPair,
        pair_count: usize,
        options: *const CmOptions,
        pair_output: *mut CmPairResult,
        pair_capacity: usize,
        windows: *mut CmWindow,
        window_capacity: usize,
        segments: *mut CmSegment,
        segment_capacity: usize,
        result: *mut CmResult,
    ) -> c_int;
}

/// Why the estimator gave no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The input does not hold what the estimator needs (named in the text).
    Input(String),
    /// The two files share no period.
    NoOverlap,
    /// No signal moves alike in both files.
    NoMatch,
    /// Signals match at many lags equally well: only a slow shared trend.
    NoPeak,
    /// Anything else the estimator reported.
    Internal(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::Input(m) | Failure::Internal(m) => f.write_str(m),
            Failure::NoOverlap => f.write_str("the two files do not cover a common period"),
            Failure::NoMatch => f.write_str("no signal moves alike in both files"),
            Failure::NoPeak => f.write_str(
                "the signals only share a slow trend, which fits at every time shift alike",
            ),
        }
    }
}

fn failure(code: c_int) -> Failure {
    match code {
        CM_ERR_ARGUMENT => Failure::Input("a pair or an option is out of range".into()),
        CM_ERR_DATA => Failure::Input(
            "a series has fewer than two samples, a value that is not a finite number, or timestamps that do not increase".into(),
        ),
        CM_ERR_FLAT => Failure::NoMatch,
        CM_ERR_NO_OVERLAP => Failure::NoOverlap,
        CM_ERR_NO_MATCH => Failure::NoMatch,
        CM_ERR_NO_PEAK => Failure::NoPeak,
        CM_ERR_CAPACITY => Failure::Internal("internal buffers were too small".into()),
        CM_ERR_MEMORY => Failure::Internal("out of memory".into()),
        other => Failure::Internal(format!("unknown estimator status {other}")),
    }
}

/// One signal: a name and its samples, times in seconds.
pub struct Series<'a> {
    pub name: &'a str,
    pub time: &'a [f64],
    pub value: &'a [f64],
}

/// Search limits handed to the estimator.
#[derive(Clone, Copy)]
pub struct Options {
    pub max_offset: f64,
    pub min_peak: f64,
    pub ambiguity_margin: f64,
}

impl Default for Options {
    fn default() -> Self {
        let mut raw = CmOptions::default();
        // SAFETY: `raw` is a valid, writable CmOptions.
        unsafe { cm_default_options(&mut raw) };
        Options {
            max_offset: raw.max_offset,
            min_peak: raw.min_peak,
            ambiguity_margin: raw.ambiguity_margin,
        }
    }
}

/// A pair of signals the estimator used.
#[derive(Clone, Debug)]
pub struct PairResult {
    pub reference: usize,
    pub other: usize,
    pub offset: f64,
    pub drift_per_day: f64,
    pub scatter: f64,
    pub peak: f64,
}

/// One time window of the lead pair: its centre on the reference clock, the
/// offset measured there, the correlation, and whether a fit used it.
#[derive(Clone, Debug)]
pub struct Window {
    pub time: f64,
    pub offset: f64,
    pub peak: f64,
    pub used: bool,
}

/// One stretch of constant drift between two clock jumps.
#[derive(Clone, Debug)]
pub struct Stretch {
    pub start_reference: f64,
    pub end_reference: f64,
    pub offset: f64,
    pub drift_per_day: f64,
    pub drift_low: f64,
    pub drift_high: f64,
    pub scatter: f64,
    pub step: f64,
    pub drift_significant: bool,
    pub timezone_like: bool,
    pub step_timezone_like: bool,
    pub windows: usize,
}

/// The mapping of one stretch, on the other file's clock.
#[derive(Clone, Copy, Debug)]
pub struct Segment {
    pub start: f64,
    pub origin: f64,
    pub correction: f64,
    pub drift: f64,
}

/// Everything the estimator returns for one pair of files.
#[derive(Clone, Debug)]
pub struct Estimate {
    pub origin: f64,
    pub peak: f64,
    pub disagreement: bool,
    pub pairs: Vec<PairResult>,
    pub windows: Vec<Window>,
    pub stretches: Vec<Stretch>,
    pub segments: Vec<Segment>,
}

/// Find the offset, drift and clock jumps of `other` against `reference`.
/// `pairs` holds (reference index, other index) and may be empty for
/// automatic pairing.
pub fn estimate(
    reference: &[Series],
    other: &[Series],
    pairs: &[(usize, usize)],
    options: Options,
) -> Result<Estimate, Failure> {
    if reference.is_empty() || other.is_empty() {
        return Err(Failure::Input("a file has no signals".into()));
    }
    for s in reference.iter().chain(other.iter()) {
        if s.time.len() != s.value.len() {
            return Err(Failure::Input(format!(
                "signal {}: {} timestamps but {} values",
                s.name,
                s.time.len(),
                s.value.len()
            )));
        }
    }
    if pairs
        .iter()
        .any(|&(r, o)| r >= reference.len() || o >= other.len())
    {
        return Err(Failure::Input(
            "a pair names a signal that is not there".into(),
        ));
    }
    let name_store = |list: &[Series]| -> Vec<CString> {
        list.iter()
            .map(|s| CString::new(s.name.replace('\0', " ")).unwrap_or_default())
            .collect()
    };
    let reference_names = name_store(reference);
    let other_names = name_store(other);
    let raw = |list: &[Series], names: &[CString]| -> Vec<CmSeries> {
        list.iter()
            .zip(names)
            .map(|(s, n)| CmSeries {
                name: n.as_ptr(),
                time: s.time.as_ptr(),
                value: s.value.as_ptr(),
                count: s.time.len(),
            })
            .collect()
    };
    let raw_reference = raw(reference, &reference_names);
    let raw_other = raw(other, &other_names);
    let raw_pairs: Vec<CmPair> = pairs
        .iter()
        .map(|&(reference, other)| CmPair { reference, other })
        .collect();
    let raw_options = CmOptions {
        max_offset: options.max_offset,
        min_peak: options.min_peak,
        ambiguity_margin: options.ambiguity_margin,
    };
    let pair_capacity = other.len().max(pairs.len()).max(1);
    let mut pair_output = vec![CmPairResult::default(); pair_capacity];
    let mut windows = [CmWindow::default(); MAX_WINDOWS];
    let mut segments = [CmSegment::default(); MAX_SEGMENTS];
    let mut result = CmResult::default();
    // SAFETY: every pointer comes from a slice or array that outlives the call
    // and whose length is passed alongside; the series pointers stay valid
    // because `reference`, `other` and the CString names are borrowed until the
    // call returns, and the estimator keeps none of them.
    let status = unsafe {
        cm_estimate(
            raw_reference.as_ptr(),
            raw_reference.len(),
            raw_other.as_ptr(),
            raw_other.len(),
            if raw_pairs.is_empty() {
                std::ptr::null()
            } else {
                raw_pairs.as_ptr()
            },
            raw_pairs.len(),
            &raw_options,
            pair_output.as_mut_ptr(),
            pair_output.len(),
            windows.as_mut_ptr(),
            windows.len(),
            segments.as_mut_ptr(),
            segments.len(),
            &mut result,
        )
    };
    if status != CM_OK {
        return Err(failure(status));
    }
    let segment_count = result.segment_count.min(MAX_SEGMENTS);
    let pair_count = result.pair_count.min(pair_capacity);
    let window_count = result.window_count.min(MAX_WINDOWS);
    Ok(Estimate {
        origin: result.origin,
        peak: result.peak,
        disagreement: result.disagreement != 0,
        pairs: pair_output[..pair_count]
            .iter()
            .map(|p| PairResult {
                reference: p.reference,
                other: p.other,
                offset: p.offset,
                drift_per_day: p.drift_per_day,
                scatter: p.scatter,
                peak: p.peak,
            })
            .collect(),
        windows: windows[..window_count]
            .iter()
            .map(|w| Window {
                time: w.time,
                offset: w.offset,
                peak: w.peak,
                used: w.used != 0,
            })
            .collect(),
        stretches: result.segment_info[..segment_count]
            .iter()
            .map(|s| Stretch {
                start_reference: s.start_reference,
                end_reference: s.end_reference,
                offset: s.offset,
                drift_per_day: s.drift_per_day,
                drift_low: s.drift_low,
                drift_high: s.drift_high,
                scatter: s.scatter,
                step: s.step,
                drift_significant: s.drift_significant != 0,
                timezone_like: s.timezone_like != 0,
                step_timezone_like: s.step_timezone_like != 0,
                windows: s.windows,
            })
            .collect(),
        segments: segments[..segment_count]
            .iter()
            .map(|s| Segment {
                start: s.start,
                origin: s.origin,
                correction: s.correction,
                drift: s.drift,
            })
            .collect(),
    })
}

/// Map many timestamps of the other file onto the reference clock.
pub fn map_times(times: &[f64], segments: &[Segment]) -> Result<Vec<f64>, Failure> {
    if segments.is_empty() {
        return Err(Failure::Input("no mapping segments".into()));
    }
    let raw: Vec<CmSegment> = segments
        .iter()
        .map(|s| CmSegment {
            start: s.start,
            origin: s.origin,
            correction: s.correction,
            drift: s.drift,
        })
        .collect();
    let mut mapped = Vec::with_capacity(times.len());
    for &time in times {
        let mut out = 0.0;
        // SAFETY: `raw` holds `raw.len()` segments and `out` is a writable f64.
        let status = unsafe { cm_map_time(time, raw.as_ptr(), raw.len(), &mut out) };
        if status != CM_OK {
            return Err(failure(status));
        }
        mapped.push(out);
    }
    Ok(mapped)
}

/// Correlation of `x[i]` with `y[i + lag]` over the indices both have, or
/// `None` when the overlap is too short or one side is flat.
pub fn correlation_lag(x: &[f64], y: &[f64], lag: i32) -> Option<f64> {
    if x.len() != y.len() {
        return None;
    }
    let mut out = 0.0;
    // SAFETY: both slices hold `x.len()` elements and `out` is a writable f64.
    let status = unsafe { cm_correlation_lag(x.as_ptr(), y.as_ptr(), x.len(), lag, &mut out) };
    (status == CM_OK).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapping_adds_correction_and_drift() {
        let segment = Segment {
            start: f64::MIN,
            origin: 100.0,
            correction: 10.0,
            drift: 0.001,
        };
        let mapped = map_times(&[200.0], &[segment]).unwrap()[0];
        assert!((mapped - (200.0 + 10.0 + 0.1)).abs() < 1e-9);
    }

    #[test]
    fn mapping_switches_at_a_segment_start() {
        let first = Segment {
            start: f64::MIN,
            origin: 0.0,
            correction: 5.0,
            drift: 0.0,
        };
        let second = Segment {
            start: 1000.0,
            origin: 1000.0,
            correction: -20.0,
            drift: 0.0,
        };
        assert_eq!(map_times(&[999.0], &[first, second]).unwrap()[0], 1004.0);
        assert_eq!(map_times(&[1000.0], &[first, second]).unwrap()[0], 980.0);
    }

    #[test]
    fn mapping_refuses_bad_input() {
        assert!(map_times(
            &[f64::NAN],
            &[Segment {
                start: 0.0,
                origin: 0.0,
                correction: 0.0,
                drift: 0.0
            }]
        )
        .is_err());
        assert!(map_times(&[1.0], &[]).is_err());
    }

    #[test]
    fn estimate_checks_lengths_before_the_call() {
        let time = [0.0, 1.0, 2.0];
        let value = [0.0, 1.0];
        let s = Series {
            name: "a",
            time: &time,
            value: &value,
        };
        let t = Series {
            name: "a",
            time: &time,
            value: &time,
        };
        assert!(matches!(
            estimate(&[s], &[t], &[], Options::default()),
            Err(Failure::Input(_))
        ));
    }

    #[test]
    fn lag_correlation_finds_the_shift() {
        let x: Vec<f64> = (0..200u64).map(|i| (i * i * 7919 % 1009) as f64).collect();
        let y: Vec<f64> = (0..200u64)
            .map(|i| ((i + 3) * (i + 3) * 7919 % 1009) as f64)
            .collect();
        // y[i] equals x[i + 3], so x[i] pairs with y[i - 3].
        let at_shift = correlation_lag(&x, &y, -3).unwrap();
        assert!(at_shift > 0.999);
        assert!(correlation_lag(&x, &y, 40).unwrap() < 0.9);
        assert!(correlation_lag(&x, &y[..10], 0).is_none());
    }

    #[test]
    fn default_options_match_the_kernel() {
        let o = Options::default();
        assert_eq!(o.max_offset, 7200.0);
        assert_eq!(o.min_peak, 0.6);
    }
}
