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
    (
        "lossy/mp3_in.avi",
        "a video's container, which has to be identified first",
    ),
    ("obscure/adpcm_g722.g722", "not a file type of Blaze's"),
    ("obscure/codec2_3200.c2", "not a file type of Blaze's"),
    ("obscure/realaudio_14k4.ra", "not a file type of Blaze's"),
    (
        "tags/ogg_chained.ogg",
        "FFmpeg stops at the second song (plan §8.3)",
    ),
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
