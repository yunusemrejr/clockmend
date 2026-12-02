//! The HTML report, built with `plantbench::report`.

use crate::analyze::{Analysis, FileSummary, Refusal};
use crate::words;
use plantbench::report::{
    Block, Cell, Chart, Finding, LineChart, LineSeries, Marker, Report, Section, Severity, Table,
    XAxis,
};
use plantbench::table::format_timestamp;

/// What the report says about the files beyond the analysis.
pub struct Files {
    pub reference_sha: String,
    pub other_sha: String,
    pub corrected: String,
}

fn generated_stamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(f64::NAN, |d| d.as_secs_f64());
    format_timestamp(now)
}

fn text(s: &str) -> String {
    s.to_string()
}

fn axis(elapsed: bool, label: &str) -> XAxis {
    if elapsed {
        XAxis::Number(label.to_string())
    } else {
        XAxis::Time
    }
}

fn period(reference: &FileSummary, other: &FileSummary, elapsed: bool) -> String {
    let (lo, hi) = (
        reference.start.max(other.start),
        reference.end.min(other.end),
    );
    if hi > lo {
        format!(
            "{} to {}",
            words::moment(lo, elapsed),
            words::moment(hi, elapsed)
        )
    } else {
        "no common period".to_string()
    }
}

fn header(
    report: Report,
    reference: &FileSummary,
    other: &FileSummary,
    files: &Files,
    elapsed: bool,
) -> Report {
    report
        .meta("Reference", &reference.name)
        .meta("Other", &other.name)
        .meta("Period", &period(reference, other, elapsed))
        .meta("Generated", &generated_stamp())
        .meta(
            "SHA-256",
            &format!("{} / {}", files.reference_sha, files.other_sha),
        )
}

fn glossary(report: Report) -> Report {
    report
        .glossary("Clock offset", "The time that must be added to a timestamp of the other file to put it on the reference clock. Positive means the other clock is behind.")
        .glossary("Clock drift", "A clock that runs a little fast or slow, so that the offset grows with time. Given in seconds per day.")
        .glossary("Clock jump", "A clock that was set during the recording, by a person, a time server or a restart, so that the offset changes at once.")
        .glossary("Correlation", "A number between -1 and 1 for how closely two signals move together. Here it is taken on the changes between neighbouring readings, so a constant difference in level does not matter. Near 1 means a close match.")
        .glossary("Time shift", "The trial offset between the two files at which a correlation is measured.")
        .glossary("Window", "One part of the recording, of equal length to the others, in which the offset is measured on its own.")
        .glossary("Scatter", "How far the offsets of the single windows lie from the fitted line, typically.")
        .glossary("Time zone setting", "A whole number of hours or half hours between two clocks that were set for different zones or for summer and winter time.")
}

fn pairs_table(a: &Analysis) -> Table {
    Table {
        headers: [
            "Reference signal",
            "Other signal",
            "Offset (s)",
            "Drift (s per day)",
            "Scatter (s)",
            "Correlation",
        ]
        .iter()
        .map(|h| text(h))
        .collect(),
        rows: a
            .pairs
            .iter()
            .map(|p| {
                vec![
                    Cell::Text(p.reference.clone()),
                    Cell::Text(p.other.clone()),
                    Cell::Num(p.offset, 3),
                    Cell::Num(p.drift_per_day, 2),
                    Cell::Num(p.scatter, 3),
                    Cell::Num(p.peak, 2),
                ]
            })
            .collect(),
    }
}

fn mapping_table(a: &Analysis, elapsed: bool) -> Table {
    Table {
        headers: [
            "Applies from (other clock)",
            "Origin (other clock)",
            "Add (s)",
            "Plus per day since the origin (s)",
        ]
        .iter()
        .map(|h| text(h))
        .collect(),
        rows: a
            .estimate
            .segments
            .iter()
            .enumerate()
            .map(|(k, s)| {
                vec![
                    Cell::Text(if k == 0 {
                        text("the start")
                    } else {
                        words::moment(s.start, elapsed)
                    }),
                    Cell::Text(words::moment(s.origin, elapsed)),
                    Cell::Num(s.correction, 3),
                    Cell::Num(s.drift * 86400.0, 3),
                ]
            })
            .collect(),
    }
}

