use super::*;
use crate::app_core_impl::library_fetch::tests::{rig, Does, Rig, LAPTOP};
use crate::app_core_impl::library_view::tests::{opened, opening_quickly, Rig as Library};
use crate::describe::{About, DescribeError, HostDescriber, NO_PICTURE};
use crate::library_fetch::{Downloads, Event, Reach};
use std::sync::Mutex;

/// Apple's model, more or less: says how large each picture was, and keeps the prompts.
#[derive(Default)]
struct Model {
    prompts: Mutex<Vec<String>>,
    /// Answers only once this is free.
    thinks: Mutex<()>,
}

impl HostDescriber for Model {
    fn availability(&self) -> Result<(), String> {
        Ok(())
    }

    fn describe(&self, about: About, prompt: &str, _: u32) -> Result<String, DescribeError> {
        let About::Picture(img) = about else {
            panic!("a library has no texts");
        };
        drop(self.thinks.lock().unwrap());
        self.prompts.lock().unwrap().push(prompt.into());
        let decoded = blaze_decode::decode_bytes(&img.jpeg, None, false).unwrap();
        Ok(format!("{} x {}", decoded.width, decoded.height))
    }
}

fn with_model(core: &mut AppCore) -> Arc<Model> {
    let model = Arc::new(Model::default());
    core.host_describer = Some(model.clone());
    core.native_toast = true;
    model
}

/// At rest on a photo that's only in the cloud, sharp enough for the window.
fn resting(middle: Does, full: Does) -> (Rig, Arc<Model>) {
    let mut r = rig(50, Does::Answers, middle, full, LAPTOP);
    let model = with_model(&mut r.core);
    r.pass(3000);
    (r, model)
}

fn panel(r: &Rig) -> DescribeBody {
    r.core.describe_panel().body
}

fn wait(r: &mut Rig) {
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while r.core.describe_scan.is_some() {
        assert!(std::time::Instant::now() < end, "it never came");
        std::thread::sleep(Duration::from_millis(1));
        r.pass(1);
    }
}

fn ready(text: &str) -> DescribeBody {
    DescribeBody::Ready(text.into())
}

#[test]
fn a_photo_is_described_without_its_original() {
    let (mut r, _model) = resting(Does::Answers, Does::Answers);
    let (seen, before) = (r.on_screen(), r.started(Want::Middle).len());
    r.core.describe_image();
    assert_eq!(panel(&r), DescribeBody::Busy("Describing…"));
    wait(&mut r);
    assert_eq!(panel(&r), ready("1024 x 768"));
    assert_eq!(r.started(Want::Middle).len(), before + 1);
    assert!(r.started(Want::Full).is_empty(), "saving downloads");
    assert_eq!(r.on_screen(), seen);
    // It's kept, and asking again costs nothing.
    r.core.ensure_describe_scan(None);
    r.pass(1000);
    assert_eq!(r.started(Want::Middle).len(), before + 1);
}

#[test]
fn a_question_gets_an_answer() {
    let (mut r, model) = resting(Does::Answers, Does::Never);
    r.core.ask_describe("Which lake is this?".into());
    wait(&mut r);
    assert_eq!(panel(&r), ready("1024 x 768"));
    assert_eq!(*model.prompts.lock().unwrap(), ["Which lake is this?"]);
}

#[test]
fn nothing_is_described_unless_someone_asks() {
    let (mut r, model) = resting(Does::Answers, Does::Never);
    r.core.settings.describe_auto = true;
    r.core.describe_image();
    wait(&mut r);
    for _ in 0..3 {
        r.core.advance(Nav::Forward);
        r.pass(1000);
        assert!(r.core.describe_scan.is_none());
        let offer = DescribeBody::Idle(crate::panels::Offer {
            label: "Describe",
            key: "D".into(),
            action: Action::DescribeImage,
        });
        assert_eq!(panel(&r), offer, "which says to press D");
    }
    r.core.show_overlay();
    assert!(r.core.describe_scan.is_none());
    assert_eq!(model.prompts.lock().unwrap().len(), 1);
}

