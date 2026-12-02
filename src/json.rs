//! The machine-readable result. Same input, same bytes: no clock reading and
//! no path of the run goes in, only file names and numbers.

use crate::analyze::{Analysis, FileSummary, Outcome};
use crate::words;

pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Int(usize),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(&'static str, Json)>),
}

fn escape(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

impl Json {
    pub fn text(s: &str) -> Json {
        Json::Str(s.to_string())
    }

    /// Pretty-printed with two spaces, one value per line, ending in a newline.
    pub fn render(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0);
        out.push('\n');
        out
    }

    fn write(&self, out: &mut String, depth: usize) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Int(n) => out.push_str(&n.to_string()),
            Json::Num(x) => {
                let r = (x * 1e6).round() / 1e6;
                if !r.is_finite() {
                    out.push_str("null");
                } else if r == 0.0 {
                    out.push('0');
                } else {
                    out.push_str(&format!("{r}"));
                }
            }
            Json::Str(s) => escape(s, out),
            Json::Arr(items) if items.is_empty() => out.push_str("[]"),
            Json::Arr(items) => {
                out.push_str("[\n");
                for (i, item) in items.iter().enumerate() {
                    out.push_str(&"  ".repeat(depth + 1));
                    item.write(out, depth + 1);
                    out.push_str(if i + 1 < items.len() { ",\n" } else { "\n" });
                }
                out.push_str(&"  ".repeat(depth));
                out.push(']');
            }
            Json::Obj(fields) => {
                out.push_str("{\n");
                for (i, (key, value)) in fields.iter().enumerate() {
                    out.push_str(&"  ".repeat(depth + 1));
                    escape(key, out);
                    out.push_str(": ");
                    value.write(out, depth + 1);
                    out.push_str(if i + 1 < fields.len() { ",\n" } else { "\n" });
                }
                out.push_str(&"  ".repeat(depth));
                out.push('}');
            }
        }
    }
}

fn file(f: &FileSummary) -> Json {
    Json::Obj(vec![
        ("file", Json::text(&f.name)),
        ("signals", Json::Int(f.signals)),
        ("rows", Json::Int(f.rows)),
        ("start_unix", Json::Num(f.start)),
        ("end_unix", Json::Num(f.end)),
        ("sample_step_s", Json::Num(f.step)),
    ])
}

