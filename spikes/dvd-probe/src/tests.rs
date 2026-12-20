use super::*;
use oxideav_dvd::disc::DvdDisc;
use oxideav_dvd::ifo::{VideoAspectRatio, VideoStandard};
use oxideav_dvd::spu::{SpuCommand, SubPictureUnit, spdcsq_stm_to_ms};
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("DVD_FIXTURES").expect("see README")).join(name)
}

#[test]
#[ignore = "requires fixtures.sh"]
fn authored_titles() -> Result<()> {
    for (name, standard, aspect, starts) in [
        (
            "ntsc",
            VideoStandard::Ntsc,
            VideoAspectRatio::Ratio16x9,
            [0, 4000, 8000],
        ),
        (
            "pal",
            VideoStandard::Pal,
            VideoAspectRatio::Ratio4x3,
            [0, 4200, 7800],
        ),
    ] {
        let root = fixture(name);
        let titles = scan(&root.join("disc"))?;
        assert_eq!(titles.len(), 2);
        let (extra, feature) = (&titles[0], &titles[1]);
        assert_eq!(extra.duration_ms, 3000);
        assert_eq!(extra.chapters_ms, [0]);
        assert!(extra.subtitles.is_empty());
        assert_eq!(feature.duration_ms, 12000);
        assert_eq!(feature.chapters_ms, starts);
        assert_eq!(feature.audio, [*b"en", *b"fr"]);
        assert_eq!(feature.subtitles, [*b"es"]);
        assert_eq!(feature.video, Some((standard, aspect)));
        assert_eq!(feature.cells.len(), 3);
        assert_eq!(
            extra.cells[0].last_sector + 1,
            feature.cells[0].first_sector
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires fixtures.sh"]
fn image_index() -> Result<()> {
    for name in ["ntsc", "pal"] {
        let root = fixture(name);
        let titles = scan(&root.join("disc"))?;
        let mut image = std::fs::File::open(root.join("disc.iso"))?;
        let auto = DvdDisc::from_reader(&mut image)?;
        let disc = DvdDisc::from_iso9660(&mut image)?;
        let udf = oxideav_dvd::udf::UdfVolume::open(&mut image)?;
        // In 0.0.6 the UDF path reports a partition-relative sector to
        // an absolute reader. Check the exact discrepancy on these dual
        // filesystem images and verify the ISO 9660 plan independently.
        let relative = u64::from(auto.vmgi().unwrap().lba);
        let absolute = u64::from(disc.vmgi().unwrap().lba);
        if relative != absolute {
            assert_eq!(relative + udf.partition_start_sector, absolute);
            let error = auto.enumerate_titles(&mut image).unwrap_err();
            assert!(error.to_string().contains("VMGI_MAT: bad magic"));
        } else {
            assert_eq!(auto.enumerate_titles(&mut image)?.len(), 2);
        }
        assert_eq!(disc.enumerate_titles(&mut image)?.len(), 2);
        for (index, t) in titles.iter().enumerate() {
            let plan = disc.plan_title(&mut image, index as u8 + 1, 1)?;
            assert_eq!(plan.cells, t.cells);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires fixtures.sh"]
fn authored_captions() -> Result<()> {
    for name in ["ntsc", "pal"] {
        let root = fixture(name);
        let titles = scan(&root.join("disc/VIDEO_TS"))?;
        let bytes = std::fs::read(root.join("captions.spu"))?;
        let mut rest = &bytes[..];
        for forced in [true, false] {
            let size = usize::from(u16::from_be_bytes([rest[0], rest[1]]));
            let (packet, tail) = rest.split_at(size);
            rest = tail;
            let spu = SubPictureUnit::parse(packet)?;
            let cues = &spu.control_sequences;
            let command = if forced {
                SpuCommand::ForcedStartDisplay
            } else {
                SpuCommand::StartDisplay
            };
            assert!(cues[0].commands.contains(&command));
            assert!(cues[1].commands.contains(&SpuCommand::StopDisplay));
            assert!(spdcsq_stm_to_ms(cues[1].start_time).abs_diff(2000) < 12);
            let bitmap = spu
                .composite(packet, &titles[1].palette)?
                .expect("visible cue");
            let mut count = 0;
            for (i, pixel) in bitmap.rgba.chunks_exact(4).enumerate() {
                let x = i % usize::from(bitmap.width) + usize::from(bitmap.x);
                let y = i / usize::from(bitmap.width) + usize::from(bitmap.y);
                let visible = ((398..422).contains(&y) && (288..432).contains(&x))
                    || (y == 397 && (288..304).contains(&x));
                if visible {
                    let rgb = match (x, y) {
                        (304..=335, 402..=417) => [255, 0, 0],
                        (352..=383, 402..=417) => [255, 255, 0],
                        _ => [255; 3],
                    };
                    // Allow for RGB -> limited-range YCbCr -> RGB quantization.
                    assert_eq!(pixel[3], 255);
                    for (actual, expected) in pixel.iter().zip(rgb) {
                        assert!(
                            actual.abs_diff(expected) <= 2,
                            "at {x},{y}: {pixel:?} vs {rgb:?}"
                        );
                    }
                    count += 1;
                } else {
                    assert_eq!(pixel[3], 0, "at {x},{y}");
                }
            }
            assert_eq!(count, 144 * 24 + 16);
        }
        assert!(rest.is_empty());
    }
    Ok(())
}

// Every frame and audio sample selected by the plan must match the input to
// the authoring tool. A disc has both titles in one file with a PTS reset.
#[test]
#[ignore = "requires fixtures.sh and ffmpeg"]
fn decoded_media() -> Result<()> {
    for name in ["ntsc", "pal"] {
        let root = fixture(name);
        let titles = scan(&root.join("disc"))?;
        let vob = std::fs::read(root.join("disc/VIDEO_TS/VTS_01_1.VOB"))?;
        for (title, source) in titles.iter().zip(["3.mpg", "main.mpg"]) {
            let reference = stream_hashes(&std::fs::read(root.join(source))?)?;
            assert_eq!(reference.lines().count(), 3);
            let mut plan = Vec::new();
            for cell in &title.cells {
                let start = cell.first_sector as usize * DVD_SECTOR;
                let end = (cell.last_sector as usize + 1) * DVD_SECTOR;
                plan.extend_from_slice(&vob[start..end]);
            }
            assert_eq!(stream_hashes(&plan)?, reference, "{name} {source}");
        }
    }
    Ok(())
}

fn stream_hashes(data: &[u8]) -> Result<String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut ffmpeg = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-i",
            "pipe:0",
            "-map",
            "0:v",
            "-map",
            "0:a",
            "-fps_mode",
            "passthrough",
            "-f",
            "streamhash",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let wrote = ffmpeg.stdin.take().unwrap().write_all(data);
    let output = ffmpeg.wait_with_output()?;
    wrote?;
    assert!(output.status.success());
    Ok(String::from_utf8(output.stdout)?)
}
