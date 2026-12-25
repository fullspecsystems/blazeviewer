//! Tries every change Blaze can make to a Photos library (task #258), on a real one: albums, their
//! order, favorites, undoing each, and with `--delete` the question macOS asks.
//!
//! **Only in a virtual machine.** It makes albums and photos of its own, but nobody's library is the
//! place to find out whether that's true. Anywhere else it ends before it asks for anything.
//!
//! It needs an app around it with a `NSPhotoLibraryUsageDescription`, like `scripts/photos-check.sh`
//! makes one, and a folder of pictures to put into an empty library:
//! `photos_change FOLDER [--many | --delete | --delete-many | --undo | --elsewhere STEP]`.
//! `--undo` tries undoing what someone has changed since. `--many` wants a folder with 2,000. `--elsewhere` does one thing while Blaze is open next to it: `photo`,
//! `album` (a new one with the three oldest), `more` (one more in that) or `rename`.

#[cfg(not(target_os = "macos"))]
fn main() {
    println!("The Photos library is on the Mac.");
}

/// As in `photos_check`: PhotoKit wants the main thread free.
#[cfg(target_os = "macos")]
fn main() {
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRunLoopRun();
    }
    let vm = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "kern.hv_vmm_present"])
        .output();
    if !vm.is_ok_and(|o| o.stdout.starts_with(b"1")) {
        eprintln!("Only in a virtual machine. Nothing was asked for and nothing was changed.");
        std::process::exit(2);
    }
    let check = std::thread::spawn(mac::run);
    std::thread::spawn(move || std::process::exit(check.join().unwrap_or(1)));
    loop {
        // SAFETY: no arguments, and this is the main thread's own run loop.
        unsafe { CFRunLoopRun() };
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use blaze_app_core::library_change::{Answer, Change, Changed, PhotoId};
    use blaze_app_core::library_view::PhotoLibrary;
    use blaze_photos::{access, ask_for_access, Access, PhotosLibrary};
    use blaze_source::library::{CollectionId, LibraryOrder};
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    use objc2_foundation::{NSError, NSString};
    use std::sync::mpsc;
    use std::time::Duration;

    struct Check {
        library: PhotosLibrary,
        failed: i32,
    }

    impl Check {
        fn is<T: PartialEq + std::fmt::Debug>(&mut self, what: &str, is: T, should: T) {
            if is == should {
                println!("ok    {what}");
            } else {
                self.failed += 1;
                println!("WRONG {what}\n      is     {is:?}\n      should {should:?}");
            }
        }

        fn ids(&self, which: &CollectionId) -> Vec<PhotoId> {
            let items = self.library.items(which, LibraryOrder::OldestFirst);
            items.into_iter().map(|i| i.id).collect()
        }

        fn ask(&self, change: &Change, seconds: u64) -> Option<Answer> {
            let (tx, rx) = mpsc::channel();
            let start = std::time::Instant::now();
            let reply = move |answer| drop(tx.send(answer));
            self.library.change(change.clone(), Box::new(reply));
            let answer = rx.recv_timeout(Duration::from_secs(seconds)).ok();
            println!("      took {} ms", start.elapsed().as_millis());
            answer
        }

        /// Photos says it a moment after the change is done.
        fn told_gone(&self, which: &CollectionId, photo: &PhotoId) -> bool {
            let start = std::time::Instant::now();
            while !self.library.gone(which).contains(photo) {
                if start.elapsed() > Duration::from_secs(3) {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            println!("      told after {} ms", start.elapsed().as_millis());
            true
        }

        /// What Photos says is in this album, until it's right.
        fn number(&mut self, what: &str, of: &CollectionId, should: usize) {
            let start = std::time::Instant::now();
            let mut said = Vec::new();
            loop {
                let all = self.library.collections(Some(&CollectionId::Albums));
                let now = all.iter().find(|a| a.id == *of).and_then(|a| a.count);
                let ms = start.elapsed().as_millis();
                if said.last().is_none_or(|(_, n)| *n != now) {
                    said.push((ms, now));
                }
                if now == Some(should) || ms > 3000 {
                    println!("      {what}: {should} in it, Photos said (ms, number) {said:?}");
                    return self.is("the number is right", now, Some(should));
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        }

        /// A change that has to work. What it did.
        fn done(&mut self, what: &str, change: &Change) -> Changed {
            match self.ask(change, 20) {
                Some(Answer::Done(did)) => {
                    println!("ok    {what}: {} changed", did.photos.len());
                    did
                }
                other => {
                    self.failed += 1;
                    println!("WRONG {what}: {other:?}");
                    Changed::default()
                }
            }
        }
    }

    fn put_in(files: Vec<std::path::PathBuf>) {
        let (tx, rx) = mpsc::channel();
        let n = files.len();
        let all = RcBlock::new(move || {
            for file in &files {
                let path = NSString::from_str(&file.to_string_lossy());
                // SAFETY: documented class methods, inside the block of `performChanges`.
                unsafe {
                    let url: Retained<AnyObject> =
                        msg_send![class!(NSURL), fileURLWithPath: &*path];
                    let _: Option<Retained<AnyObject>> = msg_send![
                        class!(PHAssetChangeRequest),
                        creationRequestForAssetFromImageAtFileURL: &*url
                    ];
                }
            }
        });
        let done = RcBlock::new(move |ok: Bool, error: *mut NSError| {
            // SAFETY: PhotoKit passes an error or nil.
            let why = unsafe { error.as_ref() }.map(|e| format!("{} {}", e.domain(), e.code()));
            let _ = tx.send((ok.as_bool(), why));
        });
        // SAFETY: the documented method with its two blocks.
        unsafe {
            let library: Retained<AnyObject> =
                msg_send![class!(PHPhotoLibrary), sharedPhotoLibrary];
            let () = msg_send![&*library, performChanges: &*all, completionHandler: &*done];
        }
        let answer = rx.recv_timeout(Duration::from_secs(120));
        println!("{n} pictures put in: {answer:?}");
    }

    /// Photos of this folder, into the library.
    fn import(folder: &str, most: usize) {
        let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
        let mut files: Vec<_> = files.map(|f| f.path()).collect();
        files.retain(|f| f.extension().is_some_and(|e| e == "jpg"));
        files.sort();
        files.truncate(most);
        for some in files.chunks(250) {
            put_in(some.to_vec());
        }
    }

    pub fn run() -> i32 {
        std::env::set_var("BLAZE_PHOTOS_CHANGES", "1");
        let args: Vec<String> = std::env::args().skip(1).collect();
        if access() == Access::NotAsked {
            println!("asking for access");
            let (tx, rx) = mpsc::channel();
            ask_for_access(move |answer| {
                let _ = tx.send(answer);
            });
            println!("answer: {:?}", rx.recv_timeout(Duration::from_secs(240)));
        }
        if access() != Access::Allowed {
            println!("no access: {:?}", access());
            return 3;
        }
        let Some(library) = PhotosLibrary::open() else {
            println!("it doesn't open");
            return 3;
        };
        // As Blaze does when it opens one. Without it, Photos tells us nothing.
        library.watch(std::sync::Arc::new(|| {}));
        let mut c = Check { library, failed: 0 };
        let has = |what: &str| args.iter().any(|a| a == what);
        let least = if has("--many") { 1500 } else { 8 };
        if c.ids(&CollectionId::All).len() < least {
            let most = if has("--many") { 2000 } else { 8 };
            import(args.first().map_or("", String::as_str), most);
        }
        let photos = c.ids(&CollectionId::All);
        println!("{} photos", photos.len());
        if photos.len() < 8 {
            return 4;
        }
        if let Some(at) = args.iter().position(|a| a == "--elsewhere") {
            return elsewhere(&mut c, &photos, &args[0], &args[at + 1]);
        }
        if has("--undo") {
            undo(&mut c, &photos);
            println!("{} wrong", c.failed);
            return i32::from(c.failed > 0);
        }
        if has("--delete") {
            return delete(&mut c, &photos[..2]);
        }
        if has("--delete-many") {
            return delete(&mut c, &photos[..photos.len() / 2]);
        }
        if has("--many") {
            many(&mut c, &photos);
            println!("{} wrong", c.failed);
            return i32::from(c.failed > 0);
        }
        albums(&mut c, &photos);
        favorites(&mut c, &photos);
        c.is(
            "no photo left the library",
            c.ids(&CollectionId::All),
            photos,
        );
        println!("{} wrong", c.failed);
        i32::from(c.failed > 0)
    }

    fn albums(c: &mut Check, all: &[PhotoId]) {
        let of = |n: &[usize]| n.iter().map(|&i| all[i].clone()).collect::<Vec<_>>();
        let title = "Blaze trial".to_string();
        let photos = of(&[4, 0, 2]);
        let new = Change::NewAlbum { title, photos };
        let made = c.done("a new album", &new);
        let Some(id) = made.album.clone() else {
            c.is("the new album has an id", false, true);
            return;
        };
        let album = CollectionId::Album(id.clone());
        c.is(
            "it has the photos in the order given",
            c.ids(&album),
            of(&[4, 0, 2]),
        );
        let listed = c.library.collections(Some(&CollectionId::Albums));
        let listed = listed.iter().find(|a| a.id == album);
        c.is(
            "it's listed and takes photos",
            listed.map(|a| a.takes_photos),
            Some(true),
        );

        let add = Change::Add {
            photos: of(&[2, 1, 3]),
            to: id.clone(),
        };
        let added = c.done("add three, one of them known", &add);
        c.number("after adding", &album, 5);
        c.is("two were new", added.photos.clone(), of(&[1, 3]));
        let whole = [4, 0, 2, 1, 3];
        c.is("they're at the end", c.ids(&album), of(&whole));
        let again = c.done("add them again", &add);
        c.is("nothing was new", again.photos.len(), 0);

        // Out one after the other, and back the other way around.
        let out = |n: usize| Change::TakeOut {
            photos: of(&[n]),
            from: id.clone(),
        };
        let first = c.done("take out the second", &out(0));
        let told = c.told_gone(&album, &all[0]);
        c.is("it's told to have gone", told, true);
        let second = c.done("take out the third", &out(2));
        c.number("after taking out", &album, 3);
        c.is("three are left", c.ids(&album), of(&[4, 1, 3]));
        for (what, change, did) in [("third", out(2), second), ("second", out(0), first)] {
            let back = change.undone_by(&did).expect("that can be undone");
            c.done(&format!("put the {what} back"), &back);
        }
        c.number("after putting back", &album, 5);
        c.is("everything is where it was", c.ids(&album), of(&whole));
        let both = Change::TakeOut {
            photos: of(&[0, 3]),
            from: id.clone(),
        };
        let did = c.done("take out two at once", &both);
        let back = both.undone_by(&did).expect("that can be undone");
        c.done("put both back", &back);
        c.is(
            "everything is where it was again",
            c.ids(&album),
            of(&whole),
        );

        let drop = new.undone_by(&made).expect("that can be undone");
        let answer = c.ask(&drop, 20);
        c.is(
            "the album isn't dropped with others in it",
            answer,
            Some(Answer::NotAllowed),
        );
        let back = add.undone_by(&added).expect("that can be undone");
        c.done("undo adding", &back);
        println!("macOS should ask about the album now");
        let answer = c.ask(&drop, 300);
        println!("      dropping the album: {answer:?}");
        c.is(
            "dropping it worked",
            matches!(answer, Some(Answer::Done(_))),
            true,
        );
        let listed = c.library.collections(Some(&CollectionId::Albums));
        c.is("it's gone", listed.iter().any(|a| a.id == album), false);
        let answer = c.ask(&add, 20);
        c.is(
            "adding to it isn't allowed",
            matches!(answer, Some(Answer::NotAllowed)),
            true,
        );
    }

    /// Someone has renamed an album since, or hidden a photo in it. Undo leaves it alone.
    fn undo(c: &mut Check, all: &[PhotoId]) {
        use blaze_app_core::library_change::Cant;
        const TITLE: &str = "Blaze trial of undo";
        let new = Change::NewAlbum {
            title: TITLE.into(),
            photos: vec![all[0].clone()],
        };
        let made = c.done("a new album", &new);
        let Some(id) = made.album.clone() else {
            return c.is("the new album has an id", false, true);
        };
        let album = CollectionId::Album(id.clone());
        let title = |c: &Check| {
            let all = c.library.collections(Some(&CollectionId::Albums));
            all.into_iter().find(|a| a.id == album).map(|a| a.title)
        };
        let named = Change::Rename {
            album: id.clone(),
            title: "Birds".into(),
            was: TITLE.into(),
        };
        let did = c.done("another name", &named);
        let back = named.undone_by(&did).expect("that can be undone");
        rename(&id, "Seabirds");
        let answer = c.ask(&back, 20);
        let changed = Some(Answer::Cant(Cant::Changed));
        c.is("that name isn't ours any more", answer, changed);
        let now = title(c);
        c.is("and it stays", now, Some("Seabirds".into()));
        let drop = new.undone_by(&made).expect("that can be undone");
        let answer = c.ask(&drop, 20);
        c.is("nor does it go", answer, Some(Answer::NotAllowed));
        rename(&id, "Birds");
        c.done("undone after all", &back);
        let now = title(c);
        c.is("its first name", now, Some(TITLE.into()));
        let more = Change::Add {
            photos: vec![all[1].clone()],
            to: id.clone(),
        };
        c.done("one more", &more);
        hide(&all[1], true);
        // PhotoKit keeps that one to itself, so macOS asks about the album. Say no.
        let answer = c.ask(&drop, 120);
        c.is("only if someone says so", answer, Some(Answer::Refused));
        hide(&all[1], false);
    }

    /// What someone does in Photos.
    fn hide(id: &str, hidden: bool) {
        let id = NSString::from_str(id);
        let (tx, rx) = mpsc::channel();
        let change = RcBlock::new(move || {
            // SAFETY: documented class methods, inside the block of `performChanges`.
            unsafe {
                let ids: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*id];
                let options: Retained<AnyObject> = msg_send![class!(PHFetchOptions), new];
                let () = msg_send![&*options, setIncludeHiddenAssets: true];
                let found: Retained<AnyObject> = msg_send![
                    class!(PHAsset),
                    fetchAssetsWithLocalIdentifiers: &*ids, options: &*options
                ];
                let photo: Option<Retained<AnyObject>> = msg_send![&*found, firstObject];
                let Some(photo) = photo else { return };
                let edit: Retained<AnyObject> =
                    msg_send![class!(PHAssetChangeRequest), changeRequestForAsset: &*photo];
                let () = msg_send![&*edit, setHidden: hidden];
            }
        });
        let done = RcBlock::new(move |ok: Bool, _: *mut NSError| {
            let _ = tx.send(ok.as_bool());
        });
        // SAFETY: the documented method with its two blocks.
        unsafe {
            let library: Retained<AnyObject> =
                msg_send![class!(PHPhotoLibrary), sharedPhotoLibrary];
            let () = msg_send![&*library, performChanges: &*change, completionHandler: &*done];
        }
        println!(
            "      hidden = {hidden}: {:?}",
            rx.recv_timeout(Duration::from_secs(20))
        );
    }

    fn favorites(c: &mut Check, all: &[PhotoId]) {
        let change = |on| Change::Favorite {
            photos: vec![all[1].clone(), all[3].clone()],
            on,
        };
        let did = c.done("two favorites", &change(true));
        c.is("both are new", did.photos.len(), 2);
        c.is(
            "they're in Favorites",
            c.ids(&CollectionId::Favorites).len(),
            2,
        );
        let again = c.done("again", &change(true));
        c.is("again: nothing", again.photos.len(), 0);
        c.done("no favorites any more", &change(false));
        c.is(
            "Favorites is empty",
            c.ids(&CollectionId::Favorites).len(),
            0,
        );
    }

    /// What someone does on their phone.
    fn elsewhere(c: &mut Check, all: &[PhotoId], folder: &str, step: &str) -> i32 {
        const NAME: &str = "Elsewhere";
        let listed = c.library.collections(Some(&CollectionId::Albums));
        let ours = listed
            .iter()
            .find(|a| a.title == NAME)
            .map(|a| a.id.clone());
        match (step, ours) {
            ("photo", _) => import(folder, 1),
            ("album", _) => {
                let new = Change::NewAlbum {
                    title: NAME.into(),
                    photos: all[..3].to_vec(),
                };
                c.done("a new album", &new);
            }
            ("more", Some(CollectionId::Album(to))) => {
                let photos = vec![all[3].clone()];
                c.done("one more in it", &Change::Add { photos, to });
            }
            ("rename", Some(CollectionId::Album(id))) => rename(&id, "Renamed elsewhere"),
            other => println!("can't do {other:?}"),
        }
        c.failed
    }

    fn rename(id: &str, title: &str) {
        let (id, title) = (NSString::from_str(id), NSString::from_str(title));
        let (tx, rx) = mpsc::channel();
        let change = RcBlock::new(move || {
            // SAFETY: documented class methods, inside the block of `performChanges`.
            unsafe {
                let ids: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*id];
                let nil: *const AnyObject = std::ptr::null();
                let found: Retained<AnyObject> = msg_send![
                    class!(PHAssetCollection),
                    fetchAssetCollectionsWithLocalIdentifiers: &*ids, options: nil
                ];
                let album: Option<Retained<AnyObject>> = msg_send![&*found, firstObject];
                let Some(album) = album else { return };
                let edit: Option<Retained<AnyObject>> = msg_send![
                    class!(PHAssetCollectionChangeRequest),
                    changeRequestForAssetCollection: &*album
                ];
                if let Some(edit) = edit {
                    let () = msg_send![&*edit, setTitle: &*title];
                }
            }
        });
        let done = RcBlock::new(move |ok: Bool, _: *mut NSError| {
            let _ = tx.send(ok.as_bool());
        });
        // SAFETY: the documented method with its two blocks.
        unsafe {
            let library: Retained<AnyObject> =
                msg_send![class!(PHPhotoLibrary), sharedPhotoLibrary];
            let () = msg_send![&*library, performChanges: &*change, completionHandler: &*done];
        }
        println!("renamed: {:?}", rx.recv_timeout(Duration::from_secs(20)));
    }

    /// All of a large album at once.
    fn many(c: &mut Check, all: &[PhotoId]) {
        // In an order of its own, unlike the library's.
        let mut photos = all.to_vec();
        photos.sort_by_key(|id| id.chars().rev().collect::<String>());
        photos.rotate_left(all.len() / 3);
        let new = Change::NewAlbum {
            title: "Blaze trial of many".into(),
            photos: photos.clone(),
        };
        let made = c.done("a new album with all of them", &new);
        let Some(id) = made.album.clone() else {
            return c.is("the new album has an id", false, true);
        };
        let album = CollectionId::Album(id.clone());
        c.is("in the order given", c.ids(&album) == photos, true);
        let some = |every: usize| photos.iter().rev().step_by(every).cloned().collect();
        for (what, every) in [("every third", 3), ("all", 1)] {
            let out = Change::TakeOut {
                photos: some(every),
                from: id.clone(),
            };
            let did = c.done(&format!("take out {what}"), &out);
            let left = photos.len() - did.photos.len();
            c.is("the others are left", c.ids(&album).len(), left);
            let back = out.undone_by(&did).expect("that can be undone");
            c.done("put them back", &back);
            c.is("all is where it was", c.ids(&album) == photos, true);
        }
        for on in [true, false] {
            let photos = photos.clone();
            c.done("favorites", &Change::Favorite { photos, on });
        }
        c.is(
            "none is a favorite",
            c.ids(&CollectionId::Favorites).len(),
            0,
        );
    }

    /// Someone has to answer macOS's question for this one.
    fn delete(c: &mut Check, gone: &[PhotoId]) -> i32 {
        println!("deleting {} photos: macOS should ask now", gone.len());
        let photos = gone.to_vec();
        match c.ask(&Change::Delete { photos }, 300) {
            Some(Answer::Done(did)) => println!("answer: {} deleted", did.photos.len()),
            other => println!("answer: {other:?}"),
        }
        c.told_gone(&CollectionId::All, &gone[0]);
        println!(
            "told to have gone: {}",
            c.library.gone(&CollectionId::All).len()
        );
        println!("photos now: {}", c.ids(&CollectionId::All).len());
        0
    }
}
