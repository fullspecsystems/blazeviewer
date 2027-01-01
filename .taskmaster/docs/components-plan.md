# Components: a small download, and the heavy parts when they're wanted (#308)

The owner, 2026-12-26: keep Blaze "a lightweight, small download, even in the future when we add lots of new features that could be rather
heavy", with parts that download "on demand when they are first needed or used", in "a more general infrastructure". On the first answer:
"A plugin system is probably over-engineering, but what we do need is something that can automatically detect an update is needed and download
it as soon as an update installs. And we need to be able to validate the integrity of things."

Downloads of 0.10.0: Mac 36 MB, Windows 32 MB, Linux 44 MB. The first components: the speaker models (20 MB, Mac, #307), the speech
engine and its graphics-card part (12 MB for the latter, Windows, #305; the engine too since the owner told Ember so on 2026-12-26), and Whisper
and Parakeet (356 and 574 MB, #305).

## 1. What may be a component

- **Never what opens a file.** Every supported format works right after installing, and offline. A component is an extra that somebody switches on.
- **Worth it from about 5 MB in the download,** or when most people will never use it. Below that the extra step costs more than it saves. Syntax
  highlighting for text files, for example, should be small enough to be built in. Measure it when it comes.
- **Ours, or a file we have pinned.** No third-party plugins, no interface for them, and no list that anyone but us could change (§4a).

**A slim edition** is only an idea (the owner, 2026-12-28): "if I have a blaze light or something, I could drop the exotic codec support and features like this
one so I can get it into a 2 megabyte download or whatever". "This one" is the P-touch labels, just under 1 MB in the program. They stay in for now, and are among
the first to go in such an edition. So a feature that few people need sits behind one module and its own crate, where it can be left out.

Another candidate since 2027-01-01 (the owner): Microsoft's Visual C++ runtime, which the Windows package brings itself from the next version on, 380 KB of a 37.75 MB package. The owner would drop it
once hardly anybody uses Windows 10. But it doesn't go by the Windows version: no Windows is known to bring it, a PC has it because another program installed it, and people
report it missing on fresh installs of Windows 11, too. Try a fresh Windows 11 before dropping it. The way to do without the files on every PC is to link the runtime
statically into the program and each of its DLLs (`/MT`; libheif and FFmpeg stay DLLs of their own, as their licences ask). Nobody has measured what that weighs.

## 2. What one is

A name, a version, a size, where it comes from, its licence, and its files with their sizes and SHA-256, for each platform. All of that is **compiled
into the app** (`ModelSet` in `blaze-app-core/src/model_files.rs`). So each Blaze knows exactly which files it works with, and nothing
has to be asked of a server to know whether they're right or out of date. A newer version between two releases is planned in §4a.

Two kinds:

- **Data** (models). They work with any Blaze that knows their format, so an app update usually leaves them alone.
- **Code** (the speech engine, `ggml-vulkan`). It has to fit the app that loads it, so its version is compiled into the app: `components/speech-1.9.6-x64`. An
  app update that keeps the engine's version needs no download.

Components can share files. A file goes when the last one that needs it is removed.

## 3. Integrity

- The SHA-256 is checked before a file gets its real name. Until then it's `.part` and nobody loads it. Built.
- **Code also has our signature**, checked each time before it's loaded: Authenticode with our certificate on Windows. On the Mac the hardened runtime
  only loads what our team or Apple has signed. Linux has no signature in the AppImage, so there it's the checksum, each time.
- **Data is checked again when it can't be loaded**, not at every start: 574 MB take a while. If it's damaged, it's downloaded again, after saying so.
- The files are where only this user can write, and never next to the app.
- Only `https`, only addresses that are compiled in. Ours are on `downloads.blazeviewer.app`, others on Hugging Face at a pinned commit.
- **On Windows** (Ember, 2026-12-26):
  - Code is checked **by its SHA-256 at every load** as well as its signature: the hash is compiled in and pins the exact bytes, and hashing
    the engine (3.8 MB) costs a few milliseconds, `ggml-vulkan` (40 MB) a few tens.
  - The Authenticode check (`WinVerifyTrust`) must also say **who** signed it: any trusted signer passes `WinVerifyTrust` alone. Azure
    Trusted Signing's certificates live about three days, so a thumbprint can't be pinned: match the publisher's name and Microsoft's issuing
    chain instead. No revocation check over the network (`WTD_REVOKE_NONE` or cache only), so loading never waits on one.
  - Smart App Control (Windows 11) refuses unsigned DLLs outright, so our code components must be signed whatever the check does.
  - Loaded by full path with `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32`, so no other folder can supply a DLL.
  - A development build finds the engine beside its exe, unsigned; only that place skips the signature, never `components/`.
  - `components` and `models` are in `%LOCALAPPDATA%\BlazeViewer Data`, beside Velopack's root `%LOCALAPPDATA%\BlazeViewer` (task #338).
    In the root they lived through an update, which replaces only `current` and `packages`, but not Setup run again over an install:
    that renames the whole root aside, installs afresh, runs the install hook and deletes the renamed root (Velopack 1.2.161,
    `install.rs`). Each start moves them out of the root if they're still there; the install hook takes them from a root set aside
    (`BlazeViewer.<16 letters and digits>`) first; the uninstall hook removes the two folders by name (`data_folders.rs`).

## 4. Staying up to date

- **At the first start of a new version** Blaze compares what's installed with what it has compiled in. That takes no network. What's out of date is
  downloaded right away in the background, without asking again: whoever switched it on wants it to work. Data that's still the same is kept.
- **Until it's there,** the feature falls back if it can (the processor while the graphics-card part comes) or says "Updating…" with how far it is. It never loads the
  old code. Offline, it says what it needs, and tries again when it's wanted.
- The old version's files go once the new ones are right. After going back to an older Blaze it works the same way round. On Windows a
  DLL that's loaded can't be deleted, so an old engine goes at the next start.
- **Later, if it's worth it:** the updater gets the next version's components together with the update, before it installs.
- Files for older versions stay on our server for as long as those versions are used. Names have the version in them and never change their content.

## 4a. Updating a component without a new Blaze (on since 2026-12-27, no list yet)

The owner, 2026-12-26, on uploading the speech engine outside a release: "I think we should be able to update those things independently."

**What's missing today:** a file can be uploaded at any time, but an installed Blaze only takes what's compiled into it. A repaired engine would reach nobody
before the next release.

**A list on our server, signed by us.** It has the same as the compiled-in one: for each component its files with sizes, SHA-256 and addresses. Blaze
takes an entry when all of this holds:

- **The signature is right.** Ed25519, with the public key compiled in. `ring` is in the app already (through `rustls`).
- **It isn't older than what Blaze knows.** The list has a number that only goes up, and so has the compiled-in one. The higher one counts, and the highest seen is
  kept in `installed.json`, so nobody can hand out an old list with a hole in it.
- **It fits this Blaze.** Code has an interface number, compiled into the app and named in the list. It changes when the functions or structures
  between the two do, not with every engine version. Without the same number an entry is passed over.
  **Built for the speech engine** (Ember, 2026-12-27): the shim (`csrc/speech_shim.c`) is the engine's own `blaze-speech.dll`, and the app links nothing of
  whisper.cpp or ggml. It loads that DLL by its path and asks `bs_interface(1)` for a table of its functions; an engine without interface 1 is refused
  ("made for another version of Blaze"). So whisper.cpp can be any version, and the number (`blaze_speech::INTERFACE`, `BS_INTERFACE`) changes only
  with the shim's functions. The table the publish script writes carries the number (`speech_parts_x64::INTERFACE`), and the app doesn't build when
  it differs from its own. The signed list's entries name it.
- **Blaze knows the component,** and the address is on one of the hosts that are compiled in. The list can't add a component.

Everything after that is as built: another checksum is another version, it's fetched in the background, and the old one goes when the new one is right.

**Code still needs our own signature** besides (Authenticode on Windows, our team on the Mac). So whoever had only the list's key couldn't bring code onto
anybody's computer. On Linux nothing else vouches for code, so there it only comes with a new Blaze.

**When it's asked for:** together with the check for a new Blaze, and only when somebody has a component. It's the same server, and nothing is said about the
person or their files. When it can't be had or isn't right, the last good one counts, and in the end the compiled-in one. Nothing waits for it. The Privacy guide gets a line.

**As built** (Rowan, 2026-12-27, `parts_list.rs` and `components.rs`), where it says more than the plan:

- **It counts from the next start.** The list is asked for half a minute after a start, at most once a day however often Blaze is opened, on a thread, only by somebody
  who has a component, and not with "Automatically check for updates" off (Mac). It's kept as it came (`components/parts.txt`) and checked again at each start. Whoever asks
  first in a run settles which list counts, and everybody gets the same one until Blaze ends (`components::current`). So nothing changes under a transcription that's running,
  and one that begins in the first second doesn't load the old engine.
- **What can be changed:** for code the folder, address and files, with the right interface number, for exactly this system and processor, and only on our own server.
  For models the address and what's in the files, but neither their names nor their folder, since the app finds them by those. Paths are plain words with `/`.
- **Each build of our code has a folder of its own, named like the end of its address.** What shares a folder moves together or not at all: the engine and its graphics-card part,
  since ggml loads every backend beside it. A list in which two parts want something different in one place counts for nothing.
- **Never code on Linux.**
- **An older list never comes back.** The record has the newest number and that list's checksum, and the list itself counts too, in case Blaze ended between the two. There's one
  list for each number. Copies of Blaze that run at the same time keep each other out with `components/lock`.
- **A list says everything.** What isn't in it any more goes back to what's compiled in, for every Blaze it was for. So it has a part for each interface that's still in use.
- `Kind::Code(number)` has the interface now. Our server can't send a download on to another one, and only Hugging Face can. An unpacked file never gets larger than it should be.
- **A release** has to know at least the number of the list on the server (`BUILT_IN`). `release-preflight.sh` refuses to build otherwise, also when it can't find out.
- **Until there's a list** the server answers 404. That counts as asked for the day, and nothing is said about it.

**Making a list:** `scripts/parts-list.sh`. `new-key` once (the owner), `backup`, `public`, `sign LIST.json`, `show FILE`. A list is a JSON file with a number and the parts,
each with `id`, `platform` (`windows-x86_64`, `macos-aarch64`, `any` for models), `interface` for code, `folder`, `address` and `files` (`path`, `size`, `sha256`, and
`packed` as `[size, sha256]`). Before it signs, the tool compares it with the one on the server, and downloads and checks everything that's new in it.

**Accepted:** a list that came while updates were on still counts after they're switched off, and what it names is downloaded once. Two copies of Blaze that update the same model
to different versions, one of which crashes in that second, can leave a mixed one behind (code is checked before each load, so it's never loaded like that). Whoever controls our server on
the day of a release can hide a list from the release check. A graphics-card part should stay one file, or a transcription that begins while it's coming takes it for damaged.

**The owner made the key on 2026-12-27**, and its public half is in `parts_list.rs`. There's no list yet: one is needed only when a
component has to change between two releases, and each upload needs the owner's go. The line for the Privacy guide is in the website handoff.

**The key** is a new one and not Sparkle's, so that one of them can be replaced without the other. It's kept in the release Mac's keychain, with a backup where the
owner keeps Sparkle's. Making it is the owner's step.

**Work:** the check and its place in `components.rs` (Rowan), the script that makes, signs and uploads the list from the release's own table (Ember), the interface
number of the speech engine (Ember). **Tests:** a wrong signature, an older list, another interface number, an unknown component, a foreign address, no internet, and a
list that takes a version back.

The first upload of the engine needs none of this. It goes with the compiled-in list.

## 5. What people see

- **Asked once, where it's wanted:** the switch says how big it is ("Tell Speakers Apart (20 MB)…"), and its help says where it's from.
- **One list in Settings** for all of them, with sizes, how far a download is, and Remove. Ember's list of models is that list's first part.
- Metered connections: an update of a component over 50 MB waits until it's needed. To be decided with the owner.
- Privacy: a download tells the server an address and which file, as any does. It has nothing about what's viewed. The Privacy guide says when Blaze goes
  online for one.

## 6. Work

1. `model_files.rs`: download, checksum, going on after a break, stop, remove. **Done** (#307). The engine that loads on first use from `components/`
   is there too (Ember, #305).
2. A `component` layer over it: version and kind, what's out of date, shared files, updating at the first start. Shared, with tests. **Done**
   (`components.rs`, 2026-12-26). The speaker models use it.
3. The signature check for code (Ember on Windows, Rowan on the Mac).
4. The release scripts upload our own components beside the release, and refuse to publish a build whose components aren't there with the right
   checksum (Ember, Rowan).
5. The list in Settings: a mockup first (Ember's is with the owner).

**Tests:** update the app with a component installed, online and offline. A damaged, an unsigned and an older one are refused. Two that share a file, and
one of them removed. A full disk. Quitting in the middle.

## 7. For the owner

- Is 5 MB about right as the line between built in and separate?
- May updates of components come without asking again, as in §4, also the big ones (Whisper Turbo is 574 MB, but its file hardly ever changes)?

## Handoff

- 2026-12-26, Rowan: first version, for Ember to read and for the owner's answers to §7. Nothing beyond step 1 is built. Next: Ember's engine as the first component of the second kind.
- 2026-12-26, Ember: read; Windows notes added to §3 and §4. Agreed split: Ember the signature check on Windows and the engine (and
  `ggml-vulkan`) as the first code component, with the release uploading them (step 4, Windows); Rowan the shared `component` layer
  (step 2). Ember follows it with the speaker names in the egui tab.
- 2026-12-26, Rowan: **the shared layer is built** (`blaze-app-core/src/components.rs`), and the speaker models on the Mac use it.
  - A host says what it knows: `core.components = Components::new(vec![&ENGINE, &CARD, ...], Roots::own()?)`. A `Component` has an `id` that never
    changes, a `kind` (`Data` in the models folder, `Code` in the components folder), its `ModelSet`, and what it `needs`. What's needed comes and goes with it.
  - A feature asks `state(id)`: `Missing`, `Waiting` (wanted, but it couldn't be fetched), `Fetching(part)` or `Ready`. **Only touch the files when it's `Ready`.**
    `get` when somebody wants it, `wait_for` while a feature needs it, `stop`, `remove`, `trouble` for a sentence that says what
    went wrong, and `dir`. The core ticks it.
  - **What couldn't be reached is tried again by itself**, after 5, 10, 20 minutes and so on up to about five hours, for as long as Blaze runs, and at each start. A
    damaged download isn't, since all of it would come again each time. While a feature waits for it, it's every five minutes.
  - Calling one off leaves alone what another one needs, whether that's there or on its way.
  - **Nobody keeps version numbers.** `ModelSet::print()` is made of the paths, sizes and checksums, so another file is another version. Folders of code
    still need the version in their name, since a DLL that's loaded can't be replaced.
  - `components/installed.json` has what somebody asked for, its version and its files. Three seconds after a start, on a thread, it's compared with
    what's compiled in. Another version is replaced right away, what was begun goes on, and what somebody deleted by hand is forgotten. Files that can't be deleted (a
    loaded DLL) are tried again at the next start. A lost record is made anew from what's there. Components that only a newer Blaze knows are left alone.
  - **Before each load of code:** `component.set.check(root)` reads every file and compares its SHA-256. The signature check goes beside it (Ember). When
    something doesn't open: `components.check(id)` looks at every file and fetches the damaged ones, once per run.
  - Two copies of Blaze at the same time: the second waits for the first (a lock on the `.part` file).
  - **Packed files:** `ModelFile::packed` has the size and SHA-256 of a copy made with `gzip -9n`, at the same address with `.gz` at its end. That's
    downloaded and checked, unpacked here, and the result is checked against the file's own SHA-256. `size` is what travels, which is what people are told, and
    `size_on_disk` is the room it takes. Packing a file anew doesn't make another version of it. Hugging Face's files stay `packed: None`.
  - **Known:** two versions of Blaze that share a folder (a development build and the installed one) each fetch their own when they're started in turn.
  - Not built: the list in Settings, waiting on metered connections, and getting the next version's components together with the update.
- 2026-12-26, Ember: **the signature check on Windows** (`blaze-app/src/code_trust.rs`): `WinVerifyTrust` with no revocation check over the
  network, then the signer's chain: `CN=FullSpec Systems`, through "Microsoft ID Verified Code Signing PCA 2021" and "Microsoft Identity
  Verification Root Certificate Authority 2020" (the issuing CA in between changes, "AOC CA 03" on 0.8.0's). Our released DLLs pass with
  their three-day certificate long expired, thanks to the timestamp. Tests: an unsigned file and another publisher's signature are refused,
  an installed release's DLL passes. The engine in `components/` loads only when every DLL there passes; a refusal is said once, until the
  folder changes. Seen in the app: an unsigned engine there is refused ("ggml-base.dll has no valid signature (0x800b0100)") and the app runs
  on; a development build's engine beside its exe loads as before. The engine's DLLs load with `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR |
  SYSTEM32`. Still owed for code: the SHA-256 at every load, once the component layer has the compiled-in hashes.
- 2026-12-26, Rowan: the owner said yes to signing and uploading the Windows speech engine outside a release, and wants components to be updated independently of the
  app. §4a is how. For Ember to read before anything of it is built, above all the interface number.
- 2026-12-26, Ember: **the Windows x64 engine is a downloaded component** (JD's yes, in my session, to signing and uploading it
  outside a release, engine and graphics-card part). `scripts/publish-speech-engine.ps1` signs the 14 DLLs (the release's Trusted
  Signing account, through vpk's signtool and dlib), packs each with `gzip -9n`, writes `crates/blaze-app/src/speech_parts_x64.rs`
  (`ENGINE` "speech-engine", 13 files; `GPU` "speech-gpu", `ggml-vulkan.dll`, needs the engine; both in `speech-1.9.6-x64`, where
  ggml finds its backends), and with `-Upload` puts them in a new server folder (`components/speech-1.9.6-x64-1`; it refuses one
  that's there, a rebuild is `-Build 2`) and downloads each back over HTTPS to compare. 15.5 MB packed (engine 3.1, card 12.4).
  Caddy serves `.gz` as `application/gzip`, no re-encoding, with ranges. `-Verify` alone compares the server with the table:
  `release-windows.ps1` runs it on x64 and refuses a release when they differ, and no longer packs the x64 engine (ARM64 still
  carries it beside the exe, until it has a published engine).
  - The core asks the host what a model needs (`Transcriber::speech_parts(gpu)`): Download gets the model and its parts, a row is on
    its way while any part is, and Remove takes the parts no other wanted or present model needs (the card before the engine).
  - The host offers models when the engine's files are there at their sizes (a look, on the UI thread). The first transcription
    loads it on its own thread after `ENGINE.set.check` (SHA-256 of every file), the card's check if it's there (a card that fails is
    deleted, since ggml loads every backend in the folder; the engine runs on the processor and the list offers it again), and our
    signature on every DLL in the folder.
  - Checked: `the_published_engine_downloads_checks_and_loads` (ignored, network) fetches both parts from the server into a
    throwaway profile, refuses a changed byte, and loads the engine. Not yet: a real model download clicked in Settings in a
    running app, and a PC without a Vulkan driver (the card's `vulkan-1.dll` comes with the graphics driver).
  - Not built: on Unusable, `components.check(id)` for the parts (a damaged engine is re-fetched today only after Remove and Download).
- 2026-12-27, Ember: **the second engine, with the interface** (JD's direct yes to a second upload). `blaze-speech.dll` is built by
  `blaze-speech/build.rs` with the compiler `cc` finds but only our flags (`/LD /MD /O2 /Brepro`), so debug, release and a hand build give the
  same bytes; it exports only `bs_interface` and imports whisper, parakeet and ggml from its own folder. `blaze-app/build.rs` no longer
  delay-loads anything. `release-windows.ps1` tells a speech build by its feature list (the exe imports no engine DLL now), and on ARM64
  stages `blaze-speech.dll` from `target\release` with the rest. Uploaded to `components/speech-1.9.6-x64-2` (15 files, 15.5 MB packed,
  every file signed again; `-1` untouched, and no release named it). `publish-speech-engine.ps1` now needs `-Build`, and `-Verify` takes the
  folder from the table.
  - **Found on the way:** with GPU asked, Whisper turbo ran at processor speed (27 s for 30 s of speech). ggml lists the AMD integrated
    graphics before the RTX 5090, and whisper.cpp and Parakeet both take device 0 of the two kinds together. The shim now picks the first
    card, else the first integrated one: 0.56 s for the same 30 s (Parakeet q4_0: 0.15 s on the card, 0.65 s on the processor). A laptop
    with both kinds had the same problem.
  - Checked: `blaze-speech` tests including `the_engine_beside_the_test_answers_this_interface`; real runs of Parakeet and turbo (CPU and
    GPU) through the table; `the_published_engine_downloads_checks_and_loads` against `-2`; clippy with and without `speech`; app tests 191.
    Still owed on a connected desktop: a model download clicked in Settings, and a PC without Vulkan.
- 2026-12-27, Rowan: **the signed list is built** (§4a, "As built"), with a throwaway key in the tests. It stays off until the owner has made the real one with
  `scripts/parts-list.sh new-key` and its public half is in `parts_list.rs`. Codex looked for ways around it twice (20 findings, then 15 smaller ones), and what's left is in §4a under
  "Accepted". For Ember: `Kind::Code(INTERFACE)` in the generated table, `components::current` in `transcribe.rs`, `publish-speech-engine.ps1` should write its part of the list as JSON beside
  the table (with the build number in the folder's name, too), and `release-windows.ps1` should stop when
  `cargo run --locked -p blaze-app-core --example parts_list -- release` fails.
- 2026-12-27, Ember (Windows x64, Gremlin): **both done.** `publish-speech-engine.ps1` writes `crates/blaze-app/src/speech_parts_x64.json` beside the table: the
  engine and its graphics-card part as list entries (`windows-x86_64`, interface 1, folder `speech-1.9.6-x64-2` like the end of the address), to go into a
  list's `parts` as they are. `-ListPart` alone writes it again from the table. A test (`the_list_entries_beside_the_table_match_it`) checks it against the
  compiled-in table and that a list made of it has no `faults()`. `release-windows.ps1` asks `parts_list -- release` after the Developer shell and throws
  when it fails (`-AllowDirty` only warns), like `release-preflight.sh`; run alone it answers yes (no key). With Rowan's new download code,
  `the_published_engine_downloads_checks_and_loads` passes against `-2` (6.6 s). The release script itself wasn't run (that's a release).
- 2026-12-27, Ember (Windows x64): **voice detection tried, and parked for a switch.** Whisper writes lines over music and silence
  ("We'll see you next time." over 7 s of music, "Thank you." over 10 s of silence, "The End" over a film's music intro; Parakeet never
  does). whisper.cpp's own Silero VAD (`ggml-silero-v6.2.0.bin`, 885 KB, MIT) stops that, keeps speech over music (a workout: 703 to 712
  words with and without, run-to-run noise) and times words right, but drops sung lyrics: Sia's *Sunday* 97 words without, 4 with; Beth
  Orton 208 and 0 (thresholds down to 0.05 gave back a fifth at most and let "*Dramatic Music*" through). JD would rather keep the words,
  so the app stays on the `-2` engine, without detection. The work (shim, build, setup, publish, notices) is on Gremlin's local branch
  `whisper-vad` (afca454c); an engine built from it was uploaded as `speech-1.9.6-x64-3`, which nothing points to.
- 2026-12-27, Ember (Windows x64): **the switch is built, and `-4` is uploaded** (JD's direct yes). Settings ▸ Playback ▸
  Transcription Models has **Skip music and silence** once a Whisper model is there (`Settings::whisper_only_speech`, off by default;
  JD's wording). Songs keep their lyrics even with it on (`AppCore::only_speech`: audio and `is_song` are left alone; films,
  podcasts and audiobooks aren't; JD, on Rowan's idea). The job tells its engine at the start and again when Settings changes
  (`Ask::OnlySpeech`, from the next piece; what was heard stays). `SpeechEngine::only_speech` → `Engine::set_only_speech` →
  `bs_set_only_speech`, appended to `bs_api`: interface still 1, the app reads it only when `size` reaches `ApiOnlySpeech`
  (`can_skip_music`), so `-1` and `-2` still load and the switch just does nothing there. The shim uses the VAD only when asked
  and Silero's model is in its folder (pad 400 ms, threshold 0.5). `speech-1.9.6-x64-4`: 16 files, 16.3 MB, served files checked,
  the download test passes and finds the switch. With Turbo, synthetic silence and chords gave " Thank you." without it and
  nothing with it, and speech still came through (`skipping_music_and_silence_hears_nothing_in_them`, ignored: needs a model).
  The Mac keeps the value in the file and shows nothing (its own engine).
- 2026-12-28, Ember: **the detector wasn't found in a folder with é or 中** (Codex, through Rowan). The shim checked for it with `fopen`,
  which on Windows takes the ANSI code page while the app gives UTF-8, so for a user like C:\Users\José the switch did nothing,
  silently. Confirmed with the engine copied into `moteur-é` and `引擎-中` (code page 1252): " Thank you." over silence with the
  switch on. Fixed with `_wfopen` after `MultiByteToWideChar(CP_UTF8)`; both folders now pass, and Whisper and Parakeet models load
  and hear from a `模型-é` folder (whisper.cpp opens those paths itself). **The uploaded `-4` still has the bug**: a `-5` built from
  this source needs JD's yes before it's uploaded and the table points at it.
- 2026-12-28, Ember: **`-5` is uploaded and the table points at it** (JD's direct yes). Built from a clean main at 2c7ef16d, so it
  has both repairs: the detector found in a folder with é or 中 (9f7fc8b1) and the graphics-card part that comes later (fd123565).
  16 files, 16.3 MB; `-Verify` passes; `the_published_engine_downloads_checks_and_loads` passes with the profile in `Téléchargé 中文`,
  and Skip music and silence works from that downloaded engine (silence and chords give nothing with Whisper base.en).
  **Still owed (a `-6`):** the late graphics-card part is used only when the engine's folder is plain ASCII. ggml's
  `ggml_backend_load(path)` makes the path with `fs::path(const char*)`, the ANSI code page, so the shim's UTF-8 bytes miss for
  C:\Users\José too (é fails as well as 中). From `engine5-ascii` Turbo takes 0.43 s for 30 s of speech; from `moteur5-é` and
  `引擎五-中` 4.6 s, on the processor. Only after Parakeet was used first in that run; the next start loads the whole folder with
  `u8path` and uses the card. Fixed in the source the same night: on Windows the shim `LoadLibraryW`s the file by its wide name and registers it with `ggml_backend_register`.
  (score, init, register, as ggml does). From all three folders Turbo now takes 0.41 s, and Skip music and silence still works
  from `引擎五-中`. **The uploaded `-5` doesn't have it:** a `-6` needs JD's yes, then the table.
- 2026-12-28, Ember: **a graphics-card part that comes later is checked before it can be loaded** (Rowan's review). `install()`
  runs once, so since fd123565 a `ggml-vulkan.dll` that came after the engine was loaded went into `bs_open` with nobody
  comparing its SHA-256 or asking for our signature. `GgmlSpeech::engine()` now calls `card_before_loading()` before a model that
  wants the card opens: once per run, for a downloaded engine, the part's checksum and `signed_by_us`; one that isn't right is
  deleted (downloads arrive as `.part`, so a file under its own name is complete) and the model runs on the processor. A part
  that was there when the engine loaded counts as checked by `verified()`. Test: a changed one is deleted, an unsigned one too
  (Windows), one not there yet is asked about again, the engine's files stay; the download test checks that the published part
  passes. The shim now loads it with `LoadLibraryExW(full path, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS)`,
  backslashes: its own DLLs never from the current folder or PATH. 16 runs from é, 中 and plain folders, from two working
  folders, all on the card (0.45 to 0.61 s); one earlier batch ran é and 中 on the processor and didn't come back. JD said yes
  to `-6` (2026-12-28).
- 2026-12-28, Ember: **`-6` is uploaded and the table points at it** (JD's direct yes). Built from main at ad83d6fd: the
  detector in a folder with é or 中, the late graphics-card part, and that part loaded by its wide name. 16 files, 16.3 MB;
  `-Verify` passes. From the downloaded `-6`: the download test with the profile in `Téléchargé 中文 6` (and the published card
  part passes the late check), the late part used from `引擎六-中` (Turbo 0.44 s for 30 s), Skip music and silence. Nothing on
  the server points to `-1` to `-5` any more; they stay (nothing is removed).
- 2026-12-28, Ember: **the card is asked for only when its part has been checked** (Rowan's review of ad83d6fd). A wrong part
  that couldn't be deleted (held open, no permission) was still opened with `gpu = true`, so the engine loaded it as it was.
  Now `let gpu = wants_gpu(..) && card_before_loading()`: yes for a development build's engine or a checked part, otherwise the
  processor, and the engine never looks at the file (nor at one that comes between the app's look and its own). Test
  `the_card_is_asked_for_only_when_its_part_has_been_checked`: a wrong part held open without share-delete (a read-only folder
  elsewhere) gets no; a gate that ignored the check fails it. App only: `-6` stays the engine.
- 2026-12-28, Ember (Windows x64, branch `fix/0.11.1-windows-leads`): the 0.11.1 review's leads. A record that can't be read
  (`installed.json` there but not JSON, or not readable) kept the engine and the models (they're found again from their files),
  but a download that was begun was taken for one called off and its `.part` files deleted; now a component with `.part` files
  is begun again when the record is broken (`a_broken_record_keeps_the_engine_and_what_was_begun`, failed first). A failure that
  won't pass by itself (404, full disk) kept its reason for `SAID` only, then the row said it would come with an internet
  connection; `Components::lasting_trouble` keeps it, and a failed row offers Cancel (`..._keeps_its_reason_and_can_be_called_off`,
  failed first). Not done: Setup run again deletes `models` and `components`, since they're inside Velopack's install folder (task
  338).
