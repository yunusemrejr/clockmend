//! clockmend: put two recordings with disagreeing clocks on one clock.

mod analyze;
mod cli;
mod demo;
mod ffi;
mod json;
mod output;
mod render;
mod words;

use analyze::{Outcome, Settings};
use cli::{Command, Options};
use json::Json;
use plantbench::launch;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

fn main() {
    let code = run();
    std::process::exit(code);
}

fn run() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let parsed = match cli::parse(&args) {
        Ok(p) => p,
        Err(message) => {
            eprintln!("clockmend: {message}");
            return 2;
        }
    };
    let result = match parsed.command {
        Command::Help => {
            print!("{}", cli::HELP);
            Ok(0)
        }
        Command::Version => {
            println!("{}", cli::VERSION);
            Ok(0)
        }
        Command::Demo => run_demo(&parsed.options),
        Command::Align(reference, other) => run_align(&reference, &other, &parsed.options),
        Command::Guided(first) => guided(first, &parsed.options),
    };
    let code = match result {
        Ok(code) => code,
        Err(message) => {
            eprintln!("clockmend: {message}");
            2
        }
    };
    if !parsed.options.json {
        launch::pause_if_own_console();
    }
    code
}

/// One line typed or dropped by the user, without quotes and padding.
fn clean(line: &str) -> String {
    let t = line.trim();
    for q in ['"', '\''] {
        if t.len() >= 2 && t.starts_with(q) && t.ends_with(q) {
            return t[1..t.len() - 1].to_string();
        }
    }
    t.to_string()
}

/// Ask for a file until one exists. `None` means the user chose to stop.
fn ask_file(input: &mut impl BufRead, prompt: &str) -> Result<Option<String>, String> {
    loop {
        print!("{prompt}");
        std::io::stdout().flush().map_err(|e| e.to_string())?;
        let mut line = String::new();
        let read = input
            .read_line(&mut line)
            .map_err(|e| format!("could not read the answer: {e}"))?;
        let answer = clean(&line);
        if read == 0 || answer.is_empty() {
            println!();
            return Ok(None);
        }
        if answer == "demo" {
            return Ok(Some(answer));
        }
        let path = Path::new(&answer);
        if path.is_file() {
            return Ok(Some(answer));
        }
        if path.is_dir() {
            println!("That is a folder, not a file: {answer}");
        } else {
            println!("No such file: {answer}");
        }
        println!("Check the path and try again, or press Enter with nothing to quit.");
    }
}

fn guided(first: Option<PathBuf>, options: &Options) -> Result<i32, String> {
    println!(
        "{}",
        launch::about(
            "clockmend",
            env!("CARGO_PKG_VERSION"),
            "Puts two recordings with disagreeing clocks on one clock."
        )
    );
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let reference = match first {
        Some(p) => p.to_string_lossy().into_owned(),
        None => {
            println!("Drag the first file (the clock to keep) onto this window and press Enter, or type its path.");
            println!("Type demo to try it on made-up data. Press Enter with nothing to quit.");
            match ask_file(&mut input, "Reference file: ")? {
                Some(f) => f,
                None => return Ok(0),
            }
        }
    };
    if reference == "demo" {
        return run_demo(options);
    }
    println!("Now the second file, the one whose clock is to be corrected.");
    let Some(other) = ask_file(&mut input, "Other file: ")? else {
        return Ok(0);
    };
    if other == "demo" {
        return run_demo(options);
    }
    run_align(Path::new(&reference), Path::new(&other), options)
}

/// What a run of the analysis produced and wrote.
struct Done {
    outcome: Outcome,
    corrected: Option<PathBuf>,
    report: PathBuf,
}

fn digest(path: &Path) -> String {
    launch::sha256_hex(path).map_or_else(|_| "unavailable".to_string(), |h| h[..12].to_string())
}

fn align(reference_path: &Path, other_path: &Path, options: &Options) -> Result<Done, String> {
    let inputs = [reference_path, other_path];
    if reference_path
        .canonicalize()
        .is_ok_and(|r| other_path.canonicalize().is_ok_and(|o| o == r))
    {
        return Err("the two files are the same file; the clocks of one file cannot be compared with themselves".to_string());
    }
    let corrected_path = options
        .out
        .clone()
        .unwrap_or_else(|| output::sibling(other_path, "aligned.csv"));
    let report_path = options
        .report
        .clone()
        .unwrap_or_else(|| output::sibling(other_path, "clockmend.html"));
    output::check_destination(&corrected_path, &inputs, "the corrected file", "--out")?;
    output::check_destination(&report_path, &inputs, "the report", "--report")?;
    if corrected_path == report_path {
        return Err("--out and --report name the same file".to_string());
    }
    let reference = analyze::load(reference_path)?;
    let other = analyze::load(other_path)?;
    let settings = Settings {
        max_offset: options.max_offset,
        pairs: options.pairs.clone(),
    };
    let outcome = analyze::analyse(&reference, &other, &settings)?;
    let files = render::Files {
        reference_sha: digest(reference_path),
        other_sha: digest(other_path),
        corrected: analyze::file_name(&corrected_path),
    };
    let (report, corrected) = match &outcome {
        Outcome::Aligned(a) => {
            output::write_corrected(&other, &a.corrected_time, &corrected_path)?;
            (render::aligned(a, &files), Some(corrected_path))
        }
        Outcome::Refused(r) => (render::refused(r, &files), None),
    };
    if let Err(e) = output::write_new(&report_path, report.render().as_bytes()) {
        if let Some(c) = &corrected {
            let _ = std::fs::remove_file(c);
        }
        return Err(e);
    }
    Ok(Done {
        outcome,
        corrected,
        report: report_path,
    })
}

