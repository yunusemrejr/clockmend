//! Files and terminal text the tool writes. It never overwrites a file.

use crate::analyze::{Analysis, Input, Refusal};
use crate::words;
use plantbench::table::format_timestamp;
use std::fs::OpenOptions;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

/// `<stem>.<suffix>` next to `input`.
pub fn sibling(input: &Path, suffix: &str) -> PathBuf {
    let stem = input
        .file_stem()
        .map_or_else(|| "output".into(), |s| s.to_string_lossy().into_owned());
    input.with_file_name(format!("{stem}.{suffix}"))
}

/// Refuse a destination that exists or is one of the inputs.
pub fn check_destination(
    path: &Path,
    inputs: &[&Path],
    what: &str,
    flag: &str,
) -> Result<(), String> {
    if let Ok(target) = path.canonicalize() {
        if inputs
            .iter()
            .any(|i| i.canonicalize().is_ok_and(|c| c == target))
        {
            return Err(format!(
                "{what} {} is one of the input files; choose another name with {flag}",
                path.display()
            ));
        }
    }
    if path.symlink_metadata().is_ok() {
        return Err(format!(
            "{what} {} already exists; clockmend never overwrites a file. Remove it or choose another name with {flag}",
            path.display()
        ));
    }
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() && !dir.is_dir() => Err(format!(
            "{what} {}: the folder {} does not exist",
            path.display(),
            dir.display()
        )),
        _ => Ok(()),
    }
}

fn create_new(path: &Path) -> Result<std::fs::File, String> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                format!(
                    "{} already exists; clockmend never overwrites a file",
                    path.display()
                )
            } else {
                format!("cannot create {}: {e}", path.display())
            }
        })
}

/// Write `bytes` to a new file.
pub fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = create_new(path)?;
    file.write_all(bytes)
        .and_then(|()| file.flush())
        .map_err(|e| {
            let _ = std::fs::remove_file(path);
            format!("cannot write {}: {e}", path.display())
        })
}

fn quote(cell: &str, delimiter: char) -> String {
    if cell.contains(delimiter) || cell.contains('"') || cell.contains('\n') || cell.contains('\r')
    {
        format!("\"{}\"", cell.replace('"', "\"\""))
    } else {
        cell.to_string()
    }
}

/// The other file with every timestamp moved onto the reference clock. The
/// values are written as read; the delimiter and decimal mark follow the input.
pub fn write_corrected(other: &Input, corrected: &[f64], path: &Path) -> Result<(), String> {
    let layout = &other.layout;
    let d = layout.delimiter;
    let mut out = BufWriter::new(create_new(path)?);
    let result = (|| -> std::io::Result<()> {
        write!(out, "{}", quote(&layout.time_header, d))?;
        for s in &other.table.series {
            let header = if s.unit.is_empty() {
                s.name.clone()
            } else {
                format!("{} ({})", s.name, s.unit)
            };
            write!(out, "{d}{}", quote(&header, d))?;
        }
        writeln!(out)?;
        for (i, &t) in corrected.iter().enumerate() {
            if layout.elapsed {
                write!(out, "{t:.3}")?;
            } else {
                write!(out, "{}", format_timestamp(t))?;
            }
            for s in &other.table.series {
                let v = s.values[i];
                if v.is_finite() {
                    let text = format!("{v}");
                    write!(
                        out,
                        "{d}{}",
                        if layout.comma_decimal {
                            text.replace('.', ",")
                        } else {
                            text
                        }
                    )?;
                } else {
                    write!(out, "{d}")?;
                }
            }
            writeln!(out)?;
        }
        out.flush()
    })();
    result.map_err(|e| {
        let _ = std::fs::remove_file(path);
        format!("cannot write {}: {e}", path.display())
    })
}

