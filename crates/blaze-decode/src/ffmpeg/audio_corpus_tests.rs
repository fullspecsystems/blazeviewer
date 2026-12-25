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
