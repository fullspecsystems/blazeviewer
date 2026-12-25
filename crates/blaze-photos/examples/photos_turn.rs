//! Tries saving rotations (task #258) in a real Photos library: puts pictures in, turns them the way
//! Blaze does, turns them back, and looks at what Photos has after each step.
//!
//! **Only in a virtual machine**, like `photos_change`, and in an app like it:
//! `photos_turn FOLDER OUT`. A `.mov` with the name of a picture makes the two a Live Photo. What was made
//! of each at the end is written to OUT, to be looked at.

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
    use blaze_app_core::library_change::{Answer, Cant, Change, Changed, PhotoId};
    use blaze_app_core::library_view::PhotoLibrary;
    use blaze_photos::{access, ask_for_access, Access, PhotosLibrary};
    use blaze_source::library::{CollectionId, LibraryOrder};
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};
    use objc2_foundation::{NSArray, NSData, NSDictionary, NSError, NSString};
    use std::path::{Path, PathBuf};
    use std::ptr::{null, NonNull};
    use std::sync::{mpsc, Arc, Mutex};
    use std::time::{Duration, Instant};

    type Any = Retained<AnyObject>;

    fn text(s: impl AsRef<str>) -> Retained<NSString> {
        NSString::from_str(s.as_ref())
    }

    fn url(path: &Path) -> Any {
        let path = text(path.to_string_lossy());
        // SAFETY: a documented class method.
        unsafe { msg_send![class!(NSURL), fileURLWithPath: &*path] }
    }

    fn library() -> Any {
        // SAFETY: a documented class method.
        unsafe { msg_send![class!(PHPhotoLibrary), sharedPhotoLibrary] }
    }

    fn perform(change: impl Fn() + 'static) -> Result<(), String> {
        let (tx, rx) = mpsc::channel();
        let change = RcBlock::new(change);
        let done = RcBlock::new(move |ok: Bool, error: *mut NSError| {
            // SAFETY: PhotoKit passes an error or nil.
            let why = unsafe { error.as_ref() }.map(|e| format!("{} {}", e.domain(), e.code()));
            let _ = tx.send(match ok.as_bool() {
                true => Ok(()),
                false => Err(why.unwrap_or_default()),
            });
        });
        // SAFETY: the documented method with its two blocks.
        unsafe {
            let () = msg_send![&*library(), performChanges: &*change, completionHandler: &*done];
        }
        let answer = rx.recv_timeout(Duration::from_secs(60));
        answer.unwrap_or_else(|_| Err("no answer".into()))
    }

    fn put_in(still: &Path, film: Option<&Path>) -> Option<PhotoId> {
        let (still, film) = (url(still), film.map(url));
        let id = Arc::new(Mutex::new(None));
        let new = id.clone();
        let put = perform(move || {
            // SAFETY: documented methods, inside the block of `performChanges`. 1 is a photo, 9 the film
            // of a Live Photo.
            unsafe {
                let request: Any =
                    msg_send![class!(PHAssetCreationRequest), creationRequestForAsset];
                let none: *const AnyObject = null();
                let () = msg_send![&*request, addResourceWithType: 1isize, fileURL: &*still, options: none];
                if let Some(film) = &film {
                    let () = msg_send![&*request, addResourceWithType: 9isize, fileURL: &**film, options: none];
                }
                let made: Any = msg_send![&*request, placeholderForCreatedAsset];
                let id: Retained<NSString> = msg_send![&*made, localIdentifier];
                *new.lock().unwrap() = Some(id.to_string().into());
            }
        });
        if let Err(why) = put {
            println!("WRONG putting it in: {why}");
        }
        let id = id.lock().unwrap().take();
        id
    }

    fn asset(id: &str) -> Any {
        let ids = NSArray::from_retained_slice(&[text(id)]);
        let none: *const AnyObject = null();
        // SAFETY: a documented class method, and the first of what it finds.
        unsafe {
            let found: Any =
                msg_send![class!(PHAsset), fetchAssetsWithLocalIdentifiers: &*ids, options: none];
            msg_send![&*found, firstObject]
        }
    }

    /// The files Photos keeps of it, by their kind.
    fn files(id: &str) -> Vec<(isize, Any)> {
        // SAFETY: a documented class method, and plain property reads.
        unsafe {
            let all: Retained<NSArray<AnyObject>> =
                msg_send![class!(PHAssetResource), assetResourcesForAsset: &*asset(id)];
            all.iter().map(|f| (msg_send![&*f, type], f)).collect()
        }
    }

    fn write(file: &AnyObject, to: &Path) {
        let (tx, rx) = mpsc::channel();
        let done = RcBlock::new(move |_: *mut NSError| {
            let _ = tx.send(());
        });
        let none: *const AnyObject = null();
        // SAFETY: the documented method with its block.
        unsafe {
            let manager: Any = msg_send![class!(PHAssetResourceManager), defaultManager];
            let () = msg_send![&*manager, writeDataForAssetResource: file, toFile: &*url(to), options: none, completionHandler: &*done];
        }
        let _ = rx.recv_timeout(Duration::from_secs(30));
    }

    /// An edit by another app, which knows nothing of ours.
    fn edit_elsewhere(id: &str, picture: PathBuf) -> Result<(), String> {
        let photo = asset(id);
        let (tx, rx) = mpsc::channel();
        let took = RcBlock::new(move |input: *mut AnyObject, _: NonNull<NSDictionary>| {
            // SAFETY: PhotoKit passes an object or nil.
            let output = unsafe { Retained::retain(input) }.map(|input| {
                // SAFETY: the documented initializers, with a file where Photos wants it.
                unsafe {
                    let output: Any = msg_send![msg_send![class!(PHContentEditingOutput), alloc], initWithContentEditingInput: &*input];
                    let place: Any = msg_send![&*output, renderedContentURL];
                    let place: Retained<NSString> = msg_send![&*place, path];
                    let copied = std::fs::copy(&picture, place.to_string());
                    let data = NSData::with_bytes(b"theirs");
                    let note: Any = msg_send![msg_send![class!(PHAdjustmentData), alloc],
                        initWithFormatIdentifier: &*text("com.example.other"), formatVersion: &*text("1"), data: &*data];
                    let () = msg_send![&*output, setAdjustmentData: &*note];
                    copied.map(|_| output).map_err(|e| e.to_string())
                }
            });
            let _ = tx.send(output.unwrap_or(Err("no input".into())).map(Held));
        });
        let none: *const AnyObject = null();
        // SAFETY: the documented method with its block.
        unsafe {
            let _: usize = msg_send![&*photo, requestContentEditingInputWithOptions: none, completionHandler: &*took];
        }
        let output = rx.recv_timeout(Duration::from_secs(30));
        let output = output.map_err(|_| "no answer".to_string())??.0;
        perform(move || {
            // SAFETY: documented methods, inside the block of `performChanges`.
            unsafe {
                let request: Any =
                    msg_send![class!(PHAssetChangeRequest), changeRequestForAsset: &*photo];
                let () = msg_send![&*request, setContentEditingOutput: &*output];
            }
        })
    }

    /// Revert to Original, in Photos.
    fn revert_elsewhere(id: &str) -> Result<(), String> {
        let photo = asset(id);
        perform(move || {
            // SAFETY: documented methods, inside the block of `performChanges`.
            unsafe {
                let request: Any =
                    msg_send![class!(PHAssetChangeRequest), changeRequestForAsset: &*photo];
                let () = msg_send![&*request, revertAssetContentToOriginal];
            }
        })
    }

    struct Held(Any);
    // SAFETY: handed over once, and then only the other thread's.
    unsafe impl Send for Held {}

    struct Check {
        library: PhotosLibrary,
        failed: i32,
    }

    /// What Photos says about a photo: its size, and the kinds of its files.
    type Look = ((u32, u32), Vec<isize>);

    impl Check {
        fn is<T: PartialEq + std::fmt::Debug>(&mut self, what: &str, is: T, should: T) {
            if is == should {
                println!("ok    {what}: {is:?}");
            } else {
                self.failed += 1;
                println!("WRONG {what}\n      is     {is:?}\n      should {should:?}");
            }
        }

        fn look(&self, id: &PhotoId) -> Look {
            let items = self
                .library
                .items(&CollectionId::All, LibraryOrder::OldestFirst);
            let item = items.iter().find(|i| i.id == *id).expect("it's there");
            let mut kinds: Vec<_> = files(id).iter().map(|f| f.0).collect();
            kinds.sort_unstable();
            ((item.width, item.height), kinds)
        }

        fn ask(&self, change: &Change) -> Option<Answer> {
            let (tx, rx) = mpsc::channel();
            let start = Instant::now();
            let reply = move |answer| drop(tx.send(answer));
            self.library.change(change.clone(), Box::new(reply));
            let answer = rx.recv_timeout(Duration::from_secs(30)).ok();
            println!("      took {} ms", start.elapsed().as_millis());
            answer
        }

        fn turn(&mut self, change: &Change) -> Changed {
            match self.ask(change) {
                Some(Answer::Done(did)) => did,
                other => {
                    self.failed += 1;
                    println!("WRONG {change:?}: {other:?}");
                    Changed::default()
                }
            }
        }

        fn picture(&mut self, still: &Path, out: &Path) -> Option<PhotoId> {
            let film = still.with_extension("mov");
            let id = put_in(still, film.exists().then_some(&film))?;
            let first = self.look(&id);
            let ((w, h), plain) = first.clone();
            println!("      {w}x{h}, files {plain:?}");
            let once = Change::Turn {
                photo: id.clone(),
                turns: 1,
                from: None,
            };
            let did = self.turn(&once);
            // The new picture (5), the note (7), and the new film (10).
            let mut edited = plain.clone();
            edited.extend([5, 7]);
            edited.extend(plain.contains(&9).then_some(10));
            edited.sort_unstable();
            let look = self.look(&id);
            self.is("turned", look, ((h, w), edited.clone()));
            let again = self.turn(&once);
            let look = self.look(&id);
            self.is("turned twice", look, ((w, h), edited.clone()));
            let back = once.undone_by(&did).expect("that can be undone");
            let first_too_soon = self.ask(&back);
            self.is(
                "not out of turn",
                first_too_soon,
                Some(Answer::Cant(Cant::Changed)),
            );
            self.turn(&once.undone_by(&again).expect("that can be undone"));
            let look = self.look(&id);
            self.is("back once", look, ((h, w), edited.clone()));
            self.turn(&back);
            let look = self.look(&id);
            self.is("back where it was, and nothing left", look, first.clone());
            // Someone reverts it in Photos, and Undo would turn it the other way.
            let did = self.turn(&once);
            let back = once.undone_by(&did).expect("that can be undone");
            println!("      reverted elsewhere: {:?}", revert_elsewhere(&id));
            let answer = self.ask(&back);
            self.is("reverted since", answer, Some(Answer::Cant(Cant::Changed)));
            let look = self.look(&id);
            self.is("and left alone", look, first);
            self.turn(&once);
            let name = still.file_stem()?.to_string_lossy().to_string();
            for (kind, file) in files(&id) {
                write(&file, &out.join(format!("{name}-{kind}")));
            }
            Some(id)
        }
    }

    pub fn run() -> i32 {
        std::env::set_var("BLAZE_PHOTOS_CHANGES", "1");
        let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
        let [folder, out] = args.as_slice() else {
            println!("photos_turn FOLDER OUT");
            return 2;
        };
        if access() == Access::NotAsked {
            let (tx, rx) = mpsc::channel();
            ask_for_access(move |answer| {
                let _ = tx.send(answer);
            });
            println!("access: {:?}", rx.recv_timeout(Duration::from_secs(240)));
        }
        let library = PhotosLibrary::open().filter(|_| access() == Access::Allowed);
        let Some(library) = library else {
            println!("no access: {:?}", access());
            return 3;
        };
        let _ = std::fs::create_dir_all(out);
        let mut c = Check { library, failed: 0 };
        let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
        let mut stills: Vec<_> = files.map(|f| f.path()).collect();
        stills.retain(|f| f.extension().is_some_and(|e| e != "mov"));
        stills.sort();
        for still in &stills {
            println!("{}", still.file_name().unwrap().to_string_lossy());
            let moves = |bytes: Vec<u8>| blaze_decode::detect_animation(&bytes).is_some();
            if std::fs::read(still).is_ok_and(moves) {
                let photo = put_in(still, None).expect("it's in");
                let answer = c.ask(&Change::Turn {
                    photo,
                    turns: 1,
                    from: None,
                });
                c.is("not this one", answer, Some(Answer::Cant(Cant::Animated)));
                continue;
            }
            let id = c.picture(still, out);
            // Another app's edit of a plain one: ours is gone, and theirs stays.
            let plain = !still.with_extension("mov").exists();
            let upright = still.file_stem().is_some_and(|n| n == "upright");
            if let Some(photo) = id.filter(|_| plain && upright) {
                c.is(
                    "edited elsewhere",
                    edit_elsewhere(&photo, still.clone()),
                    Ok(()),
                );
                let look = c.look(&photo);
                let turn = Change::Turn {
                    photo: photo.clone(),
                    turns: 1,
                    from: None,
                };
                let answer = c.ask(&turn);
                c.is("left alone", answer, Some(Answer::Cant(Cant::Edited)));
                let now = c.look(&photo);
                c.is("and as it was", now, look);
            }
        }
        println!("{} wrong", c.failed);
        i32::from(c.failed > 0)
    }
}