fn table(rows: &[Vec<String>]) -> String {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..columns)
        .map(|c| {
            rows.iter()
                .filter_map(|r| r.get(c))
                .map(|s| s.chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let mut out = String::new();
    for row in rows {
        let cells: Vec<String> = row
            .iter()
            .enumerate()
            .map(|(c, s)| format!("{s:<width$}", width = widths[c]))
            .collect();
        out.push_str("  ");
        out.push_str(cells.join("  ").trim_end());
        out.push('\n');
    }
    out
}

fn describe_file(label: &str, f: &crate::analyze::FileSummary) -> String {
    format!(
        "{label} {} ({} signals, {} rows, a reading every {})\n",
        f.name,
        f.signals,
        f.rows,
        words::duration(f.step)
    )
}

/// The terminal summary of a successful run.
pub fn summary(a: &Analysis, corrected: &str, report: Option<&str>) -> String {
    let mut out = String::new();
    out.push_str(&describe_file("Reference:", &a.reference));
    out.push_str(&describe_file("Other:    ", &a.other));
    out.push('\n');
    out.push_str(&a.verdict);
    out.push_str("\n\n");
    let first = &a.estimate.stretches[0];
    if first.timezone_like {
        out.push_str("The gap is a whole number of half hours: it looks like a time zone or daylight-saving setting.\n\n");
    }
    let mut rows = vec![
        ["Reference signal", "Other signal", "Offset", "Correlation"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
    ];
    for p in &a.pairs {
        rows.push(vec![
            p.reference.clone(),
            p.other.clone(),
            format!("{:.2} s", p.offset),
            format!("{:.2}", p.peak),
        ]);
    }
    out.push_str(&format!(
        "Signal pairs used ({}):\n{}\n",
        a.pairs.len(),
        table(&rows)
    ));
    if a.estimate.stretches.len() > 1 {
        let mut rows = vec![["Stretch", "Starts (other clock)", "Offset", "Drift"]
            .iter()
            .map(|s| s.to_string())
            .collect()];
        for (k, (s, seg)) in a
            .estimate
            .stretches
            .iter()
            .zip(&a.estimate.segments)
            .enumerate()
        {
            rows.push(vec![
                (k + 1).to_string(),
                if k == 0 {
                    "the start".to_string()
                } else {
                    words::moment(seg.start, a.estimate.origin.abs() < 31_536_000.0)
                },
                format!("{:.2} s", s.offset),
                if s.drift_significant {
                    words::drift(s.drift_per_day)
                } else {
                    "none measurable".to_string()
                },
            ]);
        }
        out.push_str(&format!(
            "Stretches between clock settings:\n{}\n",
            table(&rows)
        ));
    }
    for w in &a.warnings {
        out.push_str(&format!("Warning: {w}\n"));
    }
    if !a.warnings.is_empty() {
        out.push('\n');
    }
    if let Some(r) = &a.residual {
        out.push_str(&format!(
            "After the correction the best pair differs by {}.\n",
            words::duration(r.offset)
        ));
    }
    out.push_str(&format!("Corrected copy: {corrected}\n"));
    if let Some(r) = report {
        out.push_str(&format!("Report:         {r}\n"));
    }
    out
}

/// The terminal text of a refusal.
pub fn refusal_text(r: &Refusal, report: Option<&str>) -> String {
    let mut out = String::new();
    out.push_str(&describe_file("Reference:", &r.reference));
    out.push_str(&describe_file("Other:    ", &r.other));
    out.push_str(&format!(
        "\nRefused: {}\nNo corrected file was written.\n",
        r.reason
    ));
    if let Some(p) = report {
        out.push_str(&format!("Report: {p}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sibling_names_follow_the_stem() {
        assert_eq!(
            sibling(Path::new("/a/plc.log.csv"), "aligned.csv"),
            PathBuf::from("/a/plc.log.aligned.csv")
        );
    }

    #[test]
    fn cells_with_the_delimiter_are_quoted() {
        assert_eq!(quote("a;b", ';'), "\"a;b\"");
        assert_eq!(quote("a\"b", ','), "\"a\"\"b\"");
        assert_eq!(quote("plain", ','), "plain");
    }

    #[test]
    fn an_existing_destination_is_refused() {
        let dir = std::env::temp_dir().join(format!("clockmend-out-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("x.csv");
        std::fs::write(&file, "a").unwrap();
        assert!(check_destination(&file, &[], "output", "--out")
            .unwrap_err()
            .contains("never overwrites"));
        assert!(check_destination(&file, &[&file], "output", "--out")
            .unwrap_err()
            .contains("input"));
        assert!(write_new(&file, b"b").is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "a");
        assert!(check_destination(&dir.join("new.csv"), &[], "output", "--out").is_ok());
        assert!(
            check_destination(&dir.join("nope").join("new.csv"), &[], "output", "--out").is_err()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