fn open_report(done: &Done, options: &Options) {
    if !options.json && launch::should_open_browser(options.no_open) {
        if let Err(e) = launch::open_in_browser(&done.report) {
            eprintln!("clockmend: could not open the report in a browser: {e}");
        }
    }
}

fn exit_code(outcome: &Outcome) -> i32 {
    match outcome {
        Outcome::Aligned(_) => 0,
        Outcome::Refused(_) => 1,
    }
}

fn print_json(doc: &Json) -> Result<(), String> {
    let mut out = std::io::stdout().lock();
    match out
        .write_all(doc.render().as_bytes())
        .and_then(|()| out.flush())
    {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => {
            Err(format!("could not write the result: {e}"))
        }
        _ => Ok(()),
    }
}

fn names(done: &Done) -> (Option<String>, String) {
    (
        done.corrected.as_deref().map(analyze::file_name),
        analyze::file_name(&done.report),
    )
}

fn run_align(reference: &Path, other: &Path, options: &Options) -> Result<i32, String> {
    let done = align(reference, other, options)?;
    let (corrected, report) = names(&done);
    if options.json {
        let doc = json::document(
            &done.outcome,
            env!("CARGO_PKG_VERSION"),
            corrected.as_deref(),
            Some(&report),
            options.max_offset,
            Vec::new(),
        );
        print_json(&doc)?;
    } else {
        print!("{}", describe(&done, corrected.as_deref(), &report));
    }
    open_report(&done, options);
    Ok(exit_code(&done.outcome))
}

fn describe(done: &Done, corrected: Option<&str>, report: &str) -> String {
    match &done.outcome {
        Outcome::Aligned(a) => output::summary(a, corrected.unwrap_or(""), Some(report)),
        Outcome::Refused(r) => output::refusal_text(r, Some(report)),
    }
}

fn run_demo(options: &Options) -> Result<i32, String> {
    let dir = Path::new(".");
    let planted = demo::write_files(dir, options.jump)?;
    let (historian, plc, unrelated) = (
        Path::new(demo::HISTORIAN),
        Path::new(demo::PLC),
        Path::new(demo::UNRELATED),
    );
    let done = align(historian, plc, options)?;
    let (corrected, report) = names(&done);

    // The same historian against a recording of another plant: it must be refused.
    let settings = Settings {
        max_offset: options.max_offset,
        pairs: Vec::new(),
    };
    let refusal = analyze::analyse(
        &analyze::load(historian)?,
        &analyze::load(unrelated)?,
        &settings,
    )?;

    if options.json {
        let mut extra = vec![(
            "planted",
            match &done.outcome {
                Outcome::Aligned(a) => demo::planted_json(&planted, a),
                Outcome::Refused(_) => Json::Null,
            },
        )];
        extra.push((
            "refusal_check",
            match &refusal {
                Outcome::Refused(r) => Json::Obj(vec![
                    ("file", Json::text(demo::UNRELATED)),
                    ("outcome", Json::text("refused")),
                    ("reason_kind", Json::text(r.kind)),
                    ("reason", Json::Str(r.reason.clone())),
                ]),
                Outcome::Aligned(_) => Json::Obj(vec![
                    ("file", Json::text(demo::UNRELATED)),
                    ("outcome", Json::text("aligned")),
                ]),
            },
        ));
        let doc = json::document(
            &done.outcome,
            env!("CARGO_PKG_VERSION"),
            corrected.as_deref(),
            Some(&report),
            options.max_offset,
            extra,
        );
        print_json(&doc)?;
    } else {
        println!(
            "Wrote {}, {} and {} in this folder.\n",
            demo::HISTORIAN,
            demo::PLC,
            demo::UNRELATED
        );
        print!("{}", describe(&done, corrected.as_deref(), &report));
        if let Outcome::Aligned(a) = &done.outcome {
            println!("\nPlanted against found:");
            for line in demo::compare(&planted, a) {
                println!("  {line}");
            }
        }
        match &refusal {
            Outcome::Refused(r) => println!(
                "\nA recording of another plant, {}, is refused: {}",
                demo::UNRELATED,
                r.reason
            ),
            Outcome::Aligned(a) => println!(
                "\nUnexpected: {} was matched: {}",
                demo::UNRELATED,
                a.verdict
            ),
        }
    }
    open_report(&done, options);
    let refused_as_planned = matches!(refusal, Outcome::Refused(_));
    Ok(if refused_as_planned {
        exit_code(&done.outcome)
    } else {
        1
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_and_padding_are_removed_from_dropped_paths() {
        assert_eq!(clean("  \"/a b/c.csv\"  \n"), "/a b/c.csv");
        assert_eq!(clean("'x.csv'"), "x.csv");
        assert_eq!(clean("plain.csv\r\n"), "plain.csv");
        assert_eq!(clean("\""), "\"");
    }
}
