//! Local QA. Print the authored title layout without paths or movie names.
use std::{env, path::PathBuf};
fn main() -> Result<(), String> {
    let dir = PathBuf::from(env::args_os().nth(1).ok_or("pass a VIDEO_TS directory")?);
    let disc = blaze_dvd::scan(&dir, || false).map_err(|e| format!("{e:?}"))?;
    println!(
        "{} titles, incomplete={}",
        disc.titles.len(),
        disc.incomplete
    );
    for title in disc.titles {
        for (at, _) in title.clock_parts().iter().skip(1) {
            println!(
                "Title {} changes clocks at {:.3} s",
                title.number,
                at.as_secs_f64()
            );
        }
        println!(
            "Title {}{} · {:.3}s · {} chapters · audio {:?} · subtitles {:?}",
            title.number,
            if title.main { " (main)" } else { "" },
            title.duration.as_secs_f64(),
            title.chapters.len(),
            title.languages,
            title.subtitles
        );
    }
    Ok(())
}
