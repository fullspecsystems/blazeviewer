//! Every file of the audio corpus against what its manifest expects (audio plan §12, §13.3):
//! `BLAZE_AUDIO_CORPUS=<folder> cargo test -p blaze-decode --features ffprobe -- --ignored
//! corpus_expectations --nocapture`. It counts samples, and nothing here says how they sound.

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::audio_input::AudioInput;
use crate::FfAudioDecoder;
use serde_json::Value;

/// Files that don't play, and why. When one of them does, it has to leave this list.
const NOT_PLAYED: &[(&str, &str)] = &[
    ("obscure/adpcm_g722.g722", "not a file type of Blaze's"),
    ("obscure/codec2_3200.c2", "not a file type of Blaze's"),
    ("obscure/realaudio_14k4.ra", "not a file type of Blaze's"),
];

/// How a file came out.
struct Played {
    frames: u64,
    rate: u32,
    channels: u16,
    /// Why it stopped, if that wasn't its end.
    broke: Option<String>,
}

fn play(path: &Path) -> Result<Played, String> {
    let mut song =
        FfAudioDecoder::open_audio(&AudioInput::file(path), 8).map_err(|e| e.to_string())?;
    let (mut samples, mut stalls, mut broke) = (0, 0, None);
    loop {
        match song.read(8192) {
            Ok(s) if s.is_empty() && song.at_eof() => break,
            Ok(s) => samples += s.len() as u64,
            Err(e) if e.is_transient() && stalls < 50 => stalls += 1,
            Err(e) => {
                broke = Some(format!("{e:?}"));
                break;
            }
        }
    }
    Ok(Played {
        frames: samples / u64::from(song.channels().max(1)),
        rate: song.rate(),
        channels: song.channels(),
        broke,
    })
}

/// What's wrong with it, if anything is.
fn check(expect: &Value, came: &Result<Played, String>) -> Option<String> {
    if let Some(outcome) = expect["outcome"].as_str() {
        let refused = outcome.contains("refused");
        let plays = outcome.contains("plays");
        return match came {
            Err(why) => (!refused).then(|| format!("refused ({why}), should be: {outcome}")),
            Ok(p) if p.frames == 0 => Some(format!("no sound, should be: {outcome}")),
            Ok(_) => (!plays).then(|| format!("plays, should be: {outcome}")),
        };
    }
    let p = match came {
        Ok(p) => p,
        Err(why) => return Some(why.clone()),
    };
    if let Some(why) = &p.broke {
        return Some(format!("broke off after {} samples: {why}", p.frames));
    }
    let number = |v: &Value| v.as_u64().or(v.as_f64().map(|n| n as u64));
    let rate = number(&expect["container_rate"]).or(number(&expect["decoded_rate"]));
    if rate.is_some_and(|r| r != u64::from(p.rate)) {
        return Some(format!("{} Hz, not {rate:?}", p.rate));
    }
    if number(&expect["channels"]).is_some_and(|c| c != u64::from(p.channels)) {
        return Some(format!("{} channels", p.channels));
    }
    let samples = &expect["decoded_samples"];
    let exact = number(&samples["exact"]);
    let range = exact.map(|n| (n, n));
    let range = range.or(number(&samples["min"]).zip(number(&samples["max"])));
    range
        .filter(|(min, max)| !(*min..=*max).contains(&p.frames))
        .map(|range| format!("{} samples, not {range:?}", p.frames))
}

