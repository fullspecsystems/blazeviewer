//! `blaze-app-core` — Blaze Viewer's platform-neutral orchestration model (NS0, ADR-021).
//!
//! The winit shell (`blaze-app`) used to own the command vocabulary, the physical-key
//! model, and the keymap directly. The macOS native-UI track ([ADR-021]) needs the
//! *same* model driven by an AppKit/SwiftUI host instead of winit, so it is lifted
//! here — into a crate with **no winit/egui/wgpu/Swift dependency**. Each shell
//! supplies a thin adapter from *its* key/event types into these:
//!
//! - winit: `blaze_app::blaze_key_winit` (`winit::KeyCode → BlazeKey`);
//! - AppKit (future): an `NSEvent → BlazeKey` mirror.
//!
//! What lives here is shell-neutral but *not* necessarily I/O-free: the keymap
//! loader reads/writes `keymap.toml` under [`config_dir`]. That's platform code,
//! not shell code — the distinction the crate boundary enforces is "no UI toolkit,"
//! not "no filesystem." (Contrast `blaze-core`, which is strictly pure.)
//!
//! Privacy (task #2): the only disk access here is read-only keymap config plus an
//! explicit user-initiated keymap save — never anything photo-derived.
//!
//! [ADR-021]: ../../../.taskmaster/docs/decisions.md

/// The one-line product tagline, shared across every surface that shows it — the CLI
/// `--help` header (`blaze-cli`), the About dialog, and the Windows file-association
/// description — so the three can never drift apart again. Keep it short: it stands
/// alone atop `--help` and sits under the [`APP_NAME`] in the About box.
pub const TAGLINE: &str = "An ultra-fast image and video viewer";

/// The product's **display name** — the form a user reads. The About box, the Windows
/// `ApplicationName` capability, Explorer's ProgId labels, the folder verb.
///
/// Deliberately separate from [`APP_IDENT`]: a display name may contain spaces where an
/// identifier may not. Do not collapse them back into one constant.
pub const APP_NAME: &str = "Blaze Viewer";

/// The product name as a **space-free identifier**. Used for the Windows ProgIds
/// (`<APP_IDENT>.Image`), the `SOFTWARE\<APP_IDENT>` registry tree, the
/// `RegisteredApplications` value name — and the `ms-settings:defaultapps?registeredApp*=`
/// URI that references it, where a space would need percent-encoding — plus the
/// single-instance mutex, and the config-dir name on Windows/macOS.
///
/// Not [`APP_NAME`] (may have spaces) and not [`APP_SLUG`] (lowercase); this is the
/// PascalCase middle ground.
pub const APP_IDENT: &str = "BlazeViewer";

/// The **lowercase slug**: the executable name (`<APP_SLUG>.exe`) and the Linux config
/// dir (`~/.config/<APP_SLUG>`).
pub const APP_SLUG: &str = "blazeviewer";