#[test]
fn it_says_when_the_picture_wont_come_and_the_next_try_is_a_real_one() {
    let mut r = rig(50, Does::Answers, Does::Fails, Does::Never, LAPTOP);
    with_model(&mut r.core);
    r.pass(3000);
    r.core.describe_image();
    wait(&mut r);
    assert_eq!(panel(&r), DescribeBody::Error(NO_PICTURE.into()));
    let tries = r.started(Want::Middle).len();
    r.core.describe_image(); // closes the tab
    r.core.describe_image();
    wait(&mut r);
    assert!(r.started(Want::Middle).len() > tries, "asked at once");
}

#[test]
fn a_connection_that_hangs_ends_in_words() {
    let (mut r, _model) = resting(Does::Never, Does::Never);
    r.core.describe_image();
    r.pass(25_000);
    wait(&mut r);
    assert_eq!(panel(&r), DescribeBody::Error(NO_PICTURE.into()));
}

/// Two originals are being downloaded, and both places are taken.
#[test]
fn it_doesnt_wait_for_other_downloads() {
    let mut r = rig(50, Does::Answers, Does::Never, Does::Never, LAPTOP);
    let _model = with_model(&mut r.core);
    r.fetch().downloads = Downloads::Full;
    r.pass(400);
    r.core.copy_image();
    r.core.advance(Nav::Forward);
    r.pass(1000);
    assert_eq!(r.started(Want::Full).len(), 2);
    let before = r.started(Want::Middle).len();
    r.core.describe_image();
    r.pass(50);
    let asked = r.started(Want::Middle);
    assert_eq!(asked[before..], [1]);
}

#[test]
fn the_original_will_do_when_its_here_first() {
    let (mut r, _model) = resting(Does::Never, Does::Never);
    r.core.copy_image();
    r.core.describe_image();
    r.pass(50);
    let mut bytes = Vec::new();
    let mut e = png::Encoder::new(&mut bytes, 40, 10);
    e.set_color(png::ColorType::Rgb);
    let mut w = e.write_header().unwrap();
    w.write_image_data(&[200; 1200]).unwrap();
    w.finish().unwrap();
    let token = *r.tokens(Want::Full).last().unwrap();
    r.send(
        token,
        Event::File(blaze_source::library::HeldFile {
            bytes: Arc::new(bytes),
            ext: "png".into(),
        }),
    );
    wait(&mut r);
    assert_eq!(panel(&r), ready("40 x 10"));
    assert!(r.fetch().picture_wanted.is_none());
}

#[test]
fn whoever_goes_on_calls_it_off() {
    let (mut r, model) = resting(Does::Never, Does::Never);
    r.core.describe_image();
    r.pass(50);
    assert!(r.fetch().describes(0));
    r.core.advance(Nav::Forward);
    r.pass(100);
    assert!(r.fetch().picture_wanted.is_none());
    assert!(r.core.describe_scan.is_none());
    assert!(model.prompts.lock().unwrap().is_empty());
}

fn library() -> (Library, Arc<Model>) {
    let mut r = opened();
    let model = with_model(&mut r.core);
    (r, model)
}

#[test]
fn the_prompt_says_when_and_where_and_not_which() {
    let (mut r, _model) = library();
    r.jump("b");
    r.pass(300);
    let item = r.core.displayed_item.unwrap();
    let about = r.core.library_context(item);
    assert_eq!(about.location.as_deref(), Some("Coal Harbour, Vancouver"));
    assert!(about.datetime.is_some());
    assert_eq!(about.folder, None);
    let id = r.core.source.stable_id(item).unwrap().to_string();
    assert_ne!(about.filename, Some(id));
}

fn finish(r: &mut Library) -> DescribeBody {
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while r.core.describe_scan.is_some() {
        assert!(std::time::Instant::now() < end, "it never came");
        std::thread::sleep(Duration::from_millis(1));
        r.pass(1);
    }
    r.core.describe_panel().body
}

fn picture(w: u32, h: u32) -> Box<blaze_decode::DecodedImage> {
    let srgb = blaze_decode::ColorTransform::srgb();
    let rgba = vec![90; (w * h * 4) as usize];
    Box::new(crate::frame_capture::rgba8_image(rgba, w, h, "Test", srgb))
}

