//! End-to-end tests: the built binary on its own demo data and on bad files.

use plantbench::table::{format_timestamp, parse_timestamp};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// 2026-03-09 06:00:00 UTC, the start of the demo recordings.
const DEMO_START: f64 = 1_773_036_000.0;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn scratch(name: &str) -> Scratch {
    let dir = std::env::temp_dir().join(format!("clockmend-test-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create scratch folder");
    Scratch(dir)
}

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_clockmend"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run clockmend")
}

fn run_with_input(dir: &Path, args: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_clockmend"))
        .current_dir(dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start clockmend");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(input.as_bytes())
        .expect("write answers");
    child.wait_with_output().expect("finish clockmend")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The number after `"key": ` in the JSON text, searching from `from`.
fn number(json: &str, from: &str, key: &str) -> f64 {
    let start = json
        .find(from)
        .unwrap_or_else(|| panic!("no {from} in the JSON"));
    let part = &json[start..];
    let marker = format!("\"{key}\": ");
    let at = part
        .find(&marker)
        .unwrap_or_else(|| panic!("no {key} after {from}"))
        + marker.len();
    let rest = &part[at..];
    let end = rest.find([',', '\n']).expect("end of the number");
    rest[..end]
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("{key} is not a number: {}", &rest[..end]))
}

fn count(haystack: &str, needle: &str) -> usize {
    haystack.matches(needle).count()
}

/// Every `step`-th row of a CSV as (timestamp, first value column), plus the first and last.
fn sample_rows(path: &Path, step: usize) -> Vec<(f64, f64)> {
    let content = fs::read_to_string(path).expect("read csv");
    let rows: Vec<&str> = content.lines().skip(1).collect();
    let mut picked: Vec<usize> = (0..rows.len()).step_by(step).collect();
    picked.push(rows.len() - 1);
    picked
        .into_iter()
        .map(|i| {
            let cells: Vec<&str> = rows[i].split(',').collect();
            (
                parse_timestamp(cells[0], false).expect("timestamp"),
                cells[1].parse().expect("value"),
            )
        })
        .collect()
}

/// Worst distance between a corrected timestamp and the true reference time of its row.
fn worst_misalignment(corrected: &Path) -> f64 {
    let content = fs::read_to_string(corrected).expect("read corrected file");
    let rows = content.lines().count() - 1;
    let mut worst = 0.0f64;
    for (row, (time, _)) in sample_rows(corrected, 997).into_iter().enumerate() {
        let index = if row * 997 < rows {
            row * 997
        } else {
            rows - 1
        };
        worst = worst.max((time - (DEMO_START + index as f64)).abs());
    }
    worst
}

#[test]
fn demo_finds_the_planted_truth() {
    let dir = scratch("demo");
    let out = run(&dir.0, &["demo", "--json", "--no-open"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let json = text(&out.stdout);
    assert!(json.contains("\"outcome\": \"aligned\""));
    assert!(
        number(&json, "\"planted\"", "offset_error_s").abs() < 0.5,
        "offset"
    );
    assert!(
        number(&json, "\"planted\"", "drift_error_s_per_day").abs() < 0.2,
        "drift"
    );
    assert_eq!(number(&json, "\"jump_count\"", "jump_count"), 0.0);
    // The three shared signals are paired, and nothing else.
    assert_eq!(count(&json, "\"reference_signal\""), 3);
    for pair in [
        ("FT101_flow", "PLC_FLOW_A"),
        ("TT102_temp", "PLC_TEMP_B"),
        ("PT103_press", "PLC_PRESS_C"),
    ] {
        assert!(
            json.contains(&format!(
                "\"reference_signal\": \"{}\",\n      \"other_signal\": \"{}\"",
                pair.0, pair.1
            )),
            "{pair:?}"
        );
    }
    // A recording of another plant is refused.
    assert!(json.contains("\"reason_kind\": \"no_shared_signal\""));
    // The corrected file lines up with the true clock, keeps the layout and the values.
    let corrected = dir.0.join("clockmend-demo-plc.aligned.csv");
    assert!(
        worst_misalignment(&corrected) < 0.5,
        "corrected file is off"
    );
    let original = fs::read_to_string(dir.0.join("clockmend-demo-plc.csv")).unwrap();
    let fixed = fs::read_to_string(&corrected).unwrap();
    assert_eq!(
        original.lines().next(),
        fixed.lines().next(),
        "same header and delimiter"
    );
    assert_eq!(original.lines().count(), fixed.lines().count());
    let value = |line: &str| -> Vec<f64> {
        line.split(',')
            .skip(1)
            .map(|c| c.parse().unwrap())
            .collect()
    };
    assert_eq!(
        value(original.lines().nth(5000).unwrap()),
        value(fixed.lines().nth(5000).unwrap()),
        "values untouched"
    );
    assert!(dir.0.join("clockmend-demo-plc.clockmend.html").is_file());

    // The same run in another folder gives the same bytes.
    let again = scratch("demo-again");
    let second = run(&again.0, &["demo", "--json", "--no-open"]);
    assert_eq!(out.stdout, second.stdout, "JSON differs between runs");

    // Running again over the same files refuses to overwrite anything.
    let before = fs::read(&corrected).unwrap();
    let blocked = run(
        &dir.0,
        &[
            "clockmend-demo-historian.csv",
            "clockmend-demo-plc.csv",
            "--no-open",
        ],
    );
    assert_eq!(blocked.status.code(), Some(2));
    assert!(
        text(&blocked.stderr).contains("never overwrites"),
        "{}",
        text(&blocked.stderr)
    );
    assert_eq!(before, fs::read(&corrected).unwrap());
    let onto_input = run(
        &dir.0,
        &[
            "clockmend-demo-historian.csv",
            "clockmend-demo-plc.csv",
            "--out",
            "clockmend-demo-plc.csv",
            "--no-open",
        ],
    );
    assert_eq!(onto_input.status.code(), Some(2));
    assert!(text(&onto_input.stderr).contains("input"));
    assert_eq!(
        original,
        fs::read_to_string(dir.0.join("clockmend-demo-plc.csv")).unwrap()
    );
    let demo_again = run(&dir.0, &["demo", "--no-open"]);
    assert_eq!(demo_again.status.code(), Some(2));

    // Unrelated recordings: exit 1, the reason, no corrected file.
    let refused = run(
        &dir.0,
        &[
            "clockmend-demo-historian.csv",
            "clockmend-demo-unrelated.csv",
            "--no-open",
        ],
    );
    assert_eq!(refused.status.code(), Some(1), "{}", text(&refused.stderr));
    assert!(text(&refused.stdout).contains("No shared signal was found"));
    assert!(!dir.0.join("clockmend-demo-unrelated.aligned.csv").exists());
}

#[test]
fn demo_with_a_clock_set_half_way() {
    let dir = scratch("demo-jump");
    let out = run(&dir.0, &["demo", "--jump", "--json", "--no-open"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let json = text(&out.stdout);
    assert_eq!(number(&json, "\"jump_count\"", "jump_count"), 1.0);
    // The jump start snaps into the gap the clock set leaves in the timestamps.
    assert!(number(&json, "\"planted\"", "jump_time_error_s").abs() < 2.0);
    assert!(number(&json, "\"planted\"", "jump_size_error_s").abs() < 2.0);
    assert!(number(&json, "\"planted\"", "offset_error_s").abs() < 0.5);
    assert!(worst_misalignment(&dir.0.join("clockmend-demo-plc.aligned.csv")) < 1.5);
}

/// A first-order noise signal for the small synthetic files.
fn signal(n: usize, seed: u32) -> Vec<f64> {
    let mut state = seed;
    let mut value = 0.0;
    (0..n)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            value = 0.9 * value + (f64::from(state >> 8) / 16_777_216.0 - 0.5);
            value
        })
        .collect()
}

/// Two files of one signal, the other clock `offset` seconds behind.
fn small_pair(dir: &Path, offset: f64, delimiter: &str, comma: bool, other_name: &str) {
    let values = signal(5761, 77);
    let cell = |v: f64| {
        if comma {
            format!("{v:.5}").replace('.', ",")
        } else {
            format!("{v:.5}")
        }
    };
    let mut reference = format!("timestamp{delimiter}Flow\n");
    let mut other = format!("timestamp{delimiter}{other_name}\n");
    for (i, &v) in values.iter().enumerate() {
        let t = DEMO_START + 30.0 * i as f64;
        reference.push_str(&format!("{}{delimiter}{}\n", format_timestamp(t), cell(v)));
        other.push_str(&format!(
            "{}{delimiter}{}\n",
            format_timestamp(t - offset),
            cell(v)
        ));
    }
    fs::write(dir.join("ref.csv"), reference).unwrap();
    fs::write(dir.join("other.csv"), other).unwrap();
}

#[test]
fn a_whole_hour_is_called_out_as_a_time_zone() {
    let dir = scratch("hour");
    small_pair(&dir.0, 3600.0, ",", false, "FLOW");
    let out = run(&dir.0, &["ref.csv", "other.csv", "--no-open"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let said = text(&out.stdout);
    assert!(said.contains("1 h 0 min behind"), "{said}");
    assert!(said.contains("time zone"), "{said}");
    assert!(worst_small(&dir.0.join("other.aligned.csv")) < 0.5);
}

/// Worst distance of the corrected small file from the reference clock.
fn worst_small(corrected: &Path) -> f64 {
    let content = fs::read_to_string(corrected).unwrap();
    content
        .lines()
        .skip(1)
        .enumerate()
        .map(|(i, line)| {
            let t = parse_timestamp(line.split([',', ';']).next().unwrap(), false).unwrap();
            (t - (DEMO_START + 30.0 * i as f64)).abs()
        })
        .fold(0.0, f64::max)
}

#[test]
fn named_pairs_and_other_layouts_are_followed() {
    let dir = scratch("layout");
    small_pair(&dir.0, 125.0, ";", true, "Durchfluss");
    let out = run(
        &dir.0,
        &[
            "ref.csv",
            "other.csv",
            "--pair",
            "flow=durchfluss",
            "--no-open",
            "--out",
            "fixed.csv",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(
        text(&out.stdout).contains("2 min 5.0 s behind"),
        "{}",
        text(&out.stdout)
    );
    let fixed = fs::read_to_string(dir.0.join("fixed.csv")).unwrap();
    let header = fixed.lines().next().unwrap();
    assert_eq!(header, "timestamp;Durchfluss");
    assert!(
        fixed.lines().nth(10).unwrap().contains(','),
        "decimal comma kept"
    );
    assert!(worst_small(&dir.0.join("fixed.csv")) < 0.5);
    let bad = run(
        &dir.0,
        &[
            "ref.csv",
            "other.csv",
            "--pair",
            "Nope=Durchfluss",
            "--no-open",
            "--out",
            "again.csv",
            "--report",
            "again.html",
        ],
    );
    assert_eq!(bad.status.code(), Some(2));
    assert!(
        text(&bad.stderr).contains("no signal named \"Nope\""),
        "{}",
        text(&bad.stderr)
    );
}

#[test]
fn bad_files_are_refused_with_exit_code_two() {
    let dir = scratch("bad");
    small_pair(&dir.0, 10.0, ",", false, "Flow");
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty.csv", Vec::new()),
        ("header.csv", b"timestamp,Flow\n".to_vec()),
        (
            "one-row.csv",
            b"timestamp,Flow\n2026-03-09 06:00:00,1.0\n".to_vec(),
        ),
        (
            "text.csv",
            b"timestamp,Flow\n2026-03-09 06:00:00,high\n2026-03-09 06:00:30,low\n".to_vec(),
        ),
        ("binary.csv", (0u8..=255).cycle().take(4000).collect()),
        (
            "latin.csv",
            b"timestamp,Fl\xf6w\n2026-03-09 06:00:00,1.0\n".to_vec(),
        ),
        ("too-few.csv", {
            let mut s = String::from("timestamp,Flow\n");
            for i in 0..5 {
                s.push_str(&format!("2026-03-09 06:00:{:02},{i}\n", i * 5));
            }
            s.into_bytes()
        }),
    ];
    for (name, bytes) in cases {
        fs::write(dir.0.join(name), bytes).unwrap();
        for args in [[name, "other.csv"], ["ref.csv", name]] {
            let out = run(&dir.0, &[args[0], args[1], "--no-open"]);
            assert_eq!(out.status.code(), Some(2), "{name}: {}", text(&out.stderr));
            assert!(
                text(&out.stderr).starts_with("clockmend: "),
                "{name}: {}",
                text(&out.stderr)
            );
            assert!(out.stdout.is_empty(), "{name} printed a result");
        }
    }
    assert!(!dir.0.join("other.aligned.csv").exists());
    let missing = run(&dir.0, &["ref.csv", "absent.csv", "--no-open"]);
    assert_eq!(missing.status.code(), Some(2));
    assert!(text(&missing.stderr).contains("absent.csv"));
    let same = run(&dir.0, &["ref.csv", "ref.csv", "--no-open"]);
    assert_eq!(same.status.code(), Some(2));
    assert!(text(&same.stderr).contains("same file"));
}

#[test]
fn wrong_usage_exits_with_two() {
    let dir = scratch("usage");
    small_pair(&dir.0, 10.0, ",", false, "Flow");
    for args in [
        vec!["ref.csv", "other.csv", "--wat"],
        vec!["ref.csv", "other.csv", "--max-offset", "soon"],
        vec!["ref.csv", "other.csv", "--pair", "NoEquals"],
        vec!["ref.csv", "other.csv", "extra.csv"],
        vec!["ref.csv", "other.csv", "--out"],
        vec!["ref.csv", "other.csv", "--jump"],
    ] {
        let out = run(&dir.0, &args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(text(&out.stderr).starts_with("clockmend: "), "{args:?}");
    }
}

#[test]
fn help_and_version_say_what_they_should() {
    let dir = scratch("help");
    let help = text(&run(&dir.0, &["--help"]).stdout);
    for part in [
        "USAGE",
        "OPTIONS",
        "EXAMPLES",
        "EXIT CODES",
        "--pair",
        "--max-offset",
        "--out",
        "--json",
        "--no-open",
        "demo",
    ] {
        assert!(help.contains(part), "help lacks {part}");
    }
    let version = text(&run(&dir.0, &["--version"]).stdout);
    assert!(version.starts_with("clockmend 0.1.0"));
    assert!(version.contains("Yunus Emre Vurgun & Fable 5.2"));
}

#[test]
fn guided_mode_takes_piped_answers() {
    let dir = scratch("guided");
    small_pair(&dir.0, 200.0, ",", false, "Flow");
    let answers = "missing.csv\n\"ref.csv\"\nother.csv\n";
    let out = run_with_input(&dir.0, &["--no-open"], answers);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let said = text(&out.stdout);
    assert!(said.contains("No such file: missing.csv"), "{said}");
    assert!(said.contains("3 min 20.0 s behind"), "{said}");
    assert!(worst_small(&dir.0.join("other.aligned.csv")) < 0.5);
    // Nothing typed: it stops quietly.
    let quit = run_with_input(&dir.0, &["--no-open"], "\n");
    assert_eq!(quit.status.code(), Some(0));
    // A file given on the command line: only the second is asked for.
    let one = run_with_input(&dir.0, &["ref.csv", "--no-open"], "other.csv\n");
    assert_eq!(
        one.status.code(),
        Some(2),
        "the corrected file exists already"
    );
    assert!(text(&one.stderr).contains("never overwrites"));
}