/// Slope of the offset against reference time inside one stretch.
fn slope_on_reference(drift_per_day: f64, significant: bool) -> f64 {
    if !significant {
        return 0.0;
    }
    let rate = drift_per_day / 86400.0;
    rate / (1.0 + rate)
}

fn windows_chart(a: &Analysis, elapsed: bool) -> LineChart {
    let mut series = Vec::new();
    let mut markers = Vec::new();
    let many = a.estimate.stretches.len() > 1;
    for (k, s) in a.estimate.stretches.iter().enumerate() {
        let inside: Vec<&_> = a
            .estimate
            .windows
            .iter()
            .filter(|w| w.used && w.time >= s.start_reference && w.time <= s.end_reference)
            .collect();
        series.push(LineSeries {
            name: if many {
                format!("Measured, stretch {}", k + 1)
            } else {
                text("Measured in each window")
            },
            x: inside.iter().map(|w| w.time).collect(),
            y: inside.iter().map(|w| w.offset).collect(),
            ..Default::default()
        });
        let slope = slope_on_reference(s.drift_per_day, s.drift_significant);
        series.push(LineSeries {
            name: if many {
                format!("Fitted, stretch {}", k + 1)
            } else {
                text("Fitted line")
            },
            x: vec![s.start_reference, s.end_reference],
            y: vec![
                s.offset,
                s.offset + slope * (s.end_reference - s.start_reference),
            ],
            emphasis: Severity::Note,
            ..Default::default()
        });
        if k > 0 {
            markers.push(Marker {
                x: s.start_reference,
                label: text("Clock set"),
                severity: Severity::Warning,
            });
        }
    }
    LineChart {
        title: text("Offset between the two clocks over the record"),
        y_label: text("Offset to add to the other clock (s)"),
        x_axis: axis(elapsed, "Reference clock (s)"),
        series,
        markers,
        ..Default::default()
    }
}

fn lag_chart(a: &Analysis) -> LineChart {
    let offset = a.estimate.stretches[0].offset;
    LineChart {
        title: format!(
            "Match of {} with {} at every time shift",
            a.pairs[a.lead].reference, a.pairs[a.lead].other
        ),
        y_label: text("Correlation of the changes"),
        x_axis: XAxis::Number(text("Time shift: offset added to the other file (s)")),
        series: vec![LineSeries {
            name: text("Correlation"),
            x: a.lag.points.iter().map(|p| p.0).collect(),
            y: a.lag.points.iter().map(|p| p.1).collect(),
            ..Default::default()
        }],
        markers: vec![Marker {
            x: offset,
            label: text("Estimated offset"),
            severity: Severity::Note,
        }],
        ..Default::default()
    }
}

fn overlay_charts(a: &Analysis, elapsed: bool) -> Vec<Chart> {
    let Some(o) = &a.overlay else {
        return Vec::new();
    };
    let reference = LineSeries {
        name: format!("{} (reference)", o.reference_name),
        x: o.reference_x.clone(),
        y: o.reference_y.clone(),
        ..Default::default()
    };
    let make = |title: String, name: String, x: &[f64], emphasis: Severity| {
        Chart::Line(LineChart {
            title,
            y_label: text("Standardised value"),
            x_axis: axis(elapsed, "Time on the reference clock (s)"),
            series: vec![
                reference.clone(),
                LineSeries {
                    name,
                    x: x.to_vec(),
                    y: o.other_y.clone(),
                    emphasis,
                    ..Default::default()
                },
            ],
            ..Default::default()
        })
    };
    vec![
        make(
            format!(
                "Before the correction: {} and {}",
                o.reference_name, o.other_name
            ),
            format!("{} (other, as recorded)", o.other_name),
            &o.before_x,
            Severity::Note,
        ),
        make(
            format!(
                "After the correction: {} and {}",
                o.reference_name, o.other_name
            ),
            format!("{} (other, corrected)", o.other_name),
            &o.after_x,
            Severity::Normal,
        ),
    ]
}

