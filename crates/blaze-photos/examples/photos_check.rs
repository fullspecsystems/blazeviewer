//! Tries the real Photos library the way Blaze will (task #88), and prints numbers only: no names,
//! no places, no ids. It changes nothing, and downloads nothing without `--download N`.
//!
//! ⚠ It opens the library of whoever runs it, and macOS asks for access first. Run it only on a Mac
//! whose owner agreed. `scripts/photos-check.sh` wraps it in an app, because macOS ends a program
//! that asks for photos without saying why.
//!
//! What it answers: does our code list, draw, fetch and cancel as it should; are the pictures
//! upright and the right colour (each is compared with the photo's own file); how long it all takes.

#[cfg(not(target_os = "macos"))]
fn main() {
    println!("The Photos library is on the Mac.");
}

/// PhotoKit gives some of its answers on the main thread, so that one has to be free, as it is in
/// the app. The check waits for them on another.
#[cfg(target_os = "macos")]
fn main() {
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRunLoopRun();
    }
    let check = std::thread::spawn(mac::run);
    std::thread::spawn(move || std::process::exit(i32::from(check.join().is_err())));
    loop {
        // SAFETY: no arguments, and this is the main thread's own run loop.
        unsafe { CFRunLoopRun() };
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use blaze_app_core::library_fetch::{Event, PhotoProvider, Sink, Want};
    use blaze_app_core::library_tree::LibraryTree;
    use blaze_app_core::library_view::PhotoLibrary;
    use blaze_decode::DecodedImage;
    use blaze_photos::{access, ask_for_access, Access, PhotosLibrary};
    use blaze_source::library::{CollectionId, LibraryItem, LibraryKind, LibraryOrder};
    use std::cell::Cell;
    use std::collections::BTreeMap;
    use std::sync::{mpsc, Arc, Mutex};
    use std::time::{Duration, Instant};

    /// What it's doing, for the watchdog.
    static DOING: Mutex<&str> = Mutex::new("starting");

    fn doing(what: &'static str) {
        *DOING.lock().unwrap() = what;
    }

    /// Photos can stop answering altogether, also calls without a time limit. Say where, and end.
    fn watch() {
        let minutes = number("--minutes").unwrap_or(10) as u64;
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(minutes * 60));
            println!(
                "STUCK for {minutes} minutes or just slow (--minutes N), while {}",
                DOING.lock().unwrap()
            );
            std::process::exit(2);
        });
    }

    /// How long to wait for one answer. The app gives up sooner.
    const PATIENCE: Duration = Duration::from_secs(60);

    fn ms(t: Duration) -> f64 {
        t.as_secs_f64() * 1e3
    }

    fn spread(mut v: Vec<f64>) -> String {
        if v.is_empty() {
            return "none".into();
        }
        v.sort_by(f64::total_cmp);
        let at = |p: f64| v[((v.len() - 1) as f64 * p) as usize];
        format!(
            "p50 {:.1}, p95 {:.1}, max {:.1} ms ({})",
            at(0.5),
            at(0.95),
            at(1.0),
            v.len()
        )
    }

    fn number(flag: &str) -> Option<usize> {
        let mut args = std::env::args().skip_while(|a| a != flag);
        args.next()?;
        args.next()?.parse().ok()
    }

    /// One request, start to end.
    struct Got {
        took: Duration,
        rough: usize,
        progress: usize,
        end: Option<Event>,
    }

    struct Asker {
        library: Arc<PhotosLibrary>,
        /// No request ever shares a token with an earlier one.
        next: Cell<u64>,
    }

    impl Asker {
        fn ask(&self, item: &LibraryItem, want: Want, network: bool) -> Got {
            let token = self.next.replace(self.next.get() + 1);
            let (sink, answers) = Sink::listening(token..token + 1);
            let t = Instant::now();
            self.library.start(token, &item.id, want, network, &sink);
            let mut got = Got {
                took: Duration::ZERO,
                rough: 0,
                progress: 0,
                end: None,
            };
            while let Ok((_, e)) = answers.recv_timeout(PATIENCE.saturating_sub(t.elapsed())) {
                match e {
                    Event::Progress => got.progress += 1,
                    Event::Rough(_) => got.rough += 1,
                    last => {
                        got.end = Some(last);
                        break;
                    }
                }
            }
            got.took = t.elapsed();
            if got.end.is_none() {
                self.library.cancel(token);
            }
            got
        }
    }

    pub fn run() {
        watch();
        println!("access: {:?}", access());
        doing("waiting for someone to answer macOS's question");
        if access() == Access::NotAsked {
            let (tx, rx) = mpsc::channel();
            ask_for_access(move |a| {
                let _ = tx.send(a);
            });
            println!("asked: {:?}", rx.recv());
        }
        let Some(library) = PhotosLibrary::open().map(Arc::new) else {
            println!("no access, so nothing to check");
            return;
        };

        library.watch(Arc::new(|| {}));
        doing("reading the albums' names");
        let t = Instant::now();
        let tree = LibraryTree::read(|p| library.collections(p));
        let took = t.elapsed();
        let rows = tree.rows(None);
        let folders = rows.iter().filter(|r| r.expanded.is_some()).count();
        println!(
            "tree: {:.1} ms, {} lines at the top, {folders} of them folders",
            ms(took),
            rows.len()
        );

        doing("listing photos");
        for (name, which) in [
            ("all", CollectionId::All),
            ("favorites", CollectionId::Favorites),
        ] {
            let t = Instant::now();
            let items = library.items(&which, LibraryOrder::NewestFirst);
            let took = t.elapsed();
            let undated = items.iter().filter(|i| i.taken.is_none()).count();
            let sizeless = items
                .iter()
                .filter(|i| i.width == 0 || i.height == 0)
                .count();
            println!(
                "{name}: {:.0} ms, {} thousand, undated {undated}, without a size {sizeless}",
                ms(took),
                items.len() / 1000
            );
        }
        let mut n = 0;
        let mut at = CollectionId::All;
        let mut times = Vec::new();
        while let Some(next) = tree.step(&at, 1).cloned().filter(|_| n < 40) {
            let t = Instant::now();
            library.items(&next, LibraryOrder::NewestFirst);
            times.push(ms(t.elapsed()));
            (at, n) = (next, n + 1);
        }
        println!("albums, one after the other: {}", spread(times));

        // Newest ones and some from everywhere, without the videos: their file isn't a picture.
        let mut items = library.items(&CollectionId::All, LibraryOrder::NewestFirst);
        let all = items.len().max(1);
        items.retain(|i| !matches!(i.kind, LibraryKind::Video { .. }));
        let live = items
            .iter()
            .filter(|i| i.kind == LibraryKind::LivePhoto)
            .count();
        println!(
            "of 100 items, {} are photos, {} of them Live Photos; a date reads {:?} long",
            items.len() * 100 / all,
            live * 100 / all,
            library.date_text(0).map(|d| d.chars().count())
        );
        let count = number("--photos").unwrap_or(60);
        let step = (items.len() / count.max(1)).max(1);
        let sample: Vec<_> = items
            .iter()
            .take(count / 2)
            .chain(items.iter().step_by(step))
            .take(count)
            .collect();
        let asker = Asker {
            library,
            next: Cell::new(1),
        };
        doing("getting pictures that are on this Mac");
        without_downloads(&asker, &sample);
        doing("asking for many and cancelling half");
        stuck_and_cancelled(&asker, &sample);
        doing("downloading");
        if let Some(n) = number("--download") {
            with_downloads(&asker, &items, n);
        } else {
            println!("downloads: not tried (--download N)");
        }
        let (n, slowest) = asker.library.notices();
        println!(
            "changes Photos told us about: {n}, the slowest took {:.1} ms; news to Blaze: {}",
            ms(slowest),
            asker.library.changes()
        );
    }

    fn picture(got: &Got) -> Option<&DecodedImage> {
        match got.end.as_ref()? {
            Event::Picture(p) => Some(p),
            _ => None,
        }
    }

    fn without_downloads(asker: &Asker, sample: &[&LibraryItem]) {
        let mut sizes: BTreeMap<(&str, u32), usize> = BTreeMap::new();
        let mut times: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
        let (mut files, mut missing, mut unknown) = (0, 0, 0);
        let mut off = Vec::new();
        for item in sample {
            let quick = asker.ask(item, Want::Quick, false);
            let middle = asker.ask(item, Want::Middle, false);
            for (name, got) in [("quick", &quick), ("middle", &middle)] {
                times.entry(name).or_default().push(ms(got.took));
                let edge = picture(got).map_or(0, |p| p.width.max(p.height));
                *sizes.entry((name, edge)).or_default() += 1;
            }
            let full = asker.ask(item, Want::Full, false);
            times.entry("file").or_default().push(ms(full.took));
            let Some(Event::File(file)) = full.end else {
                missing += 1;
                continue;
            };
            files += 1;
            let name = format!("photo.{}", file.ext);
            let fit = Some(blaze_decode::FitBox {
                max_width: 256,
                max_height: 256,
            });
            match blaze_decode::decode_named_bytes(&name, &file.bytes, fit, false) {
                Ok(own) => off.extend(
                    picture(&quick)
                        .map(|p| (difference(p, &own, item), own.codec, stored(p, &own))),
                ),
                Err(_) => unknown += 1,
            }
        }
        println!("sizes on this Mac (longer edge, how many): {sizes:?}");
        for (name, t) in times {
            println!("{name}, one at a time: {}", spread(t));
        }
        println!("files here {files}, not here {missing}, here but not decoded by us {unknown}");
        let shape = off.iter().filter(|(d, ..)| d.is_none()).count();
        let mut colour: Vec<f64> = off.iter().filter_map(|(d, ..)| *d).collect();
        colour.sort_by(f64::total_cmp);
        println!(
            "Photos' small picture against the photo's own file: {shape} with another shape; mean difference per colour, 0 to 255: {:?}",
            colour.iter().map(|c| (c * 10.0).round() / 10.0).collect::<Vec<_>>()
        );
        for (d, codec, colours) in off {
            if let Some(d) = d.filter(|d| d.is_nan() || *d > 3.0) {
                println!("  {d:.1} is a {codec}, its own file's colours are {colours}");
            }
        }
    }

    /// The colours our picture of the photo's own file is stored in. Photos' picture is always
    /// Display P3. A profile's own name isn't printed: people can name theirs anything.
    fn stored(photos: &DecodedImage, own: &DecodedImage) -> &'static str {
        // Profiles round their numbers differently.
        let near = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01);
        if own.format != blaze_decode::PixelFormat::Rgba8 {
            "HDR"
        } else if own.color.enabled
            && near(
                own.color.matrix.as_flattened(),
                photos.color.matrix.as_flattened(),
            )
        {
            "Display P3"
        } else if !own.color.enabled {
            "sRGB, or have no profile we use"
        } else {
            "in another profile"
        }
    }

    /// The mean difference of two pictures of one photo on a 16 by 16 grid, or `None` when they
    /// don't have the same shape: one is turned. Colours are compared as they are stored, so a photo
    /// that isn't Display P3 is a little off, and an HDR one more.
    fn difference(a: &DecodedImage, b: &DecodedImage, item: &LibraryItem) -> Option<f64> {
        let tall = |w: u32, h: u32| w < h;
        let square = item.width.abs_diff(item.height) * 20 < item.width;
        if !square
            && (tall(a.width, a.height) != tall(b.width, b.height)
                || tall(a.width, a.height) != tall(item.width, item.height))
        {
            return None;
        }
        if b.format != blaze_decode::PixelFormat::Rgba8 {
            return Some(f64::NAN); // HDR: other numbers altogether
        }
        let cell = |p: &DecodedImage, x: u32, y: u32, c: usize| {
            let (w, h) = (p.width / 16, p.height / 16);
            let mut sum = 0u64;
            for v in y * h..(y + 1) * h {
                for u in x * w..(x + 1) * w {
                    sum +=
                        u64::from(p.pixels[(v as usize * p.width as usize + u as usize) * 4 + c]);
                }
            }
            sum as f64 / f64::from((w * h).max(1))
        };
        let mut sum = 0.0;
        for y in 0..16 {
            for x in 0..16 {
                for c in 0..3 {
                    sum += (cell(a, x, y, c) - cell(b, x, y, c)).abs();
                }
            }
        }
        Some(sum / (16.0 * 16.0 * 3.0))
    }

    /// Many at once, half of them cancelled right away. None of those may answer.
    fn stuck_and_cancelled(asker: &Asker, sample: &[&LibraryItem]) {
        let first = asker.next.replace(asker.next.get() + sample.len() as u64);
        let (sink, answers) = Sink::listening(first..first + sample.len() as u64);
        let t = Instant::now();
        for (i, item) in sample.iter().enumerate() {
            let token = first + i as u64;
            asker
                .library
                .start(token, &item.id, Want::Quick, false, &sink);
            if i % 2 == 1 {
                asker.library.cancel(token);
            }
        }
        let wanted = sample.len().div_ceil(2);
        let mut came = 0;
        let mut late = 0;
        while let Ok((token, _)) = answers.recv_timeout(Duration::from_secs(5)) {
            if (token - first).is_multiple_of(2) {
                came += 1;
                if came == wanted {
                    println!("{wanted} at once: {:.0} ms", ms(t.elapsed()));
                }
            } else {
                late += 1;
            }
        }
        println!("answers: {came} of {wanted}; after a cancel: {late} (a few are fine, Blaze drops them)");
    }

    /// Photos that aren't on this Mac, at most `n` of them, newest first.
    fn with_downloads(asker: &Asker, items: &[LibraryItem], n: usize) {
        // Only photos whose original isn't here, or the answer below would mean nothing. Nor does a
        // request that ran out of time say that it's away.
        let away = |i: &&LibraryItem| {
            let large = i.width.max(i.height) > 2500;
            large && matches!(asker.ask(i, Want::Full, false).end, Some(Event::Failed))
        };
        for item in items.iter().take(5000).filter(away).take(n) {
            let got = asker.ask(item, Want::Middle, true);
            let edge = picture(&got).map(|p| p.width.max(p.height));
            // It wasn't before. If it's here now, Photos fetched all of it for a middle picture.
            let whole = match asker.ask(item, Want::Full, false).end {
                Some(Event::File(_)) => "yes",
                Some(_) => "no",
                None => "no answer",
            };
            println!(
                "middle from iCloud: {:.0} ms, longer edge {edge:?}, {} rough before it, {} signs of progress, original here afterwards: {whole}",
                ms(got.took), got.rough, got.progress
            );
        }
    }
}