#[test]
#[ignore = "needs the audio corpus"]
fn corpus_expectations() {
    let root = std::env::var("BLAZE_AUDIO_CORPUS").expect("BLAZE_AUDIO_CORPUS");
    let root = Path::new(&root);
    let manifest = std::fs::read(root.join("manifest.json")).unwrap();
    let manifest: Value = serde_json::from_slice(&manifest).unwrap();
    let files = manifest["files"].as_array().unwrap().iter();
    // The hours-long ones take most of the time and have formats of the others.
    let long = std::env::var("BLAZE_AUDIO_LONG").is_ok();
    let jobs = files.filter(|f| f["expect"].is_object());
    let jobs: Vec<&Value> = jobs
        .filter(|f| long || !f["file"].as_str().unwrap().starts_with("long/"))
        .collect();
    let next = Mutex::new(jobs.iter());
    let lines = Mutex::new(Vec::new());
    std::thread::scope(|threads| {
        for _ in 0..4 {
            threads.spawn(|| loop {
                let Some(job) = next.lock().unwrap().next() else {
                    break;
                };
                let name = job["file"].as_str().unwrap();
                let began = Instant::now();
                let came = play(&root.join(name));
                let took = began.elapsed();
                let mut wrong = check(&job["expect"], &came);
                if NOT_PLAYED.iter().any(|(n, _)| *n == name) {
                    wrong = match wrong {
                        Some(_) => None,
                        None => Some("plays now".into()),
                    };
                }
                if wrong.is_none() && took > Duration::from_secs(60) {
                    wrong = Some(format!("took {took:?}"));
                }
                lines.lock().unwrap().push((name.to_string(), wrong));
            });
        }
    });
    let mut lines = lines.into_inner().unwrap();
    lines.sort();
    let wrong: Vec<String> = lines
        .iter()
        .filter_map(|(name, wrong)| Some(format!("{name}: {}", wrong.as_ref()?)))
        .collect();
    println!("{} files, {} not as expected", lines.len(), wrong.len());
    for line in &wrong {
        println!("  {line}");
    }
    assert!(lines.len() > 100);
    assert!(wrong.is_empty());
}

/// A chain of songs on one timeline: 6 s at 44.1 kHz, then 6 s at 48 kHz.
#[test]
#[ignore = "needs the audio corpus"]
fn corpus_chained_songs() {
    let root = std::env::var("BLAZE_AUDIO_CORPUS").expect("BLAZE_AUDIO_CORPUS");
    let input = AudioInput::file(Path::new(&root).join("tags/ogg_chained.ogg"));
    let facts = crate::audio_facts(&input, None).unwrap();
    let marks: Vec<_> = facts.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(marks, ["First link", "Second link"]);
    let at = facts.chapters[1].start.as_secs_f64();
    assert!((at - 6.0).abs() < 0.03, "{at}");
    let whole = facts.duration.unwrap().as_secs_f64();
    assert!((whole - 12.0).abs() < 0.06, "{whole}");

    let mut song = FfAudioDecoder::open_audio(&input, 2).unwrap();
    assert_eq!(song.facts(), Some(&facts));
    let all = |song: &mut FfAudioDecoder| {
        let mut frames = 0;
        while !song.at_eof() {
            let got = song.read(4800).unwrap().len() / 2;
            assert!(got <= 4800);
            frames += got;
        }
        frames as f64 / 44_100.0
    };
    assert_eq!((song.rate(), song.channels()), (44_100, 2));
    let played = all(&mut song);
    assert!((played - whole).abs() < 0.03, "{played} of {whole} s");
    // Into the second, back into the first, and to the boundary itself.
    for to in [9.0, 3.0, at, 0.0, 11.5] {
        song.seek(Duration::from_secs_f64(to)).unwrap();
        assert!(!song.at_eof());
        song.read(441).unwrap();
        let here = song.position().as_secs_f64();
        assert!((here - to).abs() < 0.04, "{here}, not {to}");
        let rest = all(&mut song);
        assert!((rest + to - whole).abs() < 0.06, "{rest} s from {to}");
    }
}