/// The report of a successful correction.
pub fn aligned(a: &Analysis, files: &Files) -> Report {
    let elapsed = a.estimate.origin.abs() < 31_536_000.0;
    let first = &a.estimate.stretches[0];
    let jump_count = a.estimate.stretches.len() - 1;
    let severity = if jump_count > 0 || a.estimate.disagreement || !a.warnings.is_empty() {
        Severity::Warning
    } else {
        Severity::Normal
    };
    let mut report = header(
        Report::new("clockmend", env!("CARGO_PKG_VERSION")).title(&format!(
            "Clock comparison of {} against {}",
            a.other.name, a.reference.name
        )),
        &a.reference,
        &a.other,
        files,
        elapsed,
    )
    .verdict(severity, &a.verdict);

    let mut facts = vec![
        (
            text("Offset at the start"),
            format!(
                "{} {}",
                words::duration(first.offset),
                if first.offset > 0.0 {
                    "behind"
                } else {
                    "ahead"
                }
            ),
        ),
        (text("Signal pairs used"), a.pairs.len().to_string()),
        (
            text("Best match"),
            format!("correlation {:.2}", a.estimate.peak),
        ),
    ];
    if let Some(r) = &a.residual {
        facts.push((text("Left after correction"), words::duration(r.offset)));
    }
    if first.timezone_like {
        facts.push((
            text("Looks like"),
            text("a time zone or daylight-saving setting"),
        ));
    }
    report = report.finding(Finding {
        severity: Severity::Note,
        title: format!(
            "The other clock is {} {} the reference",
            words::duration(first.offset),
            if first.offset > 0.0 {
                "behind"
            } else {
                "ahead of"
            }
        ),
        facts,
        meaning: words::meaning_offset(a),
        charts: overlay_charts(a, elapsed),
    });

    let mut facts = vec![
        (
            text("Drift"),
            if first.drift_significant {
                words::drift(first.drift_per_day)
            } else {
                text("none measurable")
            },
        ),
        (
            text("95 % interval"),
            format!(
                "{:.2} to {:.2} s per day",
                first.drift_low, first.drift_high
            ),
        ),
        (
            text("Scatter between windows"),
            words::duration(first.scatter.max(0.0005)),
        ),
        (
            text("Windows used"),
            format!(
                "{} of {}",
                a.estimate.windows.iter().filter(|w| w.used).count(),
                a.estimate.windows.len()
            ),
        ),
    ];
    for (k, (s, seg)) in a
        .estimate
        .stretches
        .iter()
        .zip(&a.estimate.segments)
        .enumerate()
        .skip(1)
    {
        facts.push((
            format!("Clock set {k}"),
            format!(
                "{} {} at {} (other clock)",
                words::duration(s.step),
                if s.step < 0.0 { "forward" } else { "back" },
                words::moment(seg.start, elapsed)
            ),
        ));
    }
    let (title, over_severity) = if jump_count > 0 {
        (
            if jump_count == 1 {
                text("The other clock was set once during the recording")
            } else {
                format!("The other clock was set {jump_count} times during the recording")
            },
            Severity::Warning,
        )
    } else if first.drift_significant {
        (
            format!(
                "The other clock {} {}",
                if first.drift_per_day > 0.0 {
                    "loses"
                } else {
                    "gains"
                },
                words::drift(first.drift_per_day)
            ),
            Severity::Note,
        )
    } else {
        (
            text("The offset stays constant over the record"),
            Severity::Normal,
        )
    };
    report = report.finding(Finding {
        severity: over_severity,
        title,
        facts,
        meaning: words::meaning_over_time(a),
        charts: vec![Chart::Line(windows_chart(a, elapsed))],
    });

    if !a.lag.points.is_empty() {
        let mut facts = vec![
            (
                text("Best pair"),
                format!(
                    "{} with {}",
                    a.pairs[a.lead].reference, a.pairs[a.lead].other
                ),
            ),
            (
                text("Correlation at the peak"),
                format!("{:.2}", a.lag.at_peak),
            ),
            (text("Highest elsewhere"), format!("{:.2}", a.lag.elsewhere)),
        ];
        if let Some(r) = &a.residual {
            facts.push((text("Left after correction"), words::duration(r.offset)));
        }
        report = report.finding(Finding {
            severity: if a.estimate.disagreement {
                Severity::Warning
            } else {
                Severity::Normal
            },
            title: text("One sharp match supports the offset"),
            facts,
            meaning: words::meaning_trust(a),
            charts: vec![Chart::Line(lag_chart(a))],
        });
    }

    report = report
        .section(Section { title: text("Signal pairs used"), blocks: vec![Block::Table(pairs_table(a))] })
        .section(Section {
            title: text("The correction applied"),
            blocks: vec![
                Block::Text(format!(
                    "Every timestamp of {} was moved onto the clock of {}: new time = timestamp + add + (per day, in seconds) x (days since the origin), with the values left as they were. The result is in {}.",
                    a.other.name, a.reference.name, files.corrected
                )),
                Block::Table(mapping_table(a, elapsed)),
            ],
        });
    if !a.warnings.is_empty() {
        report = report.section(Section {
            title: text("Warnings"),
            blocks: a.warnings.iter().map(|w| Block::Text(w.clone())).collect(),
        });
    }
    report = report
        .section(Section {
            title: text("How this was worked out"),
            blocks: vec![
                Block::Text(text("Each signal of the other file was compared with the signals of the reference by the changes between neighbouring readings, at every time shift within the search range. The shift with the highest correlation is the offset, placed more finely than the sampling step. The record was then cut into equal windows and the offset measured in each, which shows drift as a slope and a set clock as a step. Offsets from several pairs were combined by a weighted median.")),
                Block::Facts(vec![
                    (text("Search range"), format!("plus or minus {}", words::duration(a.max_offset))),
                    (text("Minimum correlation"), text("0.60")),
                    (text("Windows"), format!("at most 24, {} used here", a.estimate.windows.len())),
                    (text("Reference signals"), format!("{} ({} left out)", a.reference.signals, a.reference.skipped)),
                    (text("Other signals"), format!("{} ({} left out)", a.other.signals, a.other.skipped)),
                ]),
            ],
        })
        .section(Section {
            title: text("What this could not judge"),
            blocks: vec![Block::Text(text("The method sees the movements that both systems recorded. A real delay in the process between two different signals looks the same as a clock difference, so pairs of one physical signal are the safest. The report has not been checked against the clocks of the devices themselves."))],
        });
    glossary(report)
}