/// The picture a video has in the library. It's small, but a better one could mean downloading all of
/// the film.
#[test]
fn a_video_nobody_has_played_is_described_by_its_picture() {
    let (mut r, _model) = library();
    r.jump("c");
    r.pass(50);
    let video = r.core.displayed_item.unwrap();
    assert!(r.core.library_video(video));
    let before = r.fake.pictures().len();
    r.core.describe_image();
    r.pass(20);
    let asked = r.fake.pictures().split_off(before);
    let here = asked.iter().filter(|p| p.0 == Want::Middle);
    let here: Vec<_> = here.map(|p| p.1).collect();
    assert_eq!(here, [false], "and not from the internet");
    let small = Event::Picture(picture(256, 144));
    let lib = r.core.library.as_ref().unwrap();
    lib.answers(video, Want::Middle, small);
    assert_eq!(finish(&mut r), ready("256 x 144"));
}

#[cfg(target_os = "macos")]
fn grabbed(r: &mut Library) -> Vec<(u64, u64, f64)> {
    let effects = std::mem::take(&mut r.core.effects);
    let grab = |e| match e {
        contract::CoreEffect::GrabVideoFrame {
            request_id,
            session_id,
            at_secs,
            ..
        } => Some((request_id, session_id.0, at_secs)),
        _ => None,
    };
    effects.into_iter().filter_map(grab).collect()
}

/// A video, or a Live Photo's film, at 12.5 seconds.
#[cfg(target_os = "macos")]
fn stopped_at(id: &str) -> (Library, Arc<Model>, u64) {
    use crate::app_core_impl::library_view::tests::films;
    let (mut r, model) = library();
    r.jump(id);
    r.pass(50);
    films(&mut r);
    r.core.toggle_play_pause();
    let film = films(&mut r)[0].2;
    r.core.native_video_opened(film, 75_000, true);
    r.core.native_video_state_changed(film, 2);
    r.core.native_video_progress(film, 12.5, 75.0);
    r.core.native_video_state_changed(film, 3);
    (r, model, film)
}

