//! The demo: two recordings of one imagined plant with a planted clock error,
//! and a third recording of another plant that must be refused.
//!
//! A historian samples 20 signals every 5 s; a controller samples 8 every 1 s,
//! three of them the same physical signals under other names. Over two days the
//! controller's clock is 192.4 s behind and loses 2.0 s per day. With `jump` it
//! is also set 40 s forward half-way. Everything is seeded.

use crate::analyze::Analysis;
use crate::json::Json;
use crate::words;
use plantbench::table::format_timestamp;
use std::fs::OpenOptions;
use std::io::{BufWriter, Write};
use std::path::Path;

pub const HISTORIAN: &str = "clockmend-demo-historian.csv";
pub const PLC: &str = "clockmend-demo-plc.csv";
pub const UNRELATED: &str = "clockmend-demo-unrelated.csv";

/// Midnight-free start: 2026-03-09 06:00:00 UTC.
const START: f64 = 1_773_036_000.0;
const SECONDS: usize = 172_800;
const DAY: f64 = 86_400.0;
const OFFSET: f64 = 192.4;
const DRIFT_PER_DAY: f64 = 2.0;
const JUMP_AT: f64 = 86_400.0;
const JUMP_SIZE: f64 = -40.0;
const SHARED: usize = 3;

const HISTORIAN_TAGS: [&str; 20] = [
    "FT101_flow",
    "TT102_temp",
    "PT103_press",
    "LT104_level",
    "FT105_flow",
    "TT106_temp",
    "PT107_press",
    "AT108_ph",
    "FT109_flow",
    "LT110_level",
    "TT111_temp",
    "PT112_press",
    "SC113_speed",
    "ZT114_position",
    "FT115_flow",
    "TT116_temp",
    "LT117_level",
    "PT118_press",
    "AT119_cond",
    "SC120_speed",
];
const PLC_TAGS: [&str; 8] = [
    "PLC_FLOW_A",
    "PLC_TEMP_B",
    "PLC_PRESS_C",
    "MOTOR_CURRENT",
    "TANK_LEVEL",
    "VALVE_POS",
    "BOILER_TEMP",
    "LINE_SPEED",
];
const UNRELATED_TAGS: [&str; 4] = ["AMBIENT_TEMP", "COOLING_FLOW", "FAN_SPEED", "BASIN_LEVEL"];

/// What was built into the files.
pub struct Planted {
    pub offset: f64,
    pub drift_per_day: f64,
    /// Time on the controller's clock after the set, and the change of the correction.
    pub jump: Option<(f64, f64)>,
}

struct Noise(u32);

impl Noise {
    /// Uniform in [-0.5, 0.5).
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        f64::from(self.0 >> 8) / 16_777_216.0 - 0.5
    }
}

fn ar_series(n: usize, a: f64, seed: u32) -> Vec<f64> {
    let mut noise = Noise(seed);
    let mut out = Vec::with_capacity(n);
    let mut previous = 0.0;
    for i in 0..n {
        let v = if i == 0 { 0.0 } else { a * previous } + noise.next();
        out.push(v);
        previous = v;
    }
    out
}

/// Reference minus other clock at reference time `t` seconds after the start.
fn correction(t: f64, jump: bool) -> f64 {
    let mut c = OFFSET + DRIFT_PER_DAY / DAY * t;
    if jump && t >= JUMP_AT {
        c += JUMP_SIZE;
    }
    c
}

fn create(dir: &Path, name: &str) -> Result<BufWriter<std::fs::File>, String> {
    let path = dir.join(name);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map(BufWriter::new)
        .map_err(|e| format!("cannot create {}: {e}", path.display()))
}

fn write_table(
    mut out: BufWriter<std::fs::File>,
    names: &[&str],
    times: &[f64],
    columns: &[Vec<f64>],
) -> std::io::Result<()> {
    write!(out, "timestamp")?;
    for n in names {
        write!(out, ",{n}")?;
    }
    writeln!(out)?;
    for (i, &t) in times.iter().enumerate() {
        write!(out, "{}", format_timestamp(t))?;
        for c in columns {
            write!(out, ",{:.3}", c[i])?;
        }
        writeln!(out)?;
    }
    out.flush()
}