/// Where a seek lands: in time, and in the samples of the whole file. `BLAZE_AUDIO_SEEKS` is how many
/// for each file (100 in the plan's §13.4, 12 here).
#[test]
#[ignore = "needs the audio corpus"]
fn corpus_seeks() {
    let root = std::env::var("BLAZE_AUDIO_CORPUS").expect("BLAZE_AUDIO_CORPUS");
    let seeks = std::env::var("BLAZE_AUDIO_SEEKS").ok();
    let seeks: u64 = seeks.and_then(|n| n.parse().ok()).unwrap_or(12);
    let manifest = std::fs::read(Path::new(&root).join("manifest.json")).unwrap();
    let manifest: Value = serde_json::from_slice(&manifest).unwrap();
    let files = manifest["files"].as_array().unwrap().iter();
    let jobs = files.filter(|f| f["expect"].is_object() && f["expect"]["outcome"].is_null());
    let name = |f: &Value| f["file"].as_str().unwrap().to_string();
    let skip = |n: &str| n.starts_with("long/") || NOT_PLAYED.iter().any(|(no, _)| *no == n);
    let jobs: Vec<_> = jobs
        .map(|f| (name(f), f["expect"]["lossless"] == true))
        .collect();
    let next = Mutex::new(jobs.iter().filter(|(n, _)| !skip(n)));
    let lines = Mutex::new(Vec::new());
    std::thread::scope(|threads| {
        for _ in 0..4 {
            threads.spawn(|| loop {
                let Some((name, exact)) = next.lock().unwrap().next() else {
                    break;
                };
                let line = seek_around(&Path::new(&root).join(name), seeks, *exact);
                lines.lock().unwrap().push((name.clone(), line));
            });
        }
    });
    let mut lines = lines.into_inner().unwrap();
    lines.sort();
    let mut wrong = 0;
    for (name, line) in &lines {
        match line {
            Ok(line) => println!("  ok    {name:44} {line}"),
            Err(line) => {
                wrong += 1;
                println!("  WRONG {name:44} {line}");
            }
        }
    }
    println!("{} files, {wrong} wrong", lines.len());
    assert_eq!(wrong, 0);
}

fn seek_around(path: &Path, seeks: u64, exact: bool) -> Result<String, String> {
    let mut song =
        FfAudioDecoder::open_audio(&AudioInput::file(path), 8).map_err(|e| e.to_string())?;
    let channels = usize::from(song.channels());
    let rate = f64::from(song.rate());
    // One channel says where it is.
    let mut all = vec![];
    while !song.at_eof() {
        let got = song.read(8192).map_err(|e| format!("{e:?}"))?;
        all.extend(got.chunks(channels).map(|f| f[0]));
    }
    let length = all.len() as f64 / rate;
    let mut seed = 0x2545_F491_4F6C_DD1D_u64;
    let (mut time_off, mut worst, mut sound_off, mut unsure) = (0.0_f64, 0.0, 0_i64, 0);
    for _ in 0..seeks {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let to = (seed % 10_000) as f64 / 10_000.0 * (length - 0.3).max(0.0);
        song.seek(Duration::from_secs_f64(to))
            .map_err(|e| format!("{e:?}"))?;
        let mut got = vec![];
        song.read(1).map_err(|e| format!("{e:?}"))?;
        let at = song.position().as_secs_f64() - 1.0 / rate;
        while got.len() < 6000 && !song.at_eof() {
            let more = song.read(2048).map_err(|e| format!("{e:?}"))?;
            got.extend(more.chunks(channels).map(|f| f[0]));
        }
        if (at - to).abs() > time_off {
            (time_off, worst) = ((at - to).abs(), to);
        }
        // A lossy decoder needs a moment before its samples are the same as when it plays through.
        let warm = 4096.min(got.len() / 2);
        let part = &got[warm..(warm + 1500).min(got.len())];
        let here = (at * rate).round() as i64 + 1 + warm as i64;
        let error = |by: i64| -> f64 {
            let from = here + by;
            let Some(there) = usize::try_from(from)
                .ok()
                .and_then(|f| all.get(f..f + part.len()))
            else {
                return f64::MAX;
            };
            let sum = part
                .iter()
                .zip(there)
                .map(|(a, b)| f64::from(a - b).powi(2));
            sum.sum::<f64>()
        };
        let reach = (rate * 0.06) as i64;
        let power: f64 = part.iter().map(|&s| f64::from(s).powi(2)).sum();
        let best = (0..=reach)
            .flat_map(|by| [by, -by])
            .map(|by| (error(by), by))
            .fold(
                (f64::MAX, 0),
                |best, new| if new.0 < best.0 { new } else { best },
            );
        // Silence, a steady tone and square waves fit in several places.
        if !exact && error(0) < power * 0.02 {
            continue;
        }
        if best.0 > power * 0.02 || error(0) <= best.0 * 1.0001 + 1e-9 {
            if error(0) > best.0 * 1.0001 + 1e-9 {
                unsure += 1;
            }
            continue;
        }
        if best.1.abs() > sound_off.abs() {
            sound_off = best.1;
        }
    }
    let line = format!(
        "{:7.2} ms at {worst:.2} s, {sound_off} samples of {rate} Hz off, {unsure} unsure",
        time_off * 1000.0
    );
    // The container's clock can be as coarse as a millisecond.
    let coarse = path.extension().is_some_and(|e| e == "mka");
    let limit = match exact {
        true if coarse => (rate / 1000.0) as i64,
        true => 0,
        false => (rate * 0.0265) as i64,
    };
    // Vorbis is sometimes a part of one of its blocks late.
    let late = if exact { 0.0011 } else { 0.01 };
    if sound_off.abs() > limit || time_off > late {
        return Err(line);
    }
    Ok(line)
}

