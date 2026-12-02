//! Command line: a small hand-written parser and the help text.

use crate::analyze::{DEFAULT_MAX_OFFSET, LONGEST_MAX_OFFSET};
use std::path::PathBuf;

pub const HELP: &str = "\
clockmend: put two recordings with disagreeing clocks on one clock

clockmend compares two recordings of the same period, for example a PLC log
and a historian export. From the signals both systems recorded it works out
how far apart the two clocks are, whether one drifts, and whether one was set
during the recording. It writes a copy of the second file on the first file's
clock, and an HTML report with the evidence. It never changes an input file
and never overwrites an existing file.

USAGE
    clockmend <reference.csv> <other.csv> [options]
    clockmend demo [--jump] [options]
    clockmend                       guided mode: asks for the two files

    reference.csv   the recording whose clock is kept
    other.csv       the recording to correct

OPTIONS
    --pair REF=OTHER   Treat the signal REF of the reference and the signal
                       OTHER of the other file as the same measurement. Can be
                       given several times. Without it, pairs are found by name
                       and by how the signals move.
    --max-offset TIME  Largest clock difference to search for, for example
                       90s, 45m, 2h or 1d (default 2h, at most 30d).
    --out FILE         Where to write the corrected copy of the other file
                       (default: <other-name>.aligned.csv next to it).
    --report FILE      Where to write the HTML report
                       (default: <other-name>.clockmend.html next to it).
    --json             Print the result as JSON on standard output, and nothing
                       else. The files are still written.
    --no-open          Do not open the report in the browser.
    --jump             With demo: plant a clock that was set half-way.
    -h, --help         Show this help.
    -V, --version      Show the version.

EXAMPLES
    clockmend demo
    clockmend historian.csv plc.csv
    clockmend historian.csv plc.csv --pair FT101=PLC_FLOW --max-offset 3h
    clockmend historian.csv plc.csv --out plc-on-historian-clock.csv --json

EXIT CODES
    0   the corrected copy was written
    1   the evidence was too weak: the reason is printed and no corrected
        file was written
    2   clockmend could not run: a wrong option, a file it cannot read, or a
        file that already exists

Files are CSV or similar text tables with a time column and one column per
signal (or a long layout with a tag column). Times may be dates or seconds.
";

pub const VERSION: &str = concat!(
    "clockmend ",
    env!("CARGO_PKG_VERSION"),
    "\nYunus Emre Vurgun & Fable 5.2"
);

#[derive(Debug)]
pub struct Options {
    pub json: bool,
    pub no_open: bool,
    pub jump: bool,
    pub out: Option<PathBuf>,
    pub report: Option<PathBuf>,
    pub max_offset: f64,
    pub pairs: Vec<(String, String)>,
}

#[derive(Debug)]
pub enum Command {
    Help,
    Version,
    /// No files given: ask for them.
    Guided(Option<PathBuf>),
    Demo,
    Align(PathBuf, PathBuf),
}

#[derive(Debug)]
pub struct Parsed {
    pub command: Command,
    pub options: Options,
}

/// A time such as "90", "90s", "45m", "2h" or "1.5d", in seconds.
pub fn parse_duration(text: &str) -> Result<f64, String> {
    let t = text.trim().to_lowercase();
    let (number, unit) = match t.chars().last() {
        Some('s') => (&t[..t.len() - 1], 1.0),
        Some('m') => (&t[..t.len() - 1], 60.0),
        Some('h') => (&t[..t.len() - 1], 3600.0),
        Some('d') => (&t[..t.len() - 1], 86400.0),
        _ => (t.as_str(), 1.0),
    };
    let seconds = number
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v * unit);
    match seconds {
        Some(s) if s > 0.0 && s <= LONGEST_MAX_OFFSET => Ok(s),
        Some(_) => Err("--max-offset must be more than 0 and at most 30d".to_string()),
        None => Err(format!(
            "--max-offset expects a time such as 90s, 45m, 2h or 1d, found \"{text}\""
        )),
    }
}

fn parse_pair(text: &str) -> Result<(String, String), String> {
    match text.split_once('=') {
        Some((r, o)) if !r.trim().is_empty() && !o.trim().is_empty() => {
            Ok((r.trim().to_string(), o.trim().to_string()))
        }
        _ => Err(format!("--pair expects REF=OTHER, found \"{text}\"")),
    }
}