#[cfg(target_os = "macos")]
#[test]
fn a_video_is_described_as_its_on_screen() {
    for id in ["c", "b"] {
        let (mut r, _model, film) = stopped_at(id);
        r.core.describe_image();
        let asked = grabbed(&mut r);
        assert_eq!(asked.len(), 1);
        assert_eq!((asked[0].1, asked[0].2), (film, 12.5));
        // An answer to some earlier question.
        r.core.library_frame_ready(asked[0].0 - 1, 1, 1, vec![0; 4]);
        r.pass(20);
        assert_eq!(
            r.core.describe_panel().body,
            DescribeBody::Busy("Describing…")
        );
        let frame = picture(1024, 576).pixels;
        r.core.library_frame_ready(asked[0].0, 1024, 576, frame);
        assert_eq!(finish(&mut r), ready("1024 x 576"), "{id}");
        // Further on, it's another picture.
        r.core.native_video_progress(film, 20.0, 75.0);
        r.core.describe_image();
        assert_eq!(grabbed(&mut r)[0].2, 20.0);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn it_says_when_the_player_has_no_frame() {
    use crate::describe::NO_FRAME;
    let (mut r, model, _) = stopped_at("c");
    for wrong in [(0, 0, vec![]), (1024, 576, vec![0; 12])] {
        r.core.ask_describe("What is this?".into());
        let request = grabbed(&mut r)[0].0;
        let (w, h, pixels) = wrong;
        r.core.library_frame_ready(request, w, h, pixels);
        assert_eq!(finish(&mut r), DescribeBody::Error(NO_FRAME.into()));
    }
    assert!(model.prompts.lock().unwrap().is_empty());
}

/// Someone reads one description and waits for another when photos leave the album.
#[test]
fn descriptions_stay_with_their_photos_when_the_album_changes() {
    let (mut r, _model) = library();
    let find = |core: &AppCore, id: &str| {
        (0..core.source.len()).find(|&i| core.source.stable_id(i) == Some(id))
    };
    r.jump("d");
    r.pass(300);
    let (b, d) = (find(&r.core, "b").unwrap(), find(&r.core, "d").unwrap());
    r.core.descriptions.insert(b, Ok("A bay".into()));
    r.core.copy_description();
    assert_eq!(r.core.describe_scan.as_ref().unwrap().item, d);
    r.pass(20);
    let deck = r.core.content_gen;
    r.fake.lose("a");
    r.pass(50);
    r.forward();
    r.pass(50);
    assert_ne!(r.core.content_gen, deck, "it was put up again");
    let (now_b, now_d) = (find(&r.core, "b").unwrap(), find(&r.core, "d").unwrap());
    assert_ne!((b, d), (now_b, now_d));
    assert_eq!(r.core.descriptions.get(&now_b), Some(&Ok("A bay".into())));
    let scan = r.core.describe_scan.as_ref().expect("it goes on");
    assert_eq!((scan.item, scan.copy_when_done), (now_d, true));
    assert!(r.core.library.as_ref().unwrap().describes(now_d));
}

/// The album's first photos are up, and the list of all of them turns out to be another one.
#[test]
fn a_description_goes_on_while_the_album_is_still_coming_in() {
    let mut r = opening_quickly(3);
    with_model(&mut r.core);
    r.forward();
    r.pass(300);
    let (deck, was) = (r.core.content_gen, r.core.displayed_item);
    r.core.describe_image();
    r.pass(20);
    r.rest_comes_with_another();
    // Until its next picture is here, nothing is on screen.
    let shown = r.core.displayed_item.take();
    r.core.poll_describe_scan();
    r.core.displayed_item = shown;
    r.pass(300);
    assert_ne!(r.core.content_gen, deck, "it was put up again");
    assert_eq!(r.at().1.as_deref(), Some("b"));
    let item = r.core.displayed_item.unwrap();
    assert_ne!(Some(item), was);
    let scan = r.core.describe_scan.as_ref().map(|s| s.item);
    assert_eq!(scan, Some(item));
    assert_eq!(
        r.core.describe_panel().body,
        DescribeBody::Busy("Describing…")
    );
    assert!(r.core.library.as_ref().unwrap().describes(item));
}

/// Someone has changed the photo in Photos and wants to see that. The old description isn't its own.
#[test]
fn refresh_starts_over() {
    let (mut r, _model) = library();
    r.core.describe_image();
    r.core.descriptions.insert(3, Ok("Old".into()));
    r.pass(20);
    let deck = r.core.content_gen;
    r.core.dispatch_action(Action::Refresh);
    for _ in 0..200 {
        r.pass(8);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_ne!(r.core.content_gen, deck);
    assert!(r.core.descriptions.is_empty() && r.core.describe_scan.is_none());
    assert!(r.core.library.as_ref().unwrap().picture_wanted.is_none());
    assert!(matches!(
        r.core.describe_panel().body,
        DescribeBody::Idle(_)
    ));
}

/// Nobody answers, and nobody drops the other end either.
#[test]
fn a_worker_doesnt_wait_forever() {
    use crate::describe::{describe_arrival, Arrival, NO_FRAME};
    use std::sync::atomic::{AtomicBool, Ordering};
    let (_to, picture) = std::sync::mpsc::channel();
    let mut arrival = Arrival {
        picture,
        why_not: NO_FRAME,
        patience: Some(Duration::from_millis(150)),
    };
    let model = Model::default();
    let host: Arc<dyn HostDescriber> = Arc::new(model);
    let model = crate::describe::OnHost {
        host,
        max_tokens: 0,
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let turn = Rotation::default();
    let why = describe_arrival(&arrival, turn, "", &model, &cancel).unwrap_err();
    assert_eq!(why.user_message(), NO_FRAME);
    // Without a limit, it stops when it's called off.
    arrival.patience = None;
    let later = Arc::clone(&cancel);
    let called_off = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        later.store(true, Ordering::Relaxed);
    });
    describe_arrival(&arrival, turn, "", &model, &cancel).unwrap_err();
    called_off.join().unwrap();
}

/// The photo someone writes a question about is deleted on their phone in the meantime, and the next one
/// is on screen.
#[test]
fn a_question_never_goes_to_another_photo() {
    let (mut r, model) = library();
    r.jump("d");
    r.pass(300);
    r.core.dispatch_action(Action::AskImage);
    r.fake.lose("d");
    r.pass(300);
    assert_ne!(r.at().1.as_deref(), Some("d"));
    r.core.ask_describe("Who is this?".into());
    r.pass(20);
    assert!(r.core.describe_scan.is_none());
    let said = r.core.toast_native.as_ref().map(|t| t.message.clone());
    let gone = "The photo you asked about isn't here anymore";
    assert_eq!(said.as_deref(), Some(gone));
    // The next question is about what's on screen.
    r.core.dispatch_action(Action::AskImage);
    r.core.ask_describe("And this?".into());
    assert!(r.core.describe_scan.is_some());
    assert!(model.prompts.lock().unwrap().is_empty());
}

/// Another album comes up, and the last picture is still on screen.
#[test]
fn nothing_is_asked_about_a_photo_thats_not_up_yet() {
    let (mut r, _model) = library();
    r.core.presented_epoch = None;
    r.core.current = None;
    r.core.effects.clear();
    r.core.describe_image();
    r.core.dispatch_action(Action::AskImage);
    assert!(r.core.describe_scan.is_none());
    let dialog = |e: &contract::CoreEffect| matches!(e, contract::CoreEffect::ShowDialog(_));
    assert!(!r.core.effects.iter().any(dialog));
}

/// In Low Data Mode browsing only looks on this Mac. Whoever asks may use the internet, also when such a
/// look is under way.
#[test]
fn asking_may_use_the_internet_in_low_data_mode() {
    let mut r = rig(50, Does::Answers, Does::Never, Does::Never, LAPTOP);
    with_model(&mut r.core);
    r.connect(crate::library_fetch::Connection::LowData);
    r.pass(3000);
    assert_eq!(r.reaches(Want::Middle), [Reach::Here]);
    r.core.describe_image();
    r.pass(20);
    assert_eq!(r.reaches(Want::Middle), [Reach::Here, Reach::Away]);
}

/// Someone copies the description of a video's frame and goes on, into an album with other photos.
#[cfg(target_os = "macos")]
#[test]
fn a_frame_finds_its_description_after_the_album_has_changed() {
    let (mut r, _model, _) = stopped_at("c");
    r.core.copy_description();
    let request = grabbed(&mut r)[0].0;
    let deck = r.core.content_gen;
    r.fake.lose("a");
    r.pass(50);
    r.forward();
    r.pass(50);
    assert_ne!(r.core.content_gen, deck, "it was put up again");
    let frame = picture(1024, 576).pixels;
    r.core.library_frame_ready(request, 1024, 576, frame);
    finish(&mut r);
    let texts = r.core.descriptions.values();
    let texts: Vec<_> = texts.collect();
    assert_eq!(texts, [&Ok("1024 x 576".to_string())]);
}

/// A new photo comes while a description waits for Apple's model.
#[test]
fn waiting_for_the_model_survives_a_new_list() {
    let mut r = opening_quickly(3);
    r.forward();
    r.pass(300);
    let was = r.core.displayed_item.unwrap();
    r.core.panels.inspector = Some(InspectorTab::Describe);
    r.core.describe_wait = Some(WaitingForModel {
        item: was,
        question: None,
        frame: Default::default(),
        text: "Not ready.".into(),
        by_itself: true,
        backend: r.core.settings.describe_backend,
        look: r.core.now + Duration::from_secs(3600),
    });
    r.rest_comes_with_another();
    r.pass(300);
    let item = r.core.displayed_item.unwrap();
    assert_ne!(item, was);
    assert!(r.core.waits_for_model(item).is_some());
    // The model comes while the album's new picture is still on its way.
    let _model = with_model(&mut r.core);
    let up = (r.core.presented_epoch.take(), r.core.current.take());
    r.core.describe_wait.as_mut().unwrap().look = r.core.now;
    r.core.tick_model_wait();
    let look = r.core.waits_for_model(item).expect("not forgotten").look;
    assert!(look > r.core.now, "and not asked for in every frame");
    (r.core.presented_epoch, r.core.current) = up;
    r.core.now = look;
    r.core.tick_model_wait();
    assert_eq!(r.core.describe_scan.as_ref().map(|s| s.item), Some(item));
}
