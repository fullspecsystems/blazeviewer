//! **The list of speech models in Settings** (task #305): which there are, what each is good at, which are here,
//! how far a download has got, and which one is in use. Download, Cancel, Remove and Use. The catalog is the
//! host's ([`Transcriber::speech_downloads`]); each model is a component, fetched and kept up to date by
//! [`crate::components`], which the host was given the same catalog for.
//!
//! A model that has come is chosen at once, from the place heard (the mockup JD approved, 2026-12-26). Nothing is
//! downloaded without a click.

use super::*;
use crate::components::State;
use crate::transcription::catalog::SpeechModel;

/// What a row shows.
#[derive(Debug, Clone, PartialEq)]
pub enum ModelState {
    /// Not downloaded: the button says Download.
    Missing,
    /// On its way, from 0 to 1: Cancel.
    Fetching(f64),
    Here,
    /// Here, and the one transcribing.
    InUse,
    /// It was wanted and didn't come, and why, in a sentence: Try Again.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelRow {
    pub name: &'static str,
    pub about: &'static str,
    pub credit: &'static str,
    /// In bytes, for the list ("356 MB").
    pub size: u64,
    /// It needs a graphics card to keep up with playback.
    pub gpu: bool,
    pub state: ModelState,
}

/// Models somebody downloaded and is waiting for: each is chosen when it's there.
#[derive(Debug, Default)]
pub struct ModelList {
    choose: Vec<&'static str>,
}

