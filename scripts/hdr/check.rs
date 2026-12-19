//! Developer-only, std-only runner. See README.md for usage.
mod measure;
use measure::*;
#[cfg(test)]
mod tests;

use std::{
    env, fs,
    io::BufReader,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread::sleep,
    time::Duration,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const DEFAULT: &str = "pq.png,hlg.png,pq.avif,hlg.avif,pq.heic,hlg.heic,pq.mp4,hlg.mp4,\
pq.mkv,hlg.mkv,pq.8bit.mp4,hlg.8bit.mp4,pq.4k.mp4,hlg.4k.mp4,\
pq.color.png,hlg.color.png,pq.color.avif,hlg.color.avif,pq.color.heic,hlg.color.heic,\
pq.color.mp4,hlg.color.mp4,pq.color.mkv,hlg.color.mkv,pq.color.8bit.mp4,hlg.color.8bit.mp4,\
pq.color.4k.mp4,hlg.color.4k.mp4";
const USAGE: &str = "Run at the repository root:
  check (--app EXECUTABLE | --pid PID) [--cases pq.png,hlg.heic,pq.mp4]
        [--preview | --reference-pid PID] [--rect x,y,w,h] [--canonical] [--wait-ms 2000]
See scripts/hdr/README.md. PID mode measures one already visible card without sending input.";

#[derive(Default)]
struct Options {
    app: Option<PathBuf>,
    pid: Option<u32>,
    reference: Option<u32>,
    preview: bool,
    canonical: bool,
    rect: Option<[usize; 4]>,
    wait_ms: u64,
    cases: Vec<String>,
}

impl Options {
    fn intent(&self) -> &'static str {
        if self.canonical {
            "canonical"
        } else {
            "local"
        }
    }

    fn parse() -> Result<Self> {
        let mut opt = Options {
            wait_ms: 2000,
            ..Default::default()
        };
        let mut args = env::args().skip(1);
        while let Some(key) = args.next() {
            let mut value = || args.next().ok_or("missing value");
            match key.as_str() {
                "--app" => opt.app = Some(PathBuf::from(value()?).canonicalize()?),
                "--pid" => opt.pid = Some(value()?.parse()?),
                "--reference-pid" => opt.reference = Some(value()?.parse()?),
                "--preview" if cfg!(target_os = "macos") => opt.preview = true,
                "--canonical" if cfg!(target_os = "macos") => opt.canonical = true,
                "--cases" => opt.cases = value()?.split(',').map(String::from).collect(),
                "--wait-ms" => opt.wait_ms = value()?.parse()?,
                "--rect" => {
                    let values: Vec<usize> = value()?
                        .split(',')
                        .map(str::parse)
                        .collect::<std::result::Result<_, _>>()?;
                    opt.rect = Some(values.try_into().map_err(|_| "expected --rect x,y,w,h")?);
                }
                _ => return Err(USAGE.into()),
            }
        }
        if opt.cases.is_empty() {
            opt.cases = DEFAULT.split(',').map(String::from).collect();
        }
        if opt.app.is_some() == opt.pid.is_some()
            || (opt.reference.is_some() && opt.preview)
            || ((opt.pid.is_some() || opt.reference.is_some()) && opt.cases.len() != 1)
            || opt.pid == Some(0)
            || opt.reference == Some(0)
        {
            return Err(USAGE.into());
        }
        for name in &opt.cases {
            fixture(name)?;
        }
        Ok(opt)
    }
}