/// The report of a refusal: no corrected file was written.
pub fn refused(r: &Refusal, files: &Files) -> Report {
    let report = header(
        Report::new("clockmend", env!("CARGO_PKG_VERSION")).title(&format!(
            "Clock comparison of {} against {}",
            r.other.name, r.reference.name
        )),
        &r.reference,
        &r.other,
        files,
        false,
    )
    .verdict(
        Severity::Warning,
        "No corrected file was written: the signals do not show where the clocks stand.",
    )
    .section(Section {
        title: text("Why"),
        blocks: vec![Block::Meaning(r.reason.clone())],
    })
    .section(Section {
        title: text("What was compared"),
        blocks: vec![Block::Facts(vec![
            (
                text("Reference"),
                format!(
                    "{}: {} signals, {} rows, a reading every {}",
                    r.reference.name,
                    r.reference.signals,
                    r.reference.rows,
                    words::duration(r.reference.step)
                ),
            ),
            (
                text("Other"),
                format!(
                    "{}: {} signals, {} rows, a reading every {}",
                    r.other.name,
                    r.other.signals,
                    r.other.rows,
                    words::duration(r.other.step)
                ),
            ),
            (
                text("Search range"),
                format!("plus or minus {}", words::duration(r.max_offset)),
            ),
        ])],
    });
    glossary(report)
}