impl AppCore {
    fn speech_downloads(&self) -> &'static [SpeechModel] {
        self.transcription
            .host
            .as_ref()
            .map_or(&[], |h| h.speech_downloads())
    }

    /// The rows of the list. Empty where the host offers no downloads (the Mac's own engine).
    pub fn speech_model_rows(&self) -> Vec<ModelRow> {
        let in_use = self.transcription_models().1;
        self.speech_downloads()
            .iter()
            .map(|m| {
                let id = m.component.id;
                let trouble = self.components.trouble(id, self.now).map(str::to_string);
                let state = match (self.components.state(id), trouble) {
                    (State::Fetching(done), _) => ModelState::Fetching(done),
                    (State::Ready, _) if in_use.as_deref() == Some(m.model()) => ModelState::InUse,
                    (State::Ready, _) => ModelState::Here,
                    (State::Waiting | State::Missing, Some(why)) => ModelState::Failed(why),
                    (State::Waiting, None) => ModelState::Failed(
                        "It will come when there's an internet connection".into(),
                    ),
                    (State::Missing, None) => ModelState::Missing,
                };
                ModelRow {
                    name: m.name,
                    about: m.about,
                    credit: m.credit,
                    size: m.size(),
                    gpu: m.gpu,
                    state,
                }
            })
            .collect()
    }

    /// Whether a model is downloading, so the list's progress can be redrawn.
    pub fn speech_downloading(&self) -> bool {
        let fetching =
            |m: &SpeechModel| matches!(self.components.state(m.component.id), State::Fetching(_));
        self.speech_downloads().iter().any(fetching)
    }

    /// Download row `i` (Download, or Try Again). It's chosen when it has come.
    pub fn download_speech_model(&mut self, i: usize) {
        let Some(m) = self.speech_downloads().get(i) else {
            return;
        };
        self.components.get(m.component.id, self.now);
        let choose = &mut self.transcription.list.choose;
        if !choose.contains(&m.component.id) {
            choose.push(m.component.id);
        }
    }

    /// Stop row `i`'s download. What has arrived stays, for the next time.
    pub fn cancel_speech_model(&mut self, i: usize) {
        let Some(m) = self.speech_downloads().get(i) else {
            return;
        };
        self.components.stop(m.component.id);
        self.transcription
            .list
            .choose
            .retain(|id| *id != m.component.id);
    }

    /// Delete row `i`'s file. If it was the one in use, the next one there takes over.
    pub fn remove_speech_model(&mut self, i: usize) {
        let Some(m) = self.speech_downloads().get(i) else {
            return;
        };
        self.cancel_speech_model(i);
        self.components.remove(m.component.id, self.now);
        if self.transcription.model.as_deref() == Some(m.model()) {
            self.transcription.model = None;
        }
        if self.settings.speech_model.as_deref() == Some(m.model()) {
            self.remember_speech_model(None);
        }
    }

    /// Transcribe with row `i`, from the place heard, if it's here.
    pub fn choose_speech_model(&mut self, i: usize) {
        let Some(m) = self.speech_downloads().get(i) else {
            return;
        };
        if self.components.state(m.component.id) == State::Ready {
            self.set_transcription_model(m.model());
        }
    }

    /// A model that has come is chosen. The component layer does the fetching and wakes the loop for it.
    pub(super) fn tick_model_list(&mut self) -> Option<Instant> {
        let waiting = self.transcription.list.choose.clone();
        for id in waiting {
            if self.components.state(id) != State::Ready {
                continue;
            }
            self.transcription.list.choose.retain(|w| *w != id);
            let models = self.speech_downloads();
            if let Some(i) = models.iter().position(|m| m.component.id == id) {
                self.choose_speech_model(i);
                self.emit_panels_changed();
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::super::transcription::tests::FakeHost;
    use super::*;
    use crate::components::tests::{component, roots};
    use crate::components::{Components, Kind};
    use crate::model_files::tests::{models, server, set, Does};
    use crate::transcription::fake::Behaviour;

    /// A host whose catalog is one model served by the little test server.
    fn core_with(does: Does, name: &str) -> (AppCore, PathBuf) {
        let (address, _) = server(does);
        let part = component("test-model", Kind::Data, set(address, &["model.bin"]), &[]);
        let catalog: &'static [SpeechModel] = Box::leak(Box::new([SpeechModel {
            name: "Test",
            about: "For the tests",
            credit: "Nobody",
            gpu: false,
            component: part,
        }]));
        let dir = models(name);
        let mut host = FakeHost::with_downloads(Behaviour::Answers, catalog);
        // Like a real host's folder: what came is among its models, after one of its own.
        Arc::get_mut(&mut host).unwrap().models.push("model".into());
        let mut core = crate::app_core_impl::test_support::test_core();
        core.components = Components::new(vec![part], roots(&dir));
        core.set_transcriber(Some(host));
        (core, dir)
    }

    fn until(core: &mut AppCore, done: impl Fn(&[ModelRow]) -> bool) -> Vec<ModelRow> {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            core.now = Instant::now();
            core.components.tick(core.now);
            core.tick_model_list();
            let rows = core.speech_model_rows();
            if done(&rows) || Instant::now() > end {
                return rows;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_download_comes_and_is_chosen_and_remove_takes_it_away() {
        let (mut core, dir) = core_with(Does::Well, "list-well");
        assert_eq!(core.speech_model_rows()[0].state, ModelState::Missing);
        core.download_speech_model(0);
        let rows = until(&mut core, |r| {
            !matches!(r[0].state, ModelState::Fetching(_) | ModelState::Missing)
        });
        assert_eq!(
            rows[0].state,
            ModelState::InUse,
            "chosen as soon as it came"
        );
        assert_eq!(core.transcription.model.as_deref(), Some("model"));
        core.remove_speech_model(0);
        let rows = until(&mut core, |r| r[0].state == ModelState::Missing);
        assert_eq!(rows[0].state, ModelState::Missing);
        assert_eq!(core.transcription.model, None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_download_that_fails_says_why_and_can_be_tried_again() {
        let (mut core, dir) = core_with(Does::Status(429), "list-busy");
        core.download_speech_model(0);
        let rows = until(&mut core, |r| matches!(r[0].state, ModelState::Failed(_)));
        let ModelState::Failed(why) = &rows[0].state else {
            panic!("{rows:?}");
        };
        assert!(!why.is_empty());
        core.cancel_speech_model(0);
        assert!(core.transcription.list.choose.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_chosen_model_is_remembered_and_a_settings_window_keeps_it() {
        let (mut core, dir) = core_with(Does::Well, "list-kept");
        assert!(
            !core.persist_prefs,
            "a test core never writes settings.toml"
        );
        let stale = core.settings.clone();
        core.download_speech_model(0);
        until(&mut core, |r| r[0].state == ModelState::InUse);
        assert_eq!(core.settings.speech_model.as_deref(), Some("model"));
        // A Settings window that was open from before sends its copy back: the choice stays.
        core.apply_settings(stale);
        assert_eq!(core.settings.speech_model.as_deref(), Some("model"));
        // The next start: nothing chosen in memory, the saved one is used.
        core.transcription.model = None;
        assert_eq!(core.transcription_models().1.as_deref(), Some("model"));
        core.remove_speech_model(0);
        assert_eq!(
            core.settings.speech_model, None,
            "a removed model is forgotten"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn without_a_catalog_there_is_no_list() {
        let mut core = crate::app_core_impl::test_support::test_core();
        assert!(core.speech_model_rows().is_empty());
        core.set_transcriber(Some(FakeHost::new(Behaviour::Answers)));
        assert!(
            core.speech_model_rows().is_empty(),
            "a host that offers none"
        );
        core.download_speech_model(0);
        assert!(!core.speech_downloading());
    }
}