pub mod action;
mod address;
pub mod animation;
pub mod app_core;
pub mod app_core_impl;
pub mod archive;
pub mod archive_card;
#[cfg(test)]
mod asks_no_drive;
mod copying;
// The archive-open worker lifecycle (task #126 step 2), the companion to `dir_scan`: one-shot,
// retrying and secret-bearing where the walk is streaming. Read its privacy note before
// touching the password path.
pub mod archive_open;
pub mod audio;
pub mod audio_session;
pub mod background;
pub mod batch;
pub mod book;
pub mod browse;
mod browse_counts;
pub mod browse_folder;
pub mod browse_keys;
pub mod browse_picks;
pub mod browse_tiles;
pub mod bursts;
pub mod caption;
pub mod config;
pub mod console;
pub mod contract;
pub mod cues;
pub mod elsewhere;
mod folder_contents;
mod folder_size;
pub mod folder_work;
// Where the speech models and components are kept on Windows, beside Velopack's install folder (task #338).
/// One entry of the Windows Recycle Bin, deleted for good only if it's the one Blaze put there (task #412).
#[cfg(windows)]
pub mod bin_entry;
pub mod data_folders;
pub mod dates;
pub mod decode_pool;
pub mod delete;
pub mod describe;
pub mod dir_scan;
pub mod documentation;
pub mod ends;
pub mod engine;
pub mod export;
pub mod export_panel;
pub mod export_preview;
pub mod export_worker;
// What's known of a file that Blaze doesn't show (task #452): its kind in words, a few facts and its own small picture.
pub mod file_facts;
pub mod file_preview;
mod folder_list;
pub mod folder_tree;
pub mod follow;
pub mod frame_capture;
pub mod fs_tree;
pub mod network_place;
pub mod opening;
mod pdf;
pub use pdf::pdf_bytes;
pub use rename::name_trouble;
// AI generation metadata (task #137): ComfyUI / Automatic1111 recipes read out of
// PNG text chunks. Pure parsing — its safety invariant is "a fact is emitted only
// when every viable candidate agrees, else omitted."
pub mod genmeta;
pub mod image_text;
mod jpeg_orientation;
pub mod karaoke;
pub mod karaoke_lyrics;
pub mod keymap;
pub mod launch;
pub mod library_change;
pub mod library_fetch;
pub mod library_model;
pub mod library_news;
pub mod library_tree;
pub mod library_view;
pub mod live_model;
pub mod live_movies;
mod live_pair;
// The off-thread video Details probe (task #98): opening a container is an unbounded
// wait, so it never happens on the event loop.
pub mod command_target;
pub mod components;
pub mod media_details;
pub mod meta;
pub mod metered;
pub mod metrics;
pub mod model_files;
pub mod perf;
// Double-encoded-UTF-8 repair (task #90.2). Subtitles are the worst-encoded text on a
// computer; this undoes the `â™ª`-for-`♪` transform when — and only when — it can prove
// the text really was double-encoded. Pure.
pub mod blaze_key;
pub mod file_stamp;
pub mod left_off;
pub mod media;
pub mod mojibake;
pub mod nav_tip;
pub mod overlay;
mod packed_folder;
pub use packed_folder::shown_path;
pub mod panels;
pub mod parts_list;
pub mod passing_date;
pub mod pdf_text;
pub mod places;
pub mod poster_select;
pub mod prompt;
pub mod quick_sort;
pub mod raw_files;
pub mod readers;
mod rename;
pub mod rename_batch;
pub mod rename_desk;
pub mod rename_fields;
pub mod rename_list;
pub mod rename_many;
pub mod rename_signs;
pub mod rename_words;
pub mod rename_work;
pub mod retry;
mod rights;
pub mod save_rotation;
pub mod scan;
pub mod scene_art;
pub mod scene_play;
pub mod secret;
pub mod selection;
pub mod settings;
mod settings_text;
pub(crate) mod summary;
pub mod tools;
pub mod trashed;
// Sidecar subtitle discovery (task #90.1): pure matching rules over a list of sibling
// names, so one implementation serves both loose files and archive entries.
// Which key a press with Command or Ctrl counts as (task #343), the one rule for both shells.
pub mod shortcut_key;
pub mod sidecar;
pub mod slide_motion;
pub mod slideshow;
// Subtitle selection + style + placement (task #90.3/#90.4): the pure decisions behind
// the overlay — which track shows, how it looks, and where it goes.
pub mod subtitle;
// The runtime that joins them to the screen: workers, the cue clock, and the bitmap +
// rect both shells composite.
pub mod subtitle_engine;
// The Settings preview (task #90.4): a sample frame drawn with the REAL rasterizer and
// the REAL placement math, so it cannot drift from what a film actually shows.
pub mod subtitle_preview;
pub mod text_file;
pub mod thumbs;
pub mod timing;
// The shared media-track formatter (task #98): one place a track turns into the line
// a human reads — Details now, the #99 picker later.
#[cfg(test)]
mod old_formats_attack_tests;
#[cfg(test)]
mod test_memory;
pub mod tracks;
pub mod undo;
// Sharp zoom for vector pictures (task #169.5).
/// How loud a song is over its length (task #179).
pub mod chapter_art;
pub mod cue_sheet;
pub mod module_notes;
pub mod play_folder;
pub mod playback_speed;
pub mod scad_watch;
pub mod song_file;
#[cfg(feature = "ffprobe")]
pub mod song_preview;
pub mod speakers;
pub mod spectrogram;
/// What Details says about an audio file (task #179).
pub mod track_details;
/// What an audio file shows as its picture (task #179).
pub mod track_picture;
pub mod transcription;
pub mod user_folders;
pub mod vector_detail;
pub mod video;
pub mod video_native;
pub mod video_session;
pub mod walk;
pub mod waveform;
pub mod web_links;
pub mod words;

pub use action::{Action, ActionKind};
pub use app_core::{
    AppCore, ArchivePdf, ArchiveScope, FitStash, Nav, PanInertia, PreviewWatchdog, Viewport,
    ZoomEase, ZoomInertia,
};
pub use app_core_impl::other_card::OtherCard;
/// The FFmpeg video-audio decoder (task #84 §7), re-exported so the macOS FFI
/// crate can feed its AVAudioEngine sink without a direct blaze-decode edge.
#[cfg(feature = "ffvideo")]
pub use blaze_decode::{AudioError, AudioInput, FfAudioDecoder, Paced, Places, SoundDecoder, Turn};
/// The demux-only compressed packet source (video-overhaul Phase 3), re-exported
/// so the macOS FFI crate can feed the AVSampleBufferDisplayLayer presenter
/// without a direct blaze-decode edge.
#[cfg(feature = "ffvideo")]
pub use blaze_decode::{DemuxPacket, DemuxStreamInfo, DoviConfig, VideoCodec, VideoDemuxer};
pub use blaze_key::BlazeKey;
pub use browse_counts::in_the_cloud as is_only_in_the_cloud;
pub use config::{components_dir, config_dir, models_dir};
pub use contract::{CoreEffect, CoreEvent, KeyResolution, MenuState, Modifiers};
pub use follow::{FollowState, ScrollTo};
pub use keymap::{KeyChord, Keymap};
pub use launch::{LaunchOverrides, SlideshowStart, StartAt};
pub use meta::PhotoMeta;
pub use overlay::{InspectorTab, LeftTab, NativeToast, Panels, SlotContent, Toast, ToastIcon};
pub use secret::SecretString;
pub use shortcut_key::{shortcut_key, PressedKeys};
pub use slideshow::Slideshow;
pub use undo::UndoAction;
pub use video::{
    AudioClockSample, AudioClockState, LibraryItemKind, VideoContainer, VideoMetadata,
    VideoQueueBudget, VideoSessionState,
};