/// Write the three demo files into `dir`; none may exist yet.
pub fn write_files(dir: &Path, jump: bool) -> Result<Planted, String> {
    for name in [HISTORIAN, PLC, UNRELATED] {
        if dir.join(name).exists() {
            return Err(format!(
                "{name} already exists here; remove it or run the demo in another folder, because clockmend never overwrites a file"
            ));
        }
    }
    let hist_n = SECONDS / 5 + 1;
    let plc_n = SECONDS + 1;
    let base: Vec<Vec<f64>> = (0..SHARED)
        .map(|m| ar_series(plc_n, 0.9 - 0.04 * m as f64, 500 + m as u32))
        .collect();
    let mut own = Noise(9001);
    let scale = |k: usize| 4.0 + k as f64;
    let level = |k: usize| 20.0 + 10.0 * k as f64;

    let hist_times: Vec<f64> = (0..hist_n).map(|i| START + 5.0 * i as f64).collect();
    let mut hist_cols = Vec::new();
    for k in 0..HISTORIAN_TAGS.len() {
        let col: Vec<f64> = if let Some(shared) = base.get(k) {
            (0..hist_n)
                .map(|i| level(k) + scale(k) * (shared[5 * i] + 0.003 * own.next()))
                .collect()
        } else {
            ar_series(hist_n, 0.8 + 0.01 * k as f64, 1000 + k as u32)
                .into_iter()
                .map(|x| level(k) + scale(k) * x)
                .collect()
        };
        hist_cols.push(col);
    }
    let plc_times: Vec<f64> = (0..plc_n)
        .map(|j| START + j as f64 - correction(j as f64, jump))
        .collect();
    let mut plc_cols = Vec::new();
    for k in 0..PLC_TAGS.len() {
        let col: Vec<f64> = if let Some(shared) = base.get(k) {
            (0..plc_n)
                .map(|j| 100.0 + 2.0 * scale(k) * (shared[j] + 0.003 * own.next()))
                .collect()
        } else {
            ar_series(plc_n, 0.85 + 0.01 * k as f64, 2000 + k as u32)
                .into_iter()
                .map(|x| level(k) + scale(k) * x)
                .collect()
        };
        plc_cols.push(col);
    }
    let unrelated_cols: Vec<Vec<f64>> = (0..UNRELATED_TAGS.len())
        .map(|k| {
            ar_series(hist_n, 0.9 - 0.02 * k as f64, 3000 + k as u32)
                .into_iter()
                .map(|x| 50.0 + 5.0 * x)
                .collect()
        })
        .collect();

    let describe = |name: &str, e: std::io::Error| format!("cannot write {name}: {e}");
    write_table(
        create(dir, HISTORIAN)?,
        &HISTORIAN_TAGS,
        &hist_times,
        &hist_cols,
    )
    .map_err(|e| describe(HISTORIAN, e))?;
    write_table(create(dir, PLC)?, &PLC_TAGS, &plc_times, &plc_cols)
        .map_err(|e| describe(PLC, e))?;
    write_table(
        create(dir, UNRELATED)?,
        &UNRELATED_TAGS,
        &hist_times,
        &unrelated_cols,
    )
    .map_err(|e| describe(UNRELATED, e))?;

    let jump_truth = jump.then(|| (START + JUMP_AT - correction(JUMP_AT, true), JUMP_SIZE));
    Ok(Planted {
        offset: OFFSET,
        drift_per_day: DRIFT_PER_DAY,
        jump: jump_truth,
    })
}

/// Planted truth set beside what was found, for the terminal.
pub fn compare(p: &Planted, a: &Analysis) -> Vec<String> {
    let first = &a.estimate.stretches[0];
    let found_drift = if first.drift_significant {
        first.drift_per_day
    } else {
        0.0
    };
    let mut lines = vec![
        format!(
            "Offset: planted {}, found {} (difference {})",
            words::duration(p.offset),
            words::duration(first.offset),
            words::duration(first.offset - p.offset)
        ),
        format!(
            "Drift: planted {}, found {} (difference {})",
            words::drift(p.drift_per_day),
            words::drift(found_drift),
            words::drift(found_drift - p.drift_per_day)
        ),
    ];
    if let Some((time, size)) = p.jump {
        let found = a
            .estimate
            .stretches
            .iter()
            .zip(&a.estimate.segments)
            .skip(1)
            .max_by(|x, y| x.0.step.abs().total_cmp(&y.0.step.abs()));
        lines.push(match found {
            Some((s, seg)) => format!(
                "Clock set: planted at {} on the PLC clock, {} forward; found at {}, {}",
                format_timestamp(time),
                words::duration(size),
                format_timestamp(seg.start),
                words::duration(s.step)
            ),
            None => format!(
                "Clock set: planted at {}, not found",
                format_timestamp(time)
            ),
        });
    }
    lines
}

/// The planted truth and the differences, for `--json`.
pub fn planted_json(p: &Planted, a: &Analysis) -> Json {
    let first = &a.estimate.stretches[0];
    let found_drift = if first.drift_significant {
        first.drift_per_day
    } else {
        0.0
    };
    let mut fields = vec![
        ("offset_s", Json::Num(p.offset)),
        ("offset_error_s", Json::Num(first.offset - p.offset)),
        ("drift_s_per_day", Json::Num(p.drift_per_day)),
        (
            "drift_error_s_per_day",
            Json::Num(found_drift - p.drift_per_day),
        ),
    ];
    if let Some((time, size)) = p.jump {
        let found = a
            .estimate
            .stretches
            .iter()
            .zip(&a.estimate.segments)
            .skip(1)
            .max_by(|x, y| x.0.step.abs().total_cmp(&y.0.step.abs()));
        fields.push(("jump_time_other_clock_unix", Json::Num(time)));
        fields.push(("jump_size_s", Json::Num(size)));
        fields.push((
            "jump_time_error_s",
            found.map_or(Json::Null, |(_, seg)| Json::Num(seg.start - time)),
        ));
        fields.push((
            "jump_size_error_s",
            found.map_or(Json::Null, |(s, _)| Json::Num(s.step - size)),
        ));
    }
    Json::Obj(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_correction_matches_the_plant() {
        assert!((correction(0.0, false) - 192.4).abs() < 1e-12);
        assert!((correction(DAY, false) - 194.4).abs() < 1e-9);
        assert!((correction(JUMP_AT, true) - (194.4 - 40.0)).abs() < 1e-9);
    }

    #[test]
    fn noise_is_seeded() {
        assert_eq!(ar_series(5, 0.9, 7), ar_series(5, 0.9, 7));
        assert_ne!(ar_series(5, 0.9, 7), ar_series(5, 0.9, 8));
    }
}