/// Parse the arguments after the program name.
pub fn parse(args: &[String]) -> Result<Parsed, String> {
    let mut options = Options {
        json: false,
        no_open: false,
        jump: false,
        out: None,
        report: None,
        max_offset: DEFAULT_MAX_OFFSET,
        pairs: Vec::new(),
    };
    let mut positional: Vec<String> = Vec::new();
    let (mut help, mut version) = (false, false);
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        i += 1;
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = |what: &str| -> Result<String, String> {
            if let Some(v) = inline.clone() {
                return Ok(v);
            }
            let v = args
                .get(i)
                .cloned()
                .ok_or_else(|| format!("{name} expects {what}, found nothing"))?;
            i += 1;
            Ok(v)
        };
        match name {
            "-h" | "--help" => help = true,
            "-V" | "--version" => version = true,
            "--json" => options.json = true,
            "--no-open" => options.no_open = true,
            "--jump" => options.jump = true,
            "--out" => options.out = Some(PathBuf::from(value("a file name")?)),
            "--report" => options.report = Some(PathBuf::from(value("a file name")?)),
            "--max-offset" => options.max_offset = parse_duration(&value("a time such as 2h")?)?,
            "--pair" => options.pairs.push(parse_pair(&value("REF=OTHER")?)?),
            other if other.starts_with('-') && other.len() > 1 => {
                return Err(format!("unknown option {other}; see clockmend --help"));
            }
            _ => positional.push(arg.clone()),
        }
    }
    let command = if help {
        Command::Help
    } else if version {
        Command::Version
    } else {
        match positional.as_slice() {
            [] => Command::Guided(None),
            [one] if one == "demo" => Command::Demo,
            [one] => Command::Guided(Some(PathBuf::from(one))),
            [a, b] => Command::Align(PathBuf::from(a), PathBuf::from(b)),
            more => {
                return Err(format!(
                    "expected two files, the reference and the other, found {} arguments",
                    more.len()
                ));
            }
        }
    };
    if options.jump && !matches!(command, Command::Demo | Command::Help | Command::Version) {
        return Err("--jump belongs to the demo: clockmend demo --jump".to_string());
    }
    if matches!(command, Command::Demo)
        && (!options.pairs.is_empty() || options.out.is_some() || options.report.is_some())
    {
        return Err("the demo takes only --jump, --json and --no-open".to_string());
    }
    Ok(Parsed { command, options })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn durations_parse_with_units() {
        assert_eq!(parse_duration("90").unwrap(), 90.0);
        assert_eq!(parse_duration("45m").unwrap(), 2700.0);
        assert_eq!(parse_duration("2H").unwrap(), 7200.0);
        assert_eq!(parse_duration("1.5d").unwrap(), 129_600.0);
        assert!(parse_duration("0").is_err());
        assert!(parse_duration("-5s").is_err());
        assert!(parse_duration("40d").is_err());
        assert!(parse_duration("soon").is_err());
        assert!(parse_duration("").is_err());
    }

    #[test]
    fn two_files_and_options_are_read() {
        let p = parse(&args(&[
            "a.csv",
            "b.csv",
            "--pair",
            "X=Y",
            "--max-offset=3h",
            "--json",
        ]))
        .unwrap();
        assert!(matches!(p.command, Command::Align(..)));
        assert_eq!(p.options.pairs, vec![("X".to_string(), "Y".to_string())]);
        assert_eq!(p.options.max_offset, 10800.0);
        assert!(p.options.json);
    }

    #[test]
    fn bad_usage_is_named() {
        assert!(parse(&args(&["a.csv", "b.csv", "c.csv"]))
            .unwrap_err()
            .contains("two files"));
        assert!(parse(&args(&["--wat"]))
            .unwrap_err()
            .contains("unknown option"));
        assert!(parse(&args(&["a", "b", "--pair", "X"]))
            .unwrap_err()
            .contains("REF=OTHER"));
        assert!(parse(&args(&["a", "b", "--out"]))
            .unwrap_err()
            .contains("expects"));
        assert!(parse(&args(&["a", "b", "--jump"]))
            .unwrap_err()
            .contains("demo"));
    }

    #[test]
    fn demo_help_and_guided_are_recognised() {
        assert!(matches!(
            parse(&args(&["demo"])).unwrap().command,
            Command::Demo
        ));
        assert!(matches!(
            parse(&args(&[])).unwrap().command,
            Command::Guided(None)
        ));
        assert!(matches!(
            parse(&args(&["a.csv"])).unwrap().command,
            Command::Guided(Some(_))
        ));
        assert!(matches!(
            parse(&args(&["--help"])).unwrap().command,
            Command::Help
        ));
        assert!(matches!(
            parse(&args(&["-V"])).unwrap().command,
            Command::Version
        ));
    }
}
