# clockmend

clockmend compares two recordings of the same period, works out how far apart their clocks were, and puts both on one clock.

In technical terms: timestamp offset and clock drift between two data logs (for example a historian export and a PLC log), estimated by cross-correlation, with a time-aligned copy of the second log.

## The problem, explained simply

Two people film the same goal on their phones, and afterwards the two videos disagree by a few seconds about when it happened, because no two clocks are set exactly alike. A plant has dozens of clocks: in the controller, in the data archive, in the alarm system. One is three minutes behind, another has been an hour off since the clocks changed in spring, a third loses a little every day. After an incident people lay the records side by side to see what happened first, and with clocks that disagree the order comes out wrong: an effect appears before its cause, and the investigation goes in circles. clockmend takes two records of the same period, finds in the data itself the movements that both systems saw, measures the gap between the clocks and how it grows, and writes a corrected copy of the second file on the first file's clock.

## What you get

![The report of the demo](docs/report.png)

- The first line is the verdict: how far apart the clocks are, whether one drifts, whether one was set during the recording.
- Under it, the same two signals drawn before and after the correction. After it, the lines lie on top of each other.
- The offset in each time window of the recording with the fitted line shows drift as a slope and a clock that was set as a step.
- The match curve shows one sharp peak at the offset. A table lists the signal pairs used, and the corrected copy of your second file is written next to it.

## Try it in one minute