fn aligned(a: &Analysis) -> Vec<(&'static str, Json)> {
    let first = &a.estimate.stretches[0];
    let stretches = a
        .estimate
        .stretches
        .iter()
        .zip(&a.estimate.segments)
        .enumerate()
        .map(|(k, (s, seg))| {
            Json::Obj(vec![
                ("index", Json::Int(k + 1)),
                (
                    "starts_on_reference_clock_unix",
                    Json::Num(s.start_reference),
                ),
                ("ends_on_reference_clock_unix", Json::Num(s.end_reference)),
                (
                    "starts_on_other_clock_unix",
                    if k == 0 {
                        Json::Null
                    } else {
                        Json::Num(seg.start)
                    },
                ),
                ("offset_s", Json::Num(s.offset)),
                (
                    "drift_s_per_day",
                    Json::Num(if s.drift_significant {
                        s.drift_per_day
                    } else {
                        0.0
                    }),
                ),
                ("drift_low_s_per_day", Json::Num(s.drift_low)),
                ("drift_high_s_per_day", Json::Num(s.drift_high)),
                ("drift_significant", Json::Bool(s.drift_significant)),
                ("scatter_s", Json::Num(s.scatter)),
                (
                    "jump_size_s",
                    if k == 0 {
                        Json::Null
                    } else {
                        Json::Num(s.step)
                    },
                ),
                ("jump_timezone_like", Json::Bool(s.step_timezone_like)),
                ("windows", Json::Int(s.windows)),
                ("timezone_like", Json::Bool(s.timezone_like)),
            ])
        })
        .collect();
    let mapping = a
        .estimate
        .segments
        .iter()
        .map(|s| {
            Json::Obj(vec![
                (
                    "from_other_clock_unix",
                    if s.start < -1e300 {
                        Json::Null
                    } else {
                        Json::Num(s.start)
                    },
                ),
                ("origin_other_clock_unix", Json::Num(s.origin)),
                ("add_s", Json::Num(s.correction)),
                ("add_per_second_elapsed", Json::Num(s.drift)),
            ])
        })
        .collect();
    let pairs = a
        .pairs
        .iter()
        .map(|p| {
            Json::Obj(vec![
                ("reference_signal", Json::text(&p.reference)),
                ("other_signal", Json::text(&p.other)),
                ("offset_s", Json::Num(p.offset)),
                ("drift_s_per_day", Json::Num(p.drift_per_day)),
                ("scatter_s", Json::Num(p.scatter)),
                ("correlation", Json::Num(p.peak)),
            ])
        })
        .collect();
    let windows = a
        .estimate
        .windows
        .iter()
        .map(|w| {
            Json::Obj(vec![
                ("time_unix", Json::Num(w.time)),
                ("offset_s", Json::Num(w.offset)),
                ("correlation", Json::Num(w.peak)),
                ("used_in_fit", Json::Bool(w.used)),
            ])
        })
        .collect();
    vec![
        ("outcome", Json::text("aligned")),
        ("verdict", Json::Str(a.verdict.clone())),
        ("offset_s", Json::Num(first.offset)),
        ("offset_text", Json::Str(words::duration(first.offset))),
        (
            "drift_s_per_day",
            Json::Num(if first.drift_significant {
                first.drift_per_day
            } else {
                0.0
            }),
        ),
        ("drift_significant", Json::Bool(first.drift_significant)),
        ("drift_low_s_per_day", Json::Num(first.drift_low)),
        ("drift_high_s_per_day", Json::Num(first.drift_high)),
        ("scatter_s", Json::Num(first.scatter)),
        ("timezone_like", Json::Bool(first.timezone_like)),
        ("jump_count", Json::Int(a.estimate.stretches.len() - 1)),
        ("correlation", Json::Num(a.estimate.peak)),
        (
            "residual_after_correction_s",
            a.residual
                .as_ref()
                .map_or(Json::Null, |r| Json::Num(r.offset)),
        ),
        ("pairs_disagree", Json::Bool(a.estimate.disagreement)),
        (
            "warnings",
            Json::Arr(a.warnings.iter().map(|w| Json::text(w)).collect()),
        ),
        ("pairs", Json::Arr(pairs)),
        ("stretches", Json::Arr(stretches)),
        ("mapping", Json::Arr(mapping)),
        ("windows", Json::Arr(windows)),
    ]
}

/// The whole result. `corrected` and `report` are file names, when written.
pub fn document(
    outcome: &Outcome,
    version: &str,
    corrected: Option<&str>,
    report: Option<&str>,
    max_offset: f64,
    extra: Vec<(&'static str, Json)>,
) -> Json {
    let (reference, other, body) = match outcome {
        Outcome::Aligned(a) => (&a.reference, &a.other, aligned(a)),
        Outcome::Refused(r) => (
            &r.reference,
            &r.other,
            vec![
                ("outcome", Json::text("refused")),
                ("reason_kind", Json::text(r.kind)),
                ("reason", Json::Str(r.reason.clone())),
            ],
        ),
    };
    let mut fields = vec![
        ("tool", Json::text("clockmend")),
        ("version", Json::text(version)),
        ("reference", file(reference)),
        ("other", file(other)),
        ("max_offset_s", Json::Num(max_offset)),
    ];
    fields.extend(body);
    fields.push(("corrected_file", corrected.map_or(Json::Null, Json::text)));
    fields.push(("report_file", report.map_or(Json::Null, Json::text)));
    fields.extend(extra);
    Json::Obj(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_escaped_and_numbers_are_stable() {
        let j = Json::Obj(vec![
            ("a", Json::text("x\"y\\z\n\u{1}")),
            ("b", Json::Num(0.1 + 0.2)),
            ("c", Json::Num(f64::NAN)),
            ("d", Json::Num(-0.0)),
            ("e", Json::Arr(vec![])),
        ]);
        let t = j.render();
        assert!(t.contains(r#""a": "x\"y\\z\n\u0001""#));
        assert!(t.contains(r#""b": 0.3"#));
        assert!(t.contains(r#""c": null"#));
        assert!(t.contains(r#""d": 0"#));
        assert!(t.contains(r#""e": []"#));
        assert!(t.ends_with("}\n"));
    }
}