/// How long it takes in files of hours, from the call to the first sound: the first time and later.
#[test]
#[ignore = "needs the audio corpus"]
fn corpus_seek_times() {
    let root = std::env::var("BLAZE_AUDIO_CORPUS").expect("BLAZE_AUDIO_CORPUS");
    for file in std::fs::read_dir(Path::new(&root).join("long"))
        .unwrap()
        .flatten()
    {
        let input = AudioInput::file(file.path());
        let began = Instant::now();
        let Ok(mut song) = FfAudioDecoder::open_audio(&input, 2) else {
            continue;
        };
        let opened = began.elapsed();
        let length = song.facts().and_then(|f| f.duration).unwrap_or_default();
        let mut times = vec![];
        let mut seed = 77_u64;
        for _ in 0..20 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let to = length.mul_f64((seed >> 33) as f64 / f64::from(1_u32 << 31) * 0.98);
            let began = Instant::now();
            song.seek(to).unwrap();
            assert!(!song.read(4800).unwrap().is_empty(), "nothing at {to:?}");
            times.push(began.elapsed());
            assert!(song.position().abs_diff(to) < Duration::from_millis(300));
        }
        let first = times[0];
        times.sort();
        println!(
            "{:34} {:6.0} s  open {opened:>9.1?}  first seek {first:>9.1?}  median {:>9.1?}  longest {:>9.1?}",
            input.display_name(),
            length.as_secs_f64(),
            times[10],
            times[19]
        );
    }
}

/// An hour of MP3 that FFmpeg takes for 45 minutes: the last quarter has to be reachable, too.
#[test]
#[ignore = "needs the audio corpus"]
fn corpus_beyond_the_guessed_end() {
    let root = std::env::var("BLAZE_AUDIO_CORPUS").expect("BLAZE_AUDIO_CORPUS");
    let input = AudioInput::file(Path::new(&root).join("long/music_60min_vbr.mp3"));
    let open = || FfAudioDecoder::open_audio(&input, 2).unwrap();
    let mut straight = open();
    let guess = straight.facts().unwrap().duration.unwrap();
    assert!(guess < Duration::from_secs(3000), "{guess:?}");
    let to = Duration::from_secs(3400);
    let mut left = 3400 * straight.rate() as usize * 2;
    while left > 0 {
        let part = straight.read((left / 2).min(65_536)).unwrap();
        assert!(!part.is_empty());
        left -= part.len();
    }
    let mut song = open();
    let began = Instant::now();
    let at = song.seek(to).unwrap();
    let took = began.elapsed();
    let (there, here) = (straight.read(4096).unwrap(), song.read(4096).unwrap());
    let off = there
        .iter()
        .zip(&here)
        .fold(0.0_f32, |m, (a, b)| m.max((a - b).abs()));
    println!("at {at:?} in {took:?}, off by {off}");
    assert!(at.abs_diff(to) < Duration::from_millis(1) && off < 0.01);
}
