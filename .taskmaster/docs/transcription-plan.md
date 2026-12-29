# Transcription and automatic subtitles (task #305)

Words spoken in a film, a podcast or a song, recognized on this computer: shown as subtitles while it plays, and
later listed in the Transcript tab (#293). The owner, 2026-12-25: "a first pass of audio transcriptions and
realtime automatic subtitles... both use apple's built in transcription engine and allow loading a whisper or
Parakeet model or something." Before the next release.

Nothing is built yet. This plan is for JD to read first; the questions are in §1.

## 1. For JD

**Recommendation.** One engine library for Windows, Linux and loaded models on the Mac: **ggml** (whisper.cpp's
library), which runs both **Whisper** (OpenAI, about 99 languages) and **Parakeet TDT 0.6B v3** (NVIDIA, 25
European languages, much faster on a CPU). On the Mac, **Apple's own engine** (SpeechAnalyzer) on macOS 26 and later,
with nothing to download from us. Models are downloaded only when someone asks, from a named place, and can be
removed. Subtitles come from reading the sound ahead of what's heard, so they're on time and never change once shown.

**Questions:**

1. **The model to suggest** on Windows and Linux. My suggestion: Parakeet v3 (356 MB) when the film's language is one
   of its 25, otherwise Whisper large-v3-turbo (574 MB), and Whisper base (148 MB) for slow computers. Or offer just one?
2. **Downloads** from Hugging Face, after asking, with the size and the source named, a checksum we pin, and a way to
   remove them: is that the right shape? (The request itself tells Hugging Face this computer's address.)
3. **When subtitles appear by themselves:** only when someone picks "Transcribed" in Playback ▸ Subtitle Track, or
   automatically for a film or podcast that has no subtitles in their language?
4. **Translation:** Whisper can write English subtitles for a film in another language. Wanted in the first pass?
5. **The GPU** on Windows and Linux needs ggml's Vulkan backend: about 3 MB more in the download, and the Vulkan SDK
   on the machines that build releases and run CI (Gremlin and the Mac). Install it, or CPU only for now?
6. **While paused**, keep transcribing ahead (costs CPU and battery), and how far: a minute?
7. **The name** in the menu and the tab: "Transcribed (English)"? "Automatic (English)"?

**The answers** (JD, 2026-12-25, with a drawing of a film, a podcast and Settings ▸ Playback):

- **The drawing** "looks pretty good, I think": "Transcribed (English)" as one more row in the subtitle menu, a podcast's words between its
  cover and its waveform, and in Settings a switch and a list of models with a Download button each, and a file of one's own.
- **Switching between models** is wanted: "There can be vast differences between them, so some may work better for different
  circumstances." So changing the model has to be easy, and a change transcribes again from where the person is.
- **By itself:** off at first, and a person who turns it on once can leave it on, so the setting is remembered. Its name is
  **Automatic transcription**, not "Transcribe by itself".
- **Downloads from Hugging Face:** "Yeah, we can provide downloads from Hugging Face if that's allowed." Checked on 2026-12-25: neither the
  terms of service nor the page on rate limits has anything against it. The latter names LM Studio, Jan and ollama as apps that download
  through `/resolve/` addresses, and allows 3,000 of those in 5 minutes for each address without an account (429 beyond that, so say
  so and let the person try again). Whisper's files are MIT. Parakeet is CC-BY-4.0, "ready for commercial/non-commercial use", and needs
  the credit to NVIDIA. This isn't legal advice, and their Supplemental Terms weren't read.
- **The Vulkan SDK** on Gremlin (2026-12-26): "Yeah, go ahead and do that test you want." And: "I think you should be able to pretty much
  implement this feature end to end."
- **The Transcript tab** (#293) comes with it, before the release, after mockups. It needs the words of the whole file, so the job also goes
  on to the end and fills what's before, at the lowest priority, while the tab is open.
  **Its looks** (drawn 2026-12-26, "this looks pretty good"): one layout for recordings and films alike, paragraphs with their times and
  chapters as headings. Any sentence is clicked to go there, the one that's spoken is marked and the text follows it, until somebody
  scrolls away; then a button leads back. A search lists the places by chapter. At the bottom: how far it is, the language and the model.
  Songs and recordings have the tabs Details and Transcript, videos all four, photos and Live Photos none of it.
- **Translation** waits: "a nice win if we can find a reliable way to do it - maybe we can hook into the LLM we use for image
  descriptions" (task #306).
- **Decided by Rowan,** not JD: the list has Parakeet v3 q4_0 and Whisper turbo; the CPU first, and the Vulkan SDK only if the numbers from
  the app ask for it; while paused it goes on until a minute ahead.

## 2. What was measured (Gremlin, 2026-12-25)

**Hardware:** AMD Ryzen 9 9950X (16 cores), NVIDIA RTX 5090, Windows 11 x64. A typical laptop is several times slower,
so the 4-thread CPU runs stand in for a modest computer.

**Engines:** the official whisper.cpp build b5907 (v1.9.6), whose `whisper-cli` and `parakeet-cli` share ggml: the CPU
build, and the CUDA 12.4 build as a stand-in for any GPU backend (Vulkan to be measured, §7). Models from
huggingface.co/ggerganov/whisper.cpp and huggingface.co/ggml-org/parakeet-GGUF.

**Sound:** no owner media. The opening of *Alice's Adventures in Wonderland* (Project Gutenberg #11, public domain;
from "Alice was beginning to get very tired" to "maps and pictures hung upon pegs", 405 words by our count), read by
Windows' "Microsoft David" voice to 16 kHz mono, 127.75 s; the same with pink noise and two tones under it; and 147.6 s
of a passage written for the test, read the same way. Rowan measured Apple's engine with the same Alice text.

**How:** each run is a fresh process, so model loading and starting are included. Whole files are given at once
unless it says pieces. CI wasn't running (an earlier set overlapped a CI build and was thrown away).

### Speed, times real time (higher is better), whole Alice passage

| Model (file) | Size | CPU 8 threads | CPU 4 threads | GPU (CUDA) |
|---|---|---|---|---|
| Whisper base.en | 148 MB | 32× | 25× | 49× |
| Whisper small | 488 MB | 14× | 10× | 34× |
| Whisper large-v3-turbo q5_0 | 574 MB | 4.6× | 2.5× | 50× |
| Parakeet TDT 0.6B v3 q8_0 | 669 MB | 15× | 5.1× | 88× |
| Parakeet TDT 0.6B v3 q4_0 | 356 MB | 19× | 11× | 132× |
| Apple SpeechAnalyzer (Mac Studio, Rowan) | system | 57× (421 s in 7.35 s) | | |

The GPU column includes starting and loading the model, about half a second; over 10 minutes the GPU reaches 61×
(turbo) and 177× (Parakeet q4_0).

### A piece of 30 s, as after a jump (model loading included)

| Model | CPU 8 threads | CPU 4 threads | GPU |
|---|---|---|---|
| Whisper base.en | 1.15 s | 1.63 s | 1.00 s |
| Whisper small | 2.72 s | 3.79 s | 1.44 s |
| Whisper turbo q5_0 | 9.0 s | 16.3 s | 1.21 s |
| Parakeet v3 q8_0 | 1.58 s | 7.08 s | 1.13 s |
| Parakeet v3 q4_0 | 1.17 s | 1.70 s | 0.70 s |

A 1 s clip takes 0.37 s (Parakeet q4_0, CPU) to 4.4 s (turbo, CPU): mostly loading, and for Whisper a full 30 s
window even for one second of sound. Kept loaded in Blaze, a 10 s first piece would be about a third of the 30 s
figure. Apple: first sentence 0.11 s after the start, a jump's next 30 s in 0.64 s (Rowan).

### Memory

| Model | RAM, CPU | RAM, 30 s piece | GPU memory |
|---|---|---|---|
| Whisper base.en | 0.42 GB | 0.31 GB | 0.95 GB |
| Whisper small | 0.89 GB | 0.78 GB | 1.4 GB |
| Whisper turbo q5_0 | 0.94 GB | 0.83 GB | 1.45 GB |
| Parakeet v3 q8_0 | 1.5 GB (128 s) | 0.85 GB | 1.5 GB (30 s), 2.3 GB (128 s) |
| Parakeet v3 q4_0 | 1.2 GB (128 s) | 0.56 GB | 0.8 GB (30 s), 2.0 GB (128 s) |

**Parakeet must be given pieces.** Ten minutes at once took 9.4 GB of RAM and 149 s on the CPU (4× real time, against
19× for two minutes), and 11 GB on the GPU: its attention grows with the square of the length. Whisper works in 30 s
windows by itself. Pieces of 30 s or less keep every model under about 1 GB.

### Wrong words (a wrong, missing or extra word each count as one)

Every model got 0.5% to 2.0% on the clean Alice (base.en worst at 2.0%) and 0.5% to 1.5% with the noise and tones
under it; Apple 0.8% and 2.1% (Rowan, his count). **A synthetic voice is too easy to tell the models apart.** Real
recordings will be worse; NVIDIA and OpenAI publish their own figures for that. Speed and memory are what decide here.

## 3. The engines

| | ggml (whisper.cpp) | sherpa-onnx + ONNX Runtime | Apple SpeechAnalyzer | Windows' own |
|---|---|---|---|---|
| Models | Whisper (all sizes), Parakeet v3 | Whisper, Parakeet v2 and v3, Moonshine | Apple's, from macOS | — |
| Licence | MIT | Apache-2.0, ORT MIT | system API | — |
| Added to the download | ~1 MB compressed (one CPU build), 3.7 MB (all CPU variants) | ORT libraries, several times that | nothing | — |
| GPU | Vulkan (Win, Linux, ARM64), Metal (Mac), CUDA, HIP | CUDA (hundreds of MB), DirectML (old, in maintenance), CoreML | Apple's own | — |
| Notes | One C library for both model families; the same Parakeet files as above | Not measured here; its GPU paths are large or ageing | macOS 26+, 45 language variants, on device | Microphone only, or experimental and kept out of the Store |

**Choice: ggml** on Windows, Linux and for loaded models on the Mac; **Apple's engine** on macOS 26 and later as the
default there. Windows' speech APIs can't take a file or a buffer, or are experimental (`Microsoft.Windows.AI.Speech`,
"not supported for use in production"), so they're out.

**How Blaze links it.** whisper.cpp's C API (`whisper.h`) and Parakeet's (`parakeet.h`), through a small C shim
compiled against pinned headers, the way `dav1d_shim.c` is, with ggml as shared libraries beside the app. The
`whisper-rs` crate (Unlicense) covers Whisper only, not Parakeet, so it would be the second choice.

## 4. Subtitles while it plays

**Read ahead, never guess.** A transcription job has its own decoder, apart from the one that plays (the same input:
the restricted input for songs, the film's for films), so it can run ahead. Its sound is turned into 16 kHz mono with
swresample (already in the Windows FFmpeg), cut at pauses by Silero's voice-activity model (MIT, 0.9 MB, in ggml), into
pieces of 30 s at most (Whisper's window; Parakeet's memory), and each piece gives words with their times. Text
that's still changing (Apple's volatile results) isn't needed: a cue is shown only once it's final, and it's ready
before its time comes.

- **How far ahead:** it starts with a short first piece of about 8 s, so the first words come within about a second
  on a CPU with Parakeet, then goes on in pieces of up to 30 s until it's a minute ahead of what's heard, and keeps it
  so. Paused, it fills that minute and stops (§1 question 6).
- **A jump** to a place already transcribed costs nothing. Elsewhere the piece in progress is cancelled (whisper.cpp
  has an abort callback, checked between steps; for Parakeet, whose pieces take about a second on a CPU, the job
  drops the piece's result if the API has no such hook), and the job starts at the new place, a second or two back so the
  first sentence is whole. Places transcribed before stay in RAM by their time in the recording, so going back is free.
- **At 2×** the job needs twice the speed, plus room: at least 3× real time. On a modest CPU that rules out Whisper
  turbo (2.5× at 4 threads) unless there's a GPU; Parakeet q4_0 (11×) and Whisper base (25×) are fine. When the job
  falls behind, the subtitles that aren't ready are left out rather than shown late, and the bar can say so.
- **Yielding to playback:** one job in the whole app at a time, at below-normal thread priority, with at most half the
  cores (4 by default). If playback reports underruns or dropped frames, the job waits a moment.
- **A film with subtitles keeps them.** The transcription is an extra row in Playback ▸ Subtitle Track
  ("Transcribed (English)"), and Automatic picks a real track in the person's language first (§1 question 3).

## 5. The shared part

**Where:** a `transcription` subsystem in `blaze-app-core` (the rules, testable on their own), the job's orchestration
in `app_core_impl/transcription.rs`, and the engines behind one boundary.

**The boundary**, which both ggml and Apple's engine fit behind:

```rust
/// Words recognized in a piece of sound (task #305). Times are from the start of the recording.
pub struct Word {
    pub start: Duration,
    pub end: Duration,
    pub text: String,
}

pub trait SpeechEngine: Send {
    /// The languages it can take, as BCP 47 tags; `None` from `detect` when it can't tell.
    fn languages(&self) -> Vec<String>;
    fn detect(&mut self, sound: &[f32]) -> Option<String>;
    /// The words in `sound` (16 kHz mono, at `at` in the recording). Returns early, empty, when `cancel` is set.
    fn transcribe(
        &mut self,
        sound: &[f32],
        at: Duration,
        language: &str,
        cancel: &AtomicBool,
    ) -> Result<Vec<Word>, EngineError>;
}
```

On the Mac, Apple's engine is Swift: the Mac bridge registers it as a `SpeechEngine` whose calls go to Swift and wait
for its answer on the job's thread (never the main one). One scheduler, in Rust, for every engine.

**From words to cues** (pure, tested): a cue ends at a sentence's end, a pause of 0.6 s or more, two lines of 42
characters, or 7 seconds, whichever comes first, and lasts at least a second; its end is its last word's plus 0.3 s,
never past the next cue. Apple's sentences can be 25 s long, so this matters for every engine. The cues are
`SubtitleCue`s, and they reach the subtitle engine the way an embedded stream's do: batches through a channel into a
`CueTrack`, as they're made.

**The transcript** of an item, its audio track and its language: the words by time, and which spans are covered.
In RAM only, dropped when the folder is left or memory gets tight; never written. The Transcript tab (#293) reads the
same words, and its Copy and Export are the only ways anything is kept.

**The language:** the audio track's tag; else, for Whisper, its own detection on the first piece with speech (taken
only if it's confident); else the system's language; and always a choice in the menu. Parakeet v3 needs none within
its 25 languages. Apple's engine needs it beforehand (its locales from `supportedLocales`).

## 6. Models

- **Where they come from:** Whisper from huggingface.co/ggerganov/whisper.cpp (MIT), Parakeet v3 from
  huggingface.co/ggml-org/parakeet-GGUF (NVIDIA's CC-BY-4.0: the credit goes in the notices and About). Blaze keeps a
  list of the ones it offers, each with its size, languages, licence, address and SHA-256.
- **Getting one:** Settings shows the list; Download fetches one after saying what and from where, checks it, and
  keeps it in a `models` folder in the app's local data folder (`%LOCALAPPDATA%\BlazeViewer` on Windows; the matching
  local data folders on Linux and the Mac, named like the app's others). Remove deletes it. "Use a model file…" takes a ggml file the
  person already has. Nothing is downloaded without being asked.
- **On the Mac,** Apple's engine needs nothing from us: macOS keeps its language models and fetches one when asked.
- **Privacy:** the only network use is a download that was asked for. The sound, the words and the cues stay in RAM.

## 7. Platforms and the download

| | Engine | GPU | Added |
|---|---|---|---|
| Windows x64 | ggml CPU (AVX2/AVX-512 chosen at run time) | Vulkan | 1–4 MB, +~3 MB with Vulkan |
| Windows ARM64 | ggml CPU (NEON) | Vulkan or OpenCL (Adreno), to be tried | about the same |
| Linux (AppImage) | ggml CPU | Vulkan | about the same |
| macOS | Apple's engine; ggml with Metal for loaded models | Metal | ggml ~1–2 MB |

CUDA isn't shipped: the official build is 700 MB, nearly all of it NVIDIA's libraries. Vulkan needs the Vulkan SDK
when building, and only the GPU driver when running; the numbers above used CUDA because no Vulkan build was at hand,
so Vulkan's own are owed, on Gremlin (RTX 5090 and the AMD iGPU) once the SDK is allowed.

## 8. The first slice, and after

1. **Shared, with a fake engine:** words to cues, the transcript in RAM, the job (pieces, a minute ahead, jumps,
   pause, 2×, cancel, one at a time), and a "Transcribed" row in Subtitle Track. Tested on a fake clock and engine.
2. **ggml on Windows and Linux, CPU:** the C shim, Whisper and Parakeet, a model file chosen by the person (no download
   yet): subtitles for a film or a podcast while it plays. Measured in the app: first words, keeping ahead at 1× and
   2×, playback undisturbed.
3. **Models in Settings:** the list, download, checksum, remove. A mockup first.
4. **Vulkan** on Windows x64, ARM64 and Linux, measured.
5. **The Mac:** Apple's engine (Rowan), and ggml with Metal for loaded models.
6. **The Transcript tab** (#293), from the same words.

Slices 1 and 2 are what I'd build first, after JD's answers to §1.

## Handoff

### Ember · 2026-12-25 · the plan, and the measurements (Windows x64)

- Measured on Gremlin with whisper.cpp b5907's official CPU and CUDA builds and the models above, in a scratch folder
  outside the repo (its path is in `.taskmaster/local/notes.md`): `run.py` runs one engine and reports time, RAM and GPU memory;
  `wer.py` counts wrong words; `audio/` has the synthetic speech, made with `System.Speech` from `speech.txt` and the
  Gutenberg text. A first set overlapped a CI build and was discarded; the tables are from a quiet machine.
- Licences checked against the projects' own files and model cards (whisper.cpp, ggml, Whisper weights, sherpa-onnx,
  ONNX Runtime, Parakeet v2 and v3, Moonshine, Silero VAD, whisper-rs). The ggml-org Parakeet repository says MIT, but
  the model is NVIDIA's CC-BY-4.0, and that's what applies.
- Not measured: sherpa-onnx, Vulkan, Windows ARM64, Linux. Apple's engine: Rowan's figures.

### Rowan · 2026-12-26 · Apple's engine, the Swift half (§8 slice 5)

- **`mac/BlazeSpeech`** is a package of its own: `AppleSpeech.words(in:language:)` takes 16 kHz mono samples and gives words with their
  times in the piece, `state(of:)` says whether macOS has a language, and `fetch` has macOS download one, for a click only. macOS 26 and
  later. Its tests use a voice that macOS writes to a file, and are skipped without the engine or its English.
- **In pieces**, as it will run (a short first one, then up to 30 s, cut at the quietest moment of the last 5 s), on the Mac Studio: the
  first 4 s took 0.1 s, all 421 s took 8.7 s (48 times real time), the slowest piece 0.76 s. Wrong words 0.8% (12 of 1,524), and 1.0%
  with noise (4 of 381), so the cuts cost nothing. `testInPieces` measures it again with any recording.
- **Words keep the space before them** (" was"), so a line is only its words put together. In Chinese and Japanese there are no spaces,
  and Whisper's tokens come the same way. The shared part shouldn't add any.
- **Next:** the class that the Rust side calls by name, as `on_device.rs` does it, once `SpeechEngine` is on main.

### Rowan · 2026-12-26 · What Marco Arment found, and which language is spoken

JD passed on notes about episode 721 of the Accidental Tech Podcast, where Marco Arment (Overcast) tells how he compared models on
thousands of podcast episodes. "We don't have to do all that, but it's interesting to note the homework he did." The notes are secondhand;
a web search didn't find the episode's text to check them. What we take from them:

- **Whisper Turbo** was the most accurate for English podcasts "by a mile" among those fast enough for him. **Parakeet** is very fast and
  has more languages than Apple's, but in English it's usually less accurate than Apple's. So the names in the list should say what each is
  good at, and Turbo is worth having on a graphics card (4.6x on Gremlin's CPU, 50x on its GPU). Others report it differently, so
  switching is the answer, as JD wants.
- **The language comes from the sound,** because what a podcast's data says is often wrong. The same goes for films' tags.
- **Names:** he gives the model the names of the show and its people. Apple's engine takes such a list (`AnalysisContext
  .contextualStrings`), and Whisper a prompt. The title, artist, album and chapter titles in the file's own tags cost nothing. Not in
  the first slices.
- **Times of words** were off by 20 to 70 ms. That's nothing for subtitles.
- **Chapters and clean-up with a language model** need a large one. Not for us now.

**Which language, tried with Apple's engine** (five-second clips of macOS voices, with the engine set to US English each time):

| Spoken | How sure of its words, on average | What `NLLanguageRecognizer` says about the text it wrote |
|---|---|---|
| English, US and British; US with noise | 0.97, 0.94; 0.93 | English 99% |
| French | 0.32 | French 99% |
| German | 0.48 | German 99% |
| Spanish | 0.45 | Spanish 79%, Catalan 20% |
| Italian | 0.22 | Italian 99% |
| Japanese | 0.23 | Indonesian 97%, wrong |

So on the Mac: hear the first piece in the tag's or the system's language (0.2 s). If it's sure, go on. If not, take the language that the
text looks like, hear it again in that one, and keep the surer of the two. That needs no other model. A language that macOS would have to
download is only offered. Whisper's own detection does this for Whisper, and Parakeet needs nothing within its 25. A threshold needs real
recordings, with music and several speakers. The small tool is in `.taskmaster/local/transcription/which-language.swift`.

Desert Ant Labs' Ear, which he uses for this, is under a licence of its own with a limit on the number of devices, so it isn't for us.

### Ember · 2026-12-26 · slice 1a: the rules and the job, with fake engines

- `transcription.rs`: `SpeechEngine` (`model`, `languages`, `detect` → language and how sure, `transcribe`),
  `SoundSource`, `Word` (its text keeps the space before it, Rowan's convention: a line is its words put together),
  and `language()`: the menu, else the sound when an engine is sure of it (0.8), else the tag, else English.
  `cues` (sentence, 0.6 s pause, two lines of 42, 7 s; at least 1 s; never into the next), `plan` (8 s first,
  then 30 s, a minute ahead; a jump starts 1.5 s back; what's done isn't redone), `store` (by item, deck, track,
  language and model; 32 kept; cleared with the folder), `fake` (an engine that answers, late, wrongly, never,
  fails or can't be used, and a sound source whose reads and life can be watched; public, for the shells' tests).
- `app_core_impl/transcription.rs`: `Transcriber` (the host's engines and sound), one job on its own thread for
  the item on screen while it's heard, when asked for (`want_transcription`) or with `settings.automatic_transcription`
  (off by default). Leaving the file drops the job, which cancels its piece and lets go of its sound source. A
  jump cancels a piece that's no longer near. Another model goes on from the place heard, and what the first one
  heard stays. A model that can't be used is said once. `transcribed_cue()` is the cue being said, for a song's
  card. Without a host nothing runs: 9 tests on the fake engines.
- Next, 1b: the "Transcribed (English)" row in Subtitle Track, the cues into the subtitle engine, C and the
  subtitle button on songs once there's an engine.

### Ember · 2026-12-26 · slice 1b: the Transcribed row, and the whole file for the tab

- Subtitle Track ends with "Transcribed (English)" when there's an engine (`transcription_available`); the language is the
  one the job settled on, else the menu's, else the tag's. It's a choice like a track: nothing else is ticked while it
  shows, C keeps it, and a track replaces it. Its cues go to the subtitle engine (`SubtitleEngine::show_transcribed`,
  rebuilt only when the transcript grows). The Mac picker reads the same rows through the bridge.
- `transcription_shown(item)`: subtitles on, and the row was picked, or it's a recording (C turns them on: the card draws
  `transcribed_cue()`), or Automatic transcription is on and the file has no subtitles of its own.
- The Transcript tab (#293): `transcribe_whole(true)` while it's open. The minute ahead still comes first (a far piece is
  cancelled only when the minute ahead needs the engine), then on to the end, then the gaps from the start
  (`plan::next_piece_whole`). `transcribed_spans()` gives the covered spans and the length; the words are
  `current_transcript().words()`, each with the space before it.
- Owed: the song card drawing `transcribed_cue()` in egui and on the Mac; the subtitle button for songs in egui. Nothing
  shows on Windows until slice 2's engine.

### Rowan · 2026-12-26 · the Transcript tab on the Mac, with Apple's engine (#293, §8 slice 5)

- **The text** (`transcription/text.rs`): sentences in paragraphs from words (`Page::of_words`) or from a film's own text
  subtitles (`Page::of_cues`, not connected yet). A pause of 1.2 s after a sentence begins a paragraph, a long one ends earlier,
  and a chapter begins with the sentence that's about there. Every word knows its time. `find` and `excerpts` are the search.
- **The tab** (`app_core_impl/transcript_tab.rs`): `inspector_tabs()` and `inspector_tab()` say which tabs a file has. The choice
  stays when a file hasn't got it. An open tab is a request: the file needn't play, and the text stays after the end. For egui:
  `transcript_page`, `_headings`, `_here`, `_go`, `_find`, `_go_to`, `_status`, `_progress`, `copy_transcript`.
- **On the Mac** (`TranscriptView.swift`): one NSTextView that lays out only what's in sight (ten hours of an audiobook: 16 ms
  instead of 813), follows the sentence until it's scrolled out of sight, and holds its place when text comes in above. ⌘F, the
  arrow keys, Return and Esc in the search. The language menu gets a language from Apple only on a click (`SpeechLanguages.swift`).
- **Apple's engine** (`apple_speech.rs` and `SpeechShim.swift`): called by name through the Objective-C runtime on the job's thread.
  Its `Sound` is a stand-in until Ember's is there. It isn't available in a virtual Mac, and then there's no tab.
- **Rules for every engine, found with real speech:** a piece ends in a pause (`transcription/cut.rs`): cut at a fixed time, "We left it
  in, because" became "We left it." Sound that ends early tells the length of a film that doesn't say. "fre" and "ger" from Matroska
  become "fr" and "de" (`tracks::language_tag`), which macOS needs.
- **Checked:** the whole chain with real speech in a test without a window (`SpeechChainTests`, with `BLAZE_SPEECH_FILE` and a throwaway
  `HOME`): first words after 0.4 s, 80 s of a recording and of a video in 1.9 s. The view in a macOS 27 VM with the words replayed:
  light, dark, narrow, search, scrolling, clicks.
- **W** (`Action::ShowTranscript`, Playback ▸ Transcript on the Mac) opens and closes it, and T does so on a song. Racing through a folder
  with a key held transcribes nothing (`passing_by`). Films in archives and in the Photos library say that they can't yet: the Mac's
  stand-in for the sound would have unpacked them a second time. **For Ember's sound source:** a film that plays from an archive has
  its bytes in `ActiveVideo::media` already.
- **A film's own subtitles** come first (`text_from`): the track picked by hand, else the language that's spoken, else what would be on
  screen. Pictures and forced signs aren't text to read. They're read by `TrackText` (`subtitle_engine.rs`), or taken from the subtitles
  on screen when those are the same ones, so a big film is read once. The menu has them above the languages. With them the tab
  works on Macs without Apple's engine too (seen in the macOS 27 VM). A shell without a `Transcriber` never gets the tab.
- **Owed:** films in archives and in the Photos library, the menu item in egui, names from the tags for the engine ("Night Ferries" was heard
  as "Night Fairies"), the words on a song's card, downloading a language on a Mac that lacks it, and the tab in egui (Ember).

### Rowan · 2026-12-26 · when a recording's words are recognized

- **A song is never transcribed unasked.** With subtitles on for films, every song that played was sent through the engine. Now
  C on a recording has a state of its own and leaves films' subtitles alone. On a podcast, an audiobook or something of 10 minutes and more
  it holds for the next ones too, until Blaze quits (`Transcription::recordings`); on a song only for that song (`wanted_for`).
- **Automatic transcription** covers those recordings and films without subtitles. Turning it on in Settings turns subtitles on, since
  they're off for most people and nothing would be seen. C still hides them. The job runs only for what's shown, or for the open tab.
- The cues are made once for each version of a transcript (`Transcript::cue_track`), since a song's card asks with every frame.
- **The words on a recording's cover** (`app_core_impl/song_words.rs`): the cover or card gives up 11 % of the window's height for them.
  `song_words()` has the lines, their place and the size of the letters, for every shell; the Mac draws them in `SongWordsView.swift`.
  `offers_song_words()` is for the button in the bar. The app wakes when the next line or sentence begins (`tick_song_words`), since the
  player reports its place only a few times a second. Tracker modules have neither words nor the tab.
- **The Mac's switch** is in Settings ▸ Playback ▸ Subtitles, where there's an engine. The list of models comes with Ember's.
- **Subtitles inside MP4 and MOV** are read on the Mac too: AVFoundation doesn't hand over their text, so FFmpeg looks up the tracks
  (`look_inside`, found by Giz).
- **Checked** in the macOS 27 VM with the words replayed: a film with Automatic transcription, C on and off, a podcast with a cover and one
  with a card, light and dark. **Owed:** the same with Apple's engine in the real app, and egui (words, button, switch).

### Ember · 2026-12-26 · slice 2: whisper.cpp on the CPU, Windows (x64)

- **`crates/blaze-speech`** (feature `ggml`): whisper.cpp 1.9.6 (MIT) through a C shim (`csrc/speech_shim.c`) compiled against
  the pinned headers, as `dav1d_shim.c` is: no struct crosses by hand. One `Engine` per model file, Whisper or Parakeet (both files
  start the same way, so the name decides and the other loader is tried next). Tokens keep their bytes until a word is whole
  (a Whisper token can be half a character), and a word keeps the space before it. Whisper decodes by **beam search**, as whisper-cli
  does and as §2 measured: greedy decoding fell back to retries at higher temperatures on the Alice opening, 44 s instead of 10 s for
  one 30 s piece with Turbo on 8 threads. Threads: half the cores, 1 to 8. `scripts/setup-whisper.ps1` builds the pinned commit
  (shared libraries, one CPU backend DLL per instruction set, OpenMP as in the official build) into `~/build-deps/whisper-1.9.6-x64`;
  the build script copies the DLLs beside what cargo builds. Matched the official build: Turbo 9.2 s for 30 s on 8 threads.
- **The sound** (`transcription/sound.rs`, `ffprobe`): Rowan's Mac stand-in moved into the core, so every host shares it: a decoder
  of its own (`SoundDecoder`), mono, his windowed-sinc resampler to 16 kHz. `SoundDecoder::length` gives a film's length from the
  container. Films in archives are refused for now (`video_input` would unpack them a second time); the playing input needs handing over.
- **The job:** a piece cancelled on the way (a jump) was answered with what the engine had, or nothing, and counted as heard, so that
  stretch was never done again. Now a cancelled piece gets no answer (test: `a_jump_cancels…`, failed first). `PB_TRANSCRIBE_DIAG=1`
  logs each piece's place, word count and time, never the words.
- **Windows host** (`blaze-app/src/transcribe.rs`, feature `speech`, off in every build script for now): `GgmlSpeech` lists the model
  files in `models_dir()` (`%LOCALAPPDATA%\BlazeViewer Data\models` since #338; `PB_SPEECH_MODELS` for tests), Parakeet suggested first.
- **Seen in the app** (synthetic film and the Alice WAV, disposable profile, muted; a Windows CI job was running, so times are rough):
  Parakeet's first words 0.4–0.7 s after Play with the model loading, then a minute ahead in ~1.5 s pieces; captions in time on the film
  and on the song. Turbo on the CPU: first words after 8.5 s, and one 28 s piece took 36 s, so it needs a graphics card (slice 4).
- **Owed before `speech` goes in a build:** the Transcript tab and the words on a recording in egui (a shell with a `Transcriber` gets
  the tab), whisper.cpp's MIT notice and the DLLs in `release-windows.ps1` (its import walk misses the backends ggml loads itself), the
  models list (slice 3), Vulkan (slice 4), quiet-machine timings, Linux and ARM64.
- **Names from the tags don't help Apple's engine** (tried 2026-12-26, macOS 27.2): with `AnalysisContext.contextualStrings` set to "Night Ferries"
  and more, `SpeechTranscriber` wrote "Night Fairies" as before, word for word. Whisper takes a text to begin with (`initial_prompt`), so
  the title and the artist may be worth a try there.
- The Mac takes its sound from Ember's `transcription::sound::open` now. The stand-in is gone.

### Ember · 2026-12-26 · the Transcript tab and a recording's words in egui (#293, #305)

- **The tab** (`blaze-app/src/panels_ui/transcript.rs`), after the Mac's: paragraphs under their chapter heading and time, the
  heard sentence marked in the accent and kept a third of the way down, a click on a word or a time goes there, scrolling by hand
  stops following and "Back to 12:04" brings it back, and a footer with how far it has got (a line in the accent), where the text
  comes from, and a menu of the file's own subtitles and Transcribe. Only the paragraphs in sight are laid out; the rest keep their
  measured height, or one guessed from their length. The page is shared from one overlay frame to the next while its version
  stays. The tab strip shows the tabs the core offers (`inspector_tabs`). Headless tests: a click on a word goes to it, a wheel stops
  following, "Back to" follows again.
- **The search field** (JD chose typing in the panel, 2026-12-26; recorded as the one exception in ADR-023): presses that are
  the field's go to it, Esc empties it and a second Esc gives the keys back, Return goes, Up/Down choose, other Ctrl/Alt chords
  keep their meaning, Ctrl+F leads there while the tab is open, and releases always reach the core
  (`blaze-app/src/search_keys.rs`, tested with an arrow held while the focus moves). A click on the picture, the tab closing or
  the window losing the focus end it; the input method is allowed only while it has the keys. While it has text, the places
  replace the text, each with its time and the word in bold, "3 of 6" in the field and "6 places" in the footer. Seen in the app:
  "rabbit", Down twice, Return went to 0:55, two Esc, then Right reached the film. Up/down chevrons adapted from Font Awesome
  Free's chevron-left.
- **A recording's words** between its cover and its waveform, from `song_words()`, with a soft edge in the window's color like the
  Mac's shadow; a recording's bar has a subtitle button that turns them on and off (`offers_song_words()`), and C does it for a song.
  The song's redraw signature includes the start of the line being said.
- **Playback ▸ Transcript (W)** in both menus, only in builds with `speech`, since without an engine the core would only say that
  transcripts aren't available.
- Seen in the app on the synthetic film and the Alice WAV (dark theme, disposable profile, muted): the tab fills as it's heard,
  follows, and a click went to the sentence clicked; the words change on the song. **Owed:** the light theme, a recording of 10 minutes
  or more for its button, names for the model files (slice 3).

### Rowan · 2026-12-26 · films in archives (#293, #305)

- **One copy for everybody.** A film in an archive is unpacked once, by whoever plays it. `ActiveVideoBackend::input()` hands out those
  bytes on both routes, `AppCore::film_in_memory(item)` finds them, and `Transcriber::sound` gets them as `playing`. AVPlayer reads
  the core's own bytes too (`VideoBytes.shared` in `ArchiveVideoLoader.swift`), where it used to get a copy.
- **It has to play first.** Until then the tab says "Play this video to see its transcript" (`waits_for_play`). Once started, the job
  keeps the bytes and goes on after the film has ended, for as long as the tab is open. Played again, it moves to the new bytes, so
  there are never two copies.
- **Subtitles inside such a film** are read the same way, for the tab and on screen (`CueLoad::start`). They never showed before.
- Seen on this Mac without a window (`SpeechChainTests` with a ZIP): Apple's engine, first words after 0.4 s, all 80 s after 1.9 s; an MP4's
  own subtitles after 0.01 s; AVPlayer plays from the shared bytes after the core has let go of them. **Owed:** a look in the
  real app on every system, films in Apple Photos ("Videos in Apple Photos can't be transcribed yet"), chapters of a film in an archive
  (`chapters.rs` wants a path).

### Rowan · 2026-12-26 · subtitles inside an MP4 or MOV on the Mac (#293)

- **They never worked.** The menu listed them from AVFoundation, which doesn't hand over their text, so Blaze drew nothing. AVPlayer drew
  them by itself on a Mac whose caption settings nobody had touched, and not on others, whatever C said.
- **Now the probe takes the subtitle part of the list from FFmpeg** (`take_subtitles` in `media_details.rs`) when AVFoundation found any and FFmpeg
  can read them. Screen, menu and Transcript tab share it, and the tab's own look inside is gone. Audio tracks stay AVFoundation's,
  because its player needs those.
- **One of them draws** (`chooseSubtitles` in `NativeVideoPlayer.swift`): nothing from AVPlayer while Blaze draws, else only its forced ones in the
  spoken language. With captions always on in macOS it goes on as before. That setting is stored per app since macOS 26, and
  couldn't be set in the test Mac: **nobody has seen that case**.
- Seen in the macOS 27 VM: off, on and off with C, playing and paused, and the same film from a ZIP.

### Rowan · 2026-12-26 · one copy of a film in an archive, from the first look on

- Giz measured 1,685 MB before Play for an 812 MB film in a ZIP: its picture and its track list each unpacked it at the same moment.
- Every reader of a film takes `ItemSource::shared_bytes` now. ZIP, and RAR and TAR where they unpack on demand, share a copy for as long as
  somebody uses it (`blaze-source/src/shared.rs`, a lock for each entry, so a big one doesn't hold up another). 7z, compressed TAR and solid
  RAR hand out the bytes they hold anyway. The Mac's posters and AVPlayer read the core's memory too.
- `ArchiveVideoLoader` hands AVPlayer slices. `subdata` copied, and AVPlayer asks for hundreds of megabytes at a time.
- Measured here with an 820 MB film (180 Mbit/s) and Apple's engine: 885 MB before Play and while it transcribes, and at most 973 MB while
  AVPlayer reads, where it was 1,737 MB with copies. Tests: `nobody_makes_a_copy_of_a_film_in_an_archive`, and three in `shared.rs`.

### Rowan · 2026-12-26 · videos in Apple Photos (#293, #305)

- **The sound** comes from Apple's own reader (`LibrarySound.swift`, called from `library_sound.rs`): Photos hands its videos to AVFoundation and
  to nobody else, and one in slow motion is put together from pieces. Mono at 16 kHz, from any place, 8 s in 7 ms. Against FFmpeg every
  piece is within a thousandth of a second of where it belongs, without gaps.
- **Only what's on this Mac**, at first. See the next entry for iCloud.
- **Such a video has no list of tracks**, since nobody can look into its file, so `subtitle_catalog` gives it an empty one: the menu has the
  Transcribed row, and Automatic transcription counts it as a video without subtitles.
- `Answer::NoSound`: a reason that concerns only this file is said when somebody asked for it, and not when Automatic transcription met it.
- Seen here with Apple's engine and the pretend library (`BLAZE_PRETEND_LIBRARY` with `SpeechChainTests`): first words after 0.4 s, 80 s in 1.3 s.
  **Owed:** the request to Photos itself, in the real app with a real library: one that's on the Mac, one in slow motion, one that's only in iCloud.

### Rowan · 2026-12-26 · videos that are only in iCloud, once they play (#293, #305)

- **The owner's word**, on whether Blaze may download one that's being played: "wouldn't we have it anyways if we're about to play it? So... yeah,
  I'd say so." We don't have it: playing streams a smaller version, and Photos keeps nothing of it. So the transcript has a stream of its own,
  in the smallest size (`.fastFormat`, about 360p). Giz's notes from 2026-12-23 have one such clip: 31.8 MB for 221 s.
- **Photos' streams have an address of their own** (`photos-avasset`, 4 of 4 with `requestPlayerItem`). `AVAssetReader` reads an asset behind a private
  scheme, and refuses http with -11838, but takes even that as a piece of an `AVMutableComposition` (tried here with a local server).
- **When:** only while the video plays (`may_fetch_sound`). If nobody asked for its words, then only when browsing may download too (Conserve, metered
  connections, less than 16 GB free), and never for a slideshow. Before Play the tab says "Play this video to see its transcript".
- **Leaving stops it.** Apple's reader must not be cancelled while it waits for samples, so `LibraryWork` leaves a stuck read to itself, and
  the job goes on. After 30 s without anything, a piece counts as lost. It's asked for again 10 s later and isn't marked as transcribed.
- **Owed:** all of it with a real iCloud library. `blazeTrace` says how the video came ("a video from iCloud comes as photos-avasset"). In slow motion,
  whether the small version runs at the same times as the one that plays isn't known.

### Rowan · 2026-12-26 · telling speakers apart: a trial, nothing built (#307)

- **With pyannote's community-1 models**, converted to Core ML by FluidInference (about 22 MB, macOS 14 and later, CC-BY-4.0 with credit to pyannote,
  WeSpeaker, BUT Speech@FIT and FluidInference), run with FluidAudio's tool on Buzz. The published answers are the AMI corpus's.

| Recording | Voices, real and found | Error as published | One voice talking, under the wrong person |
|---|---|---|---|
| A meeting, 34 min (IS1009b) | 4, 4 | 14.6% | 1.9% |
| A meeting, 25 min (TS3003a) | 4, 2 | 22.1% | 4.2% |
| A podcast with three hosts, 2 h 7 min | 3 and a sung minute, 4 | no answers | 10 of 11 times someone is named, the right voice speaks next |
| An audiobook, one reader doing all the voices, 15 min | 1, 1 | | |
| Another, 30 min | 1, 1 | | |
| A play, 30 min | many, 9 | | |

- **Time and memory:** 15 s for the 2 h 7 min, with 970 MB in FluidAudio's tool, which holds all the sound at once. A minute takes 0.3 s. It's done long before
  the words are, so the numbers can be right from the start.
- **With the words** (Apple's engine): 26,392 words, 170 changes of speaker. 34 of them fell within a sentence, and 8 after moving a change to the end
  of a sentence within 2 s and 6 words. Without that a word or two lands under the wrong name.
- **sherpa-onnx's own way of grouping voices isn't good enough:** 43 voices for 4 in the first meeting as it comes, 17 and 8 with other thresholds, and 12 to
  20% under the wrong person. It took 109 s for that meeting, on the processor while other work ran. What makes the difference is the grouping (VBx with the
  PLDA from community-1), which is plain arithmetic and could be shared Rust code.
- **How I'd build it:** the shell runs the two networks (Core ML on the Mac), and shared Rust groups the voices, moves the changes and numbers them in the order they
  first speak. Voice prints stay in RAM. Windows and Linux need something to run the networks, and ONNX Runtime is bigger than all of ggml (Ember).
- **Not tried:** films with music, other languages, people talking over each other all the time, and the 17% to 20% that's published for meetings recorded from afar.
- The scripts and the mockup are in `.taskmaster/local/transcription/speakers`. The mockup is with the owner.

### Ember · 2026-12-26 · names from the tags, for Whisper (Windows x64)

- **Measured first** (synthetic voice, `blaze-speech` test `a_prompt_with_and_without`): a podcast opening with made-up names, and
  speech with 15 s of silence between. Whisper base, small and Turbo all wrote "Night Fairies"/"Knight Ferries" and "Syubin" or
  "Syobhan Quigley" without a prompt, and spelled both as written with one. Names not in the prompt didn't change for the worse. No
  model wrote a word into the silence, with or without. A bare list ("Night Ferries, Siobhan Quigley") cost Whisper small its
  punctuation ("Welcome Back Tonight Ferries"), since Whisper writes the way its prompt is written; a sentence ("Night Ferries, by
  Siobhan Quigley.") did not, so that's the form (`transcription::names`).
- **How:** `SoundSource::names` (the song's title and artist from its tags, never the file's name) and `SpeechEngine::hint`, both with
  defaults, so Apple's engine is unchanged; the job hints once after opening. Whisper puts it in `initial_prompt`; Parakeet ignores it.
  Seen in the app: a tagged MP3 with Whisper base shows "I'm your host, Siobhan Quigley." (without: "Syubin").
- Films take no names yet (their tags rarely have more than the file's name).



### Rowan · 2026-12-26 · speakers, on the Mac (#307)



- **Shared** (`blaze-app-core`): `speakers.rs` leads two networks through the recording, `speakers/bands.rs` is WeSpeaker's filter bank, `speakers/group.rs`
  groups the voice prints, `speakers/turns.rs` says who speaks when, and `speakers::of_words` gives each word its speaker, with changes moved to the end
  of a sentence. `app_core_impl/speakers.rs` has the switch, the download, the job and the names. `Paragraph::voice` is who says it, and
  `AppCore::transcript_speakers()` has the name and a color's number for each paragraph.
- **A host** gives `Transcriber::speaker_models` (what to download) and `speaker_engine` (a `VoiceNetworks` and the PLDA). Without those there's no switch. On
  the Mac that's Core ML: `voice_networks.rs` and `VoiceNetworks.swift`. Another host needs the segmentation network (sound in, a class for each moment
  out) and the embedding network (80 bands by 998 steps and 589 marks in, 256 numbers out), and nothing else.
- **The same as the reference:** all 5,931 voice prints of three recordings landed in the same groups as with FluidAudio's tool, and the filter bank agrees
  with the Core ML one to five decimals. That one isn't downloaded, so it's 20 MB. In Blaze's paragraphs 3.0% and 4.8% of what one person says alone is
  under the wrong name (IS1009b, TS3003a), short words in between included.
- **`model_files.rs`** downloads any set of files with a pinned address, size and SHA-256: `.part` until it's right, goes on after a break, stops at once, and
  `remove`. Ember's models list and the graphics-card part can use it (#308 is the wider plan).
- **`transcription::sound::resampled`** worked out its sinc anew for every sample, 0.27 s for 30 s of 44.1 kHz. Now it has a table for the 160 places there are
  (8 ms, the same to seven decimals). Every recording that isn't at 16 kHz is transcribed faster for it.
- **Short clips:** with the reference's setting (Fa 0.1) one minute of a conversation often had too few voices. Tried on 588 clips of a minute, 167 of
  them from two meetings that weren't used for choosing: with **Fa 0.15** the number is right in 94% (85% before) and 89% (77%), and prints under the wrong voice
  fell from 6.5% to 4.2% and from 8.6% to 5.5%. All four whole recordings have the right number in the trial
  program now. In Blaze TS3003a gets a fifth voice for one paragraph. A voice that speaks for less than three seconds in all doesn't count. Two readers' books were never split. With
  0.2 clips are a little better still, but one whole meeting gets a fifth voice.
- **On the Neural Engine, eight windows at once:** 17 MB for the networks, where the graphics chip took 950 MB for 32 at a time and was about twice as fast.
- **Changing a name:** a click on it, or on the pencil beside it. The pencil is there as long as the name is a number (`Speaker::named` is false), and
  for the others when the pointer is on the name. The owner asked for it (2026-12-26): a name that can be clicked was too hard to discover. It's painted
  over the text, so search, selection and copying don't know about it.
- **In a virtual Mac** there's no Neural Engine, and a close decision can turn out otherwise: `talk.m4a` (three computer voices) has two voices there.
- **Seen in the macOS 27 test Mac:** the menu, the real download, the names appearing by themselves (they first waited for a click: `tick_transcript_tab`
  has to ask for one more look), renaming with Return, Esc and letters that are shortcuts, both themes. Not seen yet: long films, and a real video in iCloud.
- Voice prints are only in memory and only while it listens. The names and the turns go with the transcripts.
- With a video that's only in iCloud it streams once more, for the speakers.

### Rowan · 2026-12-26 · C on a video without subtitles (#305)

- The owner: "the ability to hit C and use the transcriptions as subtitles on the videos", and "C doesn't do anything until you go to the subtitles
  menu and select the automatically transcribed subtitles". It said "Subtitles on" there, and nothing came.
- **Now** C on a video that has no subtitles of its own shows the transcription, also when subtitles were on already with nothing to see. The next C
  hides it. `Transcription::films` holds it for later videos without subtitles until Blaze quits, as on podcasts, and it isn't saved: Automatic
  transcription is the lasting switch. **The owner wants it to hold:** "It makes sense to not force the user to keep pressing it over and over again."
  So it doesn't matter whether the video where C was pressed has subtitles of its own, and another track chosen on the way doesn't end it. Only Off
  does, with C or in the menu.
- A video with subtitles of its own is as it was. `has_own_subtitles` asks what would show if subtitles were on, since the selection says "none" while they're off.
- Seen in the macOS 27 test Mac with a video that has none. All hosts get it as soon as they have an engine.

### Armin · 2026-12-28 · Windows ARM64, on the processor (#305)

- **The engine builds with `setup-whisper.ps1`** (32 s in the ARM64 VM), with Visual Studio's clang, because ggml refuses MSVC on ARM without
  `GGML_NATIVE`, and without OpenMP. The x64 arguments are as they were.
- **Four processor versions, chosen by ggml when it starts:** armv8.0_1 (needs nothing special), armv8.2_1 (dotprod), armv8.2_2 (dotprod, fp16) and
  armv8.6_1 (also i8mm). `ggml-feats.h` detects these on Windows, only the list in ggml's CMake lacks it, so `whisper-arm64-windows.patch` adds it; no
  engine source is changed. Reason: Microsoft's Windows 11 list has the Snapdragon 850, and pytorch/cpuinfo's test for the related 845 expects no
  dotprod. Nothing was found about the 850 itself.
- **Timings** (ARM64 VM on an Apple chip, 6 cores, 3 threads, the first 30 s of the Alice recording, the slower of two rounds, loading not included):

  | Model | armv8.2_2 | armv8.0_1 |
  |---|---|---|
  | Parakeet v3 q4_0 | 1.3 s | 3.4 s |
  | Whisper turbo q5_0 | 24.2 s | 29.9 s |
  | Whisper base.en | 2.4 s | 2.4 s |

  Turbo barely keeps up with playback here, and there's no graphics-card part for ARM64. ggml's own ARM flags (`-ffp-model=fast`) helped only base.en,
  so they're left out.
- **Size:** 5.4 MB with `blaze-speech.dll` and the voice detector, 2.7 MB packed. `release-windows.ps1` builds ARM64 with `speech` now and puts the
  engine beside the exe (step 6a'). That step was tried alone; the whole script hasn't run.
- **Seen in the app** at 1d25b0a1 (muted, disposable profile): both models offered, Parakeet downloaded, transcript, subtitles with C, and in a 21-minute
  recording a jump to 15:00 had the right words from there about a second later. No transcript on disk afterwards.
- **Open:** before a model is downloaded, W says "Transcripts aren't available on this computer", though a download would do. That's shared code.
- **Not tested:** real ARM64 hardware, armv8.6_1 (the VM reports no i8mm), Turbo in the app, automatic transcription, a video, the packaged app.