// The file, the grey row's nits, and whether a colour row sits under it.
fn fixture(name: &str) -> Result<(PathBuf, [f32; 6], bool)> {
    let (curve, ext) = name
        .split_once('.')
        .ok_or("expected pq or hlg and an extension")?;
    let nits = match curve {
        "pq" => PQ,
        "hlg" => HLG,
        _ => return Err("unknown transfer".into()),
    };
    // pq.color.mp4 is pq.mp4 with a row of colour patches under the grey one.
    let (color, ext) = match ext.strip_prefix("color.") {
        Some(rest) => (true, rest),
        None => (false, ext),
    };
    let (card, motion) = if color {
        ("color", "color-motion")
    } else {
        ("card", "motion")
    };
    let path = match ext {
        // 10-bit, the usual HDR video; the MKV has no container colour tags.
        "mp4" | "mkv" => format!("scripts/hdr/{curve}-{motion}.{ext}"),
        // 8-bit HEVC Main, and 4K60, which Windows decodes on the GPU.
        "8bit.mp4" => format!("scripts/hdr/{curve}-{motion}-8bit.mp4"),
        "4k.mp4" => format!("scripts/hdr/{curve}-{motion}-4k.mp4"),
        "png" | "avif" | "heic" => {
            format!("crates/blaze-decode/tests/fixtures/hdr/{curve}-{card}.{ext}")
        }
        "jxl" if !color => format!("crates/blaze-decode/tests/fixtures/hdr/{curve}-card.jxl"),
        _ => return Err("unknown card format".into()),
    };
    Ok((PathBuf::from(path).canonicalize()?, nits, color))
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct Window(Child, #[allow(dead_code)] Scratch);
impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
impl Window {
    fn open(app: &Path, fixture: &Path, wait: u64) -> Result<Self> {
        let home = env::temp_dir().join(format!("blaze-hdr-{}", std::process::id()));
        fs::create_dir(&home)?;
        let scratch = Scratch(home.clone());
        let card = home.join(fixture.file_name().unwrap());
        fs::copy(fixture, &card)?;
        let mut cmd = Command::new(app);
        if cfg!(windows) {
            cmd.arg("--new-window");
        }
        cmd.args(["--windowed", "--mute", "--scale", "fit"]);
        let child = cmd
            .arg(card)
            .env("HOME", &home)
            .env("CFFIXED_USER_HOME", &home)
            .env("APPDATA", &home)
            .env("LOCALAPPDATA", &home)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let mut window = Window(child, scratch);
        sleep(Duration::from_millis(wait));
        if let Some(status) = window.0.try_wait()? {
            return Err(format!("test window exited early ({status})").into());
        }
        Ok(window)
    }
}

fn helper(pid: impl ToString, mode: &str) -> Result<Command> {
    let path = env::current_exe()?.with_file_name(format!("capture{}", env::consts::EXE_SUFFIX));
    let mut cmd = Command::new(path);
    cmd.arg(pid.to_string()).arg(mode);
    Ok(cmd)
}

struct Reading {
    display: Display,
    card: Measurement,
}

fn capture(cmd: &mut Command, o: &Options, reference: bool, colors: bool) -> Result<Reading> {
    // Retry only card detection, never a failed brightness measurement.
    // Preview is a fresh process per invocation, so give it one attempt.
    let retries = if reference || o.rect.is_some() { 0 } else { 2 };
    for attempt in 0..=retries {
        let mut child = cmd.stdout(Stdio::piped()).spawn()?;
        let result = read_frame(&mut BufReader::new(child.stdout.take().unwrap()));
        if !child.wait()?.success() {
            return Err("window capture unavailable".into());
        }
        let (display, frame) = result?;
        match frame.measure(if reference { None } else { o.rect }, colors) {
            Ok(card) => return Ok(Reading { display, card }),
            Err(reason) if attempt == retries => {
                return Err(format!(
                    "display {} ({}x{}): {reason}",
                    display.id, frame.width, frame.height
                )
                .into())
            }
            Err(_) => sleep(Duration::from_millis(450)),
        }
    }
    unreachable!()
}

fn toggle(window: &mut Window) -> Result<()> {
    if window.0.try_wait()?.is_some() || !helper(window.0.id(), "toggle")?.status()?.success() {
        return Err("cannot toggle test playback".into());
    }
    sleep(Duration::from_millis(1200));
    Ok(())
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
enum Status {
    Pass,
    Unavailable,
    Fail,
}

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Blaze,
    Reference,
    Playback,
}

fn report(label: &str, r: &Reading, nits: [f32; 6], source: Source) -> Status {
    let d = &r.display;
    let hdr = d.active();
    let reference = source == Source::Reference;
    let headroom = d.potential;
    // Blaze puts reference white at SDR white on Windows too, so compare in its units.
    let white = if cfg!(windows) { d.current.max(1.) } else { 1. };
    let samples = r.card.samples.map(|rgb| rgb.map(|v| v / white));
    let meta = if cfg!(windows) {
        format!(
            "HDR={hdr} white={:.2} headroom={:.2}",
            d.current, d.potential
        )
    } else {
        format!("EDR={:.2}/{:.2}", d.current, d.potential)
    };
    let values = samples.map(mean);
    let target = expected(nits, headroom);
    let mut faults = failures(&samples, target);
    let colors = r.card.colors.map(|c| c.map(|rgb| rgb.map(|v| v / white)));
    let color_target = expected_colors(headroom);
    if let Some(c) = &colors {
        faults.extend(color_failures(c, &color_target));
    }
    // AVPlayerLayer controls the display transform. Require neutral, separated
    // highlights above white, then compare to the actual playing frame on pause.
    if cfg!(target_os = "macos") && source == Source::Playback {
        faults.retain(|&f| !matches!(f, "scale" | "colour" | "gamut"));
        if values[5] <= 1.01 {
            faults.push("no extended range");
        }
    }
    let status = if !hdr {
        Status::Unavailable
    } else if reference || faults.is_empty() {
        Status::Pass
    } else {
        Status::Fail
    };
    let flag = if reference {
        "REFERENCE".into()
    } else {
        format!("{status:?}")
    };
    println!(
        "{label}  display={} {meta}  {flag}  linear={values:.3?}",
        d.id
    );
    if let Some(c) = &colors {
        println!("  colour={c:.3?}");
    }
    if hdr && !reference && !faults.is_empty() {
        println!("  {}", faults.join(", "));
        if faults.contains(&"scale") {
            println!("  target={target:.3?}");
        }
        if faults.contains(&"colour") || faults.contains(&"gamut") {
            println!("  colour target={color_target:.3?}");
        }
    }
    if faults.contains(&"tint") {
        println!("  RGB={samples:.3?}");
    }
    status
}

fn compare(a: &Reading, b: &Reading, label: &str) -> Result<()> {
    if a.display.id != b.display.id {
        return Err("windows are on different displays".into());
    }
    let diff: [f32; 6] = std::array::from_fn(|i| mean(a.card.samples[i]) - mean(b.card.samples[i]));
    println!("  {label}={diff:.3?}");
    if let (Some(x), Some(y)) = (a.card.colors, b.card.colors) {
        let worst = (0..18).fold(0f32, |m, i| m.max((x[i / 3][i % 3] - y[i / 3][i % 3]).abs()));
        println!("  {label} colour, largest channel={worst:.3}");
    }
    Ok(())
}

fn pair(window: &mut Window, o: &Options, playing: bool, colors: bool) -> Result<Reading> {
    toggle(window)?;
    let first = capture(&mut helper(window.0.id(), o.intent())?, o, false, colors)?;
    sleep(Duration::from_millis(500));
    let second = capture(&mut helper(window.0.id(), o.intent())?, o, false, colors)?;
    if first.display.id != second.display.id {
        return Err("window moved during capture".into());
    }
    let a = first.card.counter.ok_or("unreadable frame marker")?;
    let b = second.card.counter.ok_or("unreadable frame marker")?;
    let state = if playing { "play" } else { "pause" };
    println!("  {state} frames {a},{b}");
    if (a != b) != playing || (!playing && b == 0) {
        return Err(format!("could not verify {state} from the frame counter").into());
    }
    Ok(second)
}

fn run_case(name: &str, o: &Options, result: &mut Status) -> Result<()> {
    let (file, nits, colors) = fixture(name)?;
    let mut window = o
        .app
        .as_ref()
        .map(|app| Window::open(app, &file, o.wait_ms))
        .transpose()?;
    let pid = window.as_ref().map(|w| w.0.id()).or(o.pid).unwrap();
    let reading = capture(&mut helper(pid, o.intent())?, o, false, colors)?;
    let video = name.ends_with(".mp4") || name.ends_with(".mkv");
    let label = if video && window.is_some() {
        format!("{name} poster")
    } else {
        name.to_string()
    };
    // Keep a measured failure even if a subsequent capture is unavailable.
    let mut record = |s| *result = (*result).max(s);
    record(report(&label, &reading, nits, Source::Blaze));
    if video {
        if let Some(w) = window.as_mut() {
            let play = pair(w, o, true, colors)?;
            record(report(
                &format!("{name} play"),
                &play,
                nits,
                Source::Playback,
            ));
            compare(&play, &reading, "play minus poster")?;
            let paused = pair(w, o, false, colors)?;
            record(report(
                &format!("{name} pause"),
                &paused,
                nits,
                Source::Playback,
            ));
            compare(&paused, &play, "pause minus play")?;
            let color_moved = match (paused.card.colors, play.card.colors) {
                (Some(p), Some(q)) => !color_failures(&p, &q).is_empty(),
                _ => false,
            };
            if play.display.active()
                && paused.display.active()
                && (color_moved
                    || !failures(&paused.card.samples, play.card.samples.map(mean)).is_empty())
            {
                eprintln!("  pause changed brightness or colour");
                record(Status::Fail);
            }
        }
    }
    drop(window);
    let reference = if o.preview && !video {
        let mut cmd = helper("preview", o.intent())?;
        cmd.arg(file).arg(o.wait_ms.to_string());
        Some(cmd)
    } else {
        o.reference.map(|pid| helper(pid, o.intent())).transpose()?
    };
    if let Some(mut cmd) = reference {
        let other = capture(&mut cmd, o, true, colors)?;
        record(report(name, &other, nits, Source::Reference));
        compare(&reading, &other, "Blaze minus reference")?;
    }
    Ok(())
}

fn main() -> std::process::ExitCode {
    let o = match Options::parse() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            return 2.into();
        }
    };
    let mut result = Status::Pass;
    for name in &o.cases {
        if let Err(e) = run_case(name, &o, &mut result) {
            eprintln!("{name} incomplete: {e}");
            result = result.max(Status::Unavailable)
        }
    }
    match result {
        Status::Pass => 0,
        Status::Fail => 1,
        Status::Unavailable => 2,
    }
    .into()
}