| System | How |
| --- | --- |
| Windows | Download the `.exe` from the [Releases page](https://github.com/yunusemrejr/clockmend/releases/latest) and double-click it. |
| macOS and Linux | `curl -fsSL https://raw.githubusercontent.com/yunusemrejr/clockmend/main/install.sh \| sh` |
| Windows, from a terminal | `irm https://raw.githubusercontent.com/yunusemrejr/clockmend/main/install.ps1 \| iex` |

The files are not code-signed. On Windows, SmartScreen shows "More info > Run anyway". On macOS, a file downloaded with a browser may need `xattr -d com.apple.quarantine <file>`.

Then run:

```
clockmend demo
```

The demo writes three files into the current folder. A historian export (20 signals, a reading every 5 s) and a controller log (8 signals, every 1 s) record two days of one imagined plant. Three controller signals are the same measurements as three historian signals under other names. The controller clock is planted 192.4 s behind and loses 2.0 s per day. The third file comes from another plant and must be refused. The tool should find the offset, the drift and the three pairs, and refuse the third file:

```
Wrote clockmend-demo-historian.csv, clockmend-demo-plc.csv and clockmend-demo-unrelated.csv in this folder.

Reference: clockmend-demo-historian.csv (20 signals, 34561 rows, a reading every 5.0 s)
Other:     clockmend-demo-plc.csv (8 signals, 172801 rows, a reading every 1.0 s)

The other file's clock is 3 min 12.3 s behind the reference and loses 2.0 s per day.

Signal pairs used (3):
  Reference signal  Other signal  Offset    Correlation
  FT101_flow        PLC_FLOW_A    192.40 s  0.92
  TT102_temp        PLC_TEMP_B    192.07 s  0.92
  PT103_press       PLC_PRESS_C   192.08 s  0.92

After the correction the best pair differs by 71 ms.
Corrected copy: clockmend-demo-plc.aligned.csv
Report:         clockmend-demo-plc.clockmend.html

Planted against found:
  Offset: planted 3 min 12.4 s, found 3 min 12.3 s (difference 71 ms)
  Drift: planted 2.0 s per day, found 2.0 s per day (difference 0.04 s per day)

A recording of another plant, clockmend-demo-unrelated.csv, is refused: No shared signal was found. No signal of the second file moves like any signal of the first at any time shift within 2 h 0 min, so there is nothing to measure the clocks against. Both files must record the same period of the same plant, and at least one measurement must be seen by both systems. If the clocks differ by more than 2 h 0 min, widen the range with --max-offset.
```

`clockmend demo --jump` plants one more fault: the controller clock is set 40 s forward half-way. It finds it at the right second (the file has a gap exactly there) and reports the size as 39.3 s.

## Use it on your own data

You need two exports of the same period: the reference (the clock you trust, for example the historian) and the other one (the clock to correct). Each is a CSV or similar text file with a time column and one column per signal; a long layout with a tag column also works. Times can be dates or seconds. For example:

```
timestamp,FT101_flow,TT102_temp
2026-03-09 06:00:00,41.20,67.5
2026-03-09 06:00:05,41.35,67.5
```

```
clockmend historian.csv plc.csv
```

Or start clockmend without arguments, or drop the first file onto it, and it asks for the two files. The corrected copy is written as `plc.aligned.csv` and the report as `plc.clockmend.html`, next to the second file. clockmend never overwrites a file: if either name exists it stops and says so.

| Option | What it does |
| --- | --- |
| `--pair REF=OTHER` | Say that two signals are the same measurement. Can be repeated. |
| `--max-offset 3h` | Largest clock difference to search for. Default 2 h, at most 30 d. |
| `--out FILE` | Name of the corrected copy. |
| `--report FILE` | Name of the HTML report. |
| `--json` | Print the result as JSON and nothing else. |
| `--no-open` | Do not open the report in the browser. |

Exit codes: 0 the corrected copy was written, 1 the evidence was too weak and no file was written, 2 clockmend could not run (wrong option, unreadable file, existing output).

## How to read the result

- **Verdict.** "3 min 12.3 s behind" means the other file stamps every event 3 min 12.3 s earlier than the reference; the corrected copy adds that. "Loses 2.0 s per day" is the drift, applied as well.
- **Clock set.** A named time on the other clock and a size mean the clock was set then. Ask who or what set it: an operator, a time server, a restart.
- **Time zone.** An offset of a whole number of half hours is called out as looking like a time zone or summer-time setting.
- **Left after correction.** The offset that remains when the best pair is compared again. Anything above a second or two is a warning.
- **Pairs table.** Pairs of one physical signal should give the same offset. If they do not, the report says so.

Next step: use the corrected file for the time-ordering of events, and fix the clock of the device so that the next recording needs no repair.

## How it works

1. Both files are reduced to the changes between neighbouring readings, so a constant difference in level does not matter.
2. For every signal of the second file the tool tries many time shifts against the signals of the first and measures how closely the changes match (the correlation). It scans the whole search range coarsely, then refines down to a fraction of a sample.
3. A shift that stands far above the correlation at every other shift is a match. A shared slow trend, which fits at every shift alike, is refused.
4. The record is cut into up to 24 windows and the offset is measured in each, so drift shows as a slope and a clock that was set shows as a step.
5. The pairs are pooled to fit the drift of each stretch with a line fit that ignores outliers.
6. Every timestamp of the second file is moved with the fitted mapping and written to a new file.

The exact rules and their constants are in [docs/how-it-works.md](docs/how-it-works.md).

## What it cannot do

- **A real delay is read as a clock error.** If you pair a tank level with the flow into it and the level really lags the flow by 40 s, clockmend reports 40 s as a clock difference. Pair signals that measure the same quantity, and read the pairs table.
- **Slow trends are not enough.** Two temperatures that both rise during the day are refused with "no sharp match", on purpose. A correction taken from them would be a guess.
- **Drift needs length.** With a 5 s historian against a 1 s controller, one day of record fixed a drift of 2.0 s per day only to about 1 s per day. In the `--jump` demo each half is one day, and the drift came out as 1.8 and 1.1 s per day against 2.0 planted. Offsets are far better (within 0.1 s on the demo).
- **Small settings are invisible.** A clock set by less than 2 s is not reported as a jump.
- **Many settings.** Up to eight stretches (seven jumps). Automatic pairing needs about half of the record to be free of clock settings; with more, name the pairs with `--pair`.
- **A clock set backwards** repeats timestamps in the second file. That has not been tested with clockmend and is not handled.
- **The corrected copy is rewritten.** Values are kept as numbers, but written the shortest way (1.50 becomes 1.5), timestamps become `YYYY-MM-DD HH:MM:SS`, and a long layout becomes a wide one.

## Can I trust it?

- It runs offline, sends nothing anywhere, and never writes to plant equipment. It reads two files and writes two new ones.
- The same input gives the same output; `--json` is byte-identical between runs.
- Release files carry SHA-256 checksums and build provenance.
- The code is small enough to read: a Rust application in `src/`, a C kernel in `core/` (clock mapping and correlation at a shift) and C++ estimation code in `ml/`.
- Tested: the demo with a planted offset, drift and clock set (the tests assert that they are found and that the corrected file lines up within 0.5 s), refusal of unrelated files and of a shared slow trend, a whole-hour offset called out as a time zone, bad files (empty, header only, one row, text, binary, wrong encoding), and the C and C++ code under AddressSanitizer and UndefinedBehaviorSanitizer.
- Not tested: real plant data, and clocks that were set backwards. Reports of wrong results are welcome as issues, ideally with a small file that shows the problem.

## Other tools that are close

- **NTP and chrony** keep a computer's clock right while it runs. They cannot repair a recording that was already made with a wrong clock.
- **PTP (IEEE 1588)** synchronises clocks on a plant network to microseconds, but needs devices and switches that support it, and also only helps from the day it is set up.
- **Cross-correlation in numpy or scipy** does the same arithmetic. You write the pairing, the drift, the clock sets, the corrected file and the report yourself.

## Build from source

```
git clone https://github.com/yunusemrejr/clockmend
cd clockmend
cargo build --release
```

You need Rust 1.82 or newer and a C and a C++ compiler.

## The family

- [tripsleuth](https://github.com/yunusemrejr/tripsleuth): after a shutdown, shows which measurements went wrong first.
- [stepdrift](https://github.com/yunusemrejr/stepdrift): finds the step of a machine cycle that is getting slower.
- [swingtune](https://github.com/yunusemrejr/swingtune): recommends how much detail a data archive can leave out for each signal.
- [fit2st](https://github.com/yunusemrejr/fit2st): learns a formula from past data and writes it as controller code.
- [cyclejitter](https://github.com/yunusemrejr/cyclejitter): checks from a network recording whether devices talk on time.
- [stopsift](https://github.com/yunusemrejr/stopsift): counts running time, cycles and short stops from one signal.
- [taggrammar](https://github.com/yunusemrejr/taggrammar): finds misspelt signal names and matches old names to new ones.
- [trialscout](https://github.com/yunusemrejr/trialscout): suggests the next machine settings to try.
- [tagtwins](https://github.com/yunusemrejr/tagtwins): finds differently named signals that show the same sensor.

All ten share one small library, [plantbench](https://github.com/yunusemrejr/plantbench): the file reader, the numerics and the report pages.

## Licence and credits

MIT, do what you want with it. Made by Yunus Emre Vurgun & Fable 5.2.
