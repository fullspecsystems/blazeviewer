#if BLAZE_MOVIE_LAB
#if !DEBUG
#error("The playback lab must only be compiled in a debug build.")
#endif
import AppKit
import QuartzCore

// Measure the operation that blocked on real displays. An uncongested
// compositor can retire all the drawables quickly and hide a regression.
final class MovieLabMetalLayer: CAMetalLayer {
    private let lock = NSLock()
    private var requests = 0
    var drawableRequests: Int { lock.withLock { requests } }

    override func nextDrawable() -> CAMetalDrawable? {
        lock.withLock { requests += 1 }
        return super.nextDrawable()
    }
}

// Private, muted, single-case app driven by scripts/av-sync/soak.py.
// Test the real commands and renderer. No key events or system media controls.
extension CoreModel {
    @MainActor
    func runMovieLab() async {
        let env = ProcessInfo.processInfo.environment
        guard let seconds = Double(env["BLAZE_MOVIE_LAB"] ?? ""), seconds >= 10,
              let duration = Double(env["BLAZE_DURATION"] ?? ""), duration > 0 else { exit(64) }
        func event(_ s: String) {
            try? FileHandle.standardError.write(contentsOf: Data("SOAK \(s)\n".utf8))
        }
        func wait(_ seconds: Double) async {
            try? await Task.sleep(for: .seconds(seconds))
        }
        func seek(_ target: Double) {
            event("seek target=\(Int(1000 * target))")
            seekVideoFraction(target / duration)
        }
        event("boot pid=\(getpid())")
        let activity = ProcessInfo.processInfo.beginActivity(
            options: [.userInitiatedAllowingIdleSystemSleep], reason: "Blaze playback diagnostics")
        defer { ProcessInfo.processInfo.endActivity(activity) }

        // Covered windows and sleeping displays can lose CADisplayLink ticks.
        // Label timer-driven intervals explicitly. They exercise decode, selection,
        // audio and rendering, but aren't evidence about physical display pacing.
        let pulse = Task { @MainActor in
            var last = 0.0
            var fallback = false
            while !Task.isCancelled {
                let now = CACurrentMediaTime()
                if let pump = framePump, !pump.paused {
                    if now - pump.lastDisplayTick > 0.25 {
                        fallback = true
                        self.pump()
                    }
                }
                if now - last >= 0.25 {
                    event("tick pos=\(Int(videoFraction * duration * 1000)) playing=\(videoPlaying ? 1 : 0) timer=\(fallback ? 1 : 0)")
                    last = now
                    fallback = false
                }
                try? await Task.sleep(for: .milliseconds(8))
            }
        }
        defer { pulse.cancel() }

        await wait(0.35)
        if let win = hostWindow {
            let scale = win.backingScaleFactor
            win.setContentSize(NSSize(width: 1282 / scale, height: 840 / scale))
        }
        await wait(2)
        event("start")
        if env["BLAZE_SEQUENCE"] == "live-photo-controls" {
            // Open the paired still. A hidden timeline is meaningful only with Info on.
            func until(_ seconds: Double, _ ready: () -> Bool) async -> Bool {
                let limit = CACurrentMediaTime() + seconds
                while !ready() && CACurrentMediaTime() < limit { await wait(0.01) }
                return ready()
            }
            if !infoLineVisible { menuAction("info") }
            let ready = await until(5) { self.infoLineVisible && self.playHintKind == 1 }
            menuAction("play_pause")
            let started = await until(5) { self.labPhotoPlaying && self.labPhotoControls }
            let session = labPhotoSession
            let routeOK: Bool
            switch env["BLAZE_LIVE_PHOTO"] {
            case "session": routeOK = session
            case "animation": routeOK = !session
            default: routeOK = true
            }
            await wait(0.25)
            let photo = infoLineVisible && infoLineIsLive && !infoLineIsVideo && labPhotoControls
            menuAction("play_pause")
            let paused = await until(1) { !self.labPhotoPlaying && self.labPhotoControls }
            menuAction("play_pause")
            let resumed = await until(1) { self.labPhotoPlaying && self.labPhotoControls }
            let finished = await until(duration + 3) { !self.labPhotoPlaying }
            menuAction("play_pause")
            await wait(0.75) // past the previous 450 ms return-to-still deadline
            let replay = labPhotoPlaying && labPhotoControls
            menuAction("frame_next")
            // A step during playback stays on its current route. A step from
            // the still uses the exact-frame animation decoder on either route.
            let step = await until(3) {
                self.labPhotoSession == session && !self.labPhotoPlaying && self.labPhotoControls
            }
            menuAction("play_pause")
            let fromStep = await until(2) {
                self.labPhotoSession == session && self.labPhotoPlaying && self.labPhotoControls
            }
            let ended = await until(duration + 3) { !self.labPhotoPlaying }
            await wait(0.75)
            let reverted = ended && !labPhotoSession && labPhotoControls && infoLineIsLive
            menuAction("frame_next")
            await wait(1.5)
            let stillStep = !labPhotoPlaying && !labPhotoSession && labPhotoControls
            menuAction("play_pause")
            let scrub = await until(2) {
                self.labPhotoPlaying && !self.labPhotoSession && self.labPhotoControls
            }
            menuAction("next")
            let left = await until(2) { !self.labPhotoSession && !self.labPhotoPlaying && self.labPhotoControls }
            let passed = ready && started && routeOK && photo && paused && resumed && finished &&
                replay && step && fromStep && reverted && stillStep && scrub && left
            event("live-photo passed=\(passed) session=\(session) routeOK=\(routeOK) ready=\(ready) " +
                  "started=\(started) photo=\(photo) paused=\(paused) resumed=\(resumed) finished=\(finished) " +
                  "replay=\(replay) step=\(step) fromStep=\(fromStep) reverted=\(reverted) " +
                  "stillStep=\(stillStep) scrub=\(scrub) left=\(left)")
            NSApp.terminate(nil)
            return
        }
        if env["BLAZE_DISC_TEST"] == "1" {
            if env["BLAZE_SEQUENCE"] == "disc-browse" {
                for _ in 0..<400 {
                    if discNotice != nil { break }
                    await wait(0.05)
                }
                guard let notice = discNotice else {
                    event("disc-browse notice missing")
                    NSApp.terminate(nil)
                    return
                }
                await wait(3.5)
                let held = discNotice?.id == notice.id && playHintKind != 5
                answerDiscNotice(notice.id, browse: true)
                for _ in 0..<240 {
                    if currentImageFolder().hasSuffix("/STREAM") && playHintKind == 2 { break }
                    await wait(0.05)
                }
                let browsed = currentImageFolder().hasSuffix("/STREAM") && playHintKind == 2
                event("disc-browse passed=\(held && browsed && discNotice == nil && !videoShowing)")
                NSApp.terminate(nil)
                return
            }
            // Episode and bonus discs have a regular Play hint. They should
            // never claim one arbitrary episode is the main feature.
            let dvdTitle = env["BLAZE_DVD_TITLE"]
            let expectedHint = dvdTitle == nil ? 5 : 2
            // Wait for the actual folder worker, poster and chapter catalog on SMB.
            for _ in 0..<400 {
                if playHintKind == expectedHint && chapterMenuID != 0 { break }
                await wait(0.05)
            }
            refreshChapters()
            let dvd = env["BLAZE_DVD"] == "1"
            let featureLabel = dvdTitle.map { "DVD · Title \($0)" } ?? (dvd ? "DVD · Main Feature" : "Blu-ray")
            let named = env["BLAZE_DISC_TITLE"].map { infoLineText.contains($0) } ?? true
            let labelled = named && infoLineText.contains(featureLabel) && infoLineText.contains("chapters")
            let ready = labelled && playHintKind == expectedHint && !videoShowing && chapters.count >= (dvd ? 3 : 4)
            event("disc ready=\(ready) label=\(labelled) chapters=\(chapters.count) hint=\(playHintKind)")
            if !ready { NSApp.terminate(nil); return }
            if dvd, env["BLAZE_SEQUENCE"] == "dvd-joins" {
                // Split VOBs are one continuous title. Keep the decoder,
                // chapter session and transport alive across each boundary.
                let joins = (env["BLAZE_DVD_JOINS"] ?? "").split(separator: ",").compactMap { Double($0) }
                menuAction("play_pause")
                for _ in 0..<150 {
                    if videoPlaying && chapterSessionID != 0 { break }
                    await wait(0.05)
                }
                let session = chapterSessionID
                var passed = videoPlaying && session != 0 && !joins.isEmpty
                for (index, join) in joins.enumerated() where passed {
                    let start = max(join - 2.0, 0)
                    seek(start)
                    var before = false
                    var after = false
                    var setupWaits = 0
                    for _ in 0..<160 {
                        await wait(0.05)
                        let pos = videoFraction * duration
                        // Seeking to the test interval can itself cross a
                        // clock reset. Wait for a moving playhead at least
                        // a second before the cut, then require continuous
                        // playback and the same session across the cut.
                        if !before && (!videoPlaying || pos < start + 0.08) {
                            setupWaits += 1
                            continue
                        }
                        guard videoPlaying, chapterSessionID == session else { break }
                        if pos < join - 1 { before = true }
                        if before && pos > join + 0.5 && pos < join + 1 { after = true; break }
                    }
                    passed = before && after
                    event("dvd-join index=\(index) setupWaits=\(setupWaits) passed=\(passed)")
                }
                event("dvd-joins passed=\(passed)")
                NSApp.terminate(nil)
                return
            }
            if env["BLAZE_SEQUENCE"] == "disc-joins",
               let first = Double(env["BLAZE_FIRST_JOIN"] ?? ""),
               let last = Double(env["BLAZE_LAST_JOIN"] ?? "") {
                // Disc reader changes can briefly buffer. Cross the first
                // boundary, then jump both ways while paused. A two-clock
                // DVD has no third reader, so finish in its second part.
                func at(_ target: Double, playing: Bool, tolerance: Double = 0.35) async -> Bool {
                    for _ in 0..<160 {
                        let pos = videoFraction * duration
                        if videoShowing && videoPlaying == playing && abs(pos - target) < tolerance { return true }
                        await wait(0.05)
                    }
                    event("join miss target=\(target) actual=\(videoFraction * duration) playing=\(videoPlaying)")
                    return false
                }
                // Some concert DVDs have no subtitles. Check the audio
                // choice across the reset independently of the cue test.
                let mix = env["BLAZE_JOIN_AUDIO_ROW"].flatMap(Int.init)
                if let mix, audioTrackRows().indices.contains(mix) { selectAudioTrack(mix) }
                menuAction("play_pause")
                var passed = await at(0, playing: true, tolerance: 1)
                let logo = chapterSessionID
                let withTracks = env["BLAZE_JOIN_TRACKS"] == "1"
                func activeAudio() -> Int { audioTrackRows().first(where: { $0.active })?.id ?? -1 }
                if let mix {
                    for _ in 0..<50 {
                        if activeAudio() == mix { break }
                        await wait(0.05)
                    }
                    event("join initial audio=\(activeAudio())")
                    passed = passed && activeAudio() == mix
                }
                if withTracks {
                    selectAudioTrack(1)
                    selectSubtitleTrack(2)
                    for _ in 0..<50 {
                        if activeAudio() == 1 { break }
                        await wait(0.05)
                    }
                    passed = passed && activeAudio() == 1
                    event("join selected=\(activeAudio())")
                }
                seek(first - 1.8)
                passed = await at(first + 0.5, playing: true) && passed
                let body = chapterSessionID
                event("join first=\(videoFraction * duration) stable-controls=\(logo == body)")
                passed = passed && logo == body && body != 0
                if let mix {
                    await wait(0.5)
                    event("join next audio=\(activeAudio())")
                    passed = passed && activeAudio() == mix
                }
                if withTracks {
                    await wait(dvd ? 2.1 : 0.65)
                    let caption = subtitleImage != nil
                    event("join selected=\(activeAudio()) cue=\(caption)")
                    passed = passed && caption && activeAudio() == 1
                }
                menuAction("play_pause")
                await wait(0.3)
                let targets = dvd ? [first - 2, first + 3, first - 1, first + 5]
                                  : [first - 3, first + 30, last + 0.25, first + 12]
                for target in targets {
                    seek(target)
                    await wait(1.25)
                    let ok = await at(target, playing: false)
                    passed = passed && ok
                    event("join paused=\(ok) actual=\(videoFraction * duration)")
                }
                seek(last - 2)
                await wait(1)
                menuAction("play_pause")
                passed = await at(last + 0.3, playing: true) && passed
                await wait(duration - last + 0.5)
                let ended = !videoPlaying && videoFraction * duration > duration - 0.2
                event("join ended=\(ended) actual=\(videoFraction * duration)")
                menuAction("play_pause")
                let replay = await at(0, playing: true, tolerance: 1)
                event("disc-joins replay=\(replay) passed=\(passed && ended && replay)")
                NSApp.terminate(nil)
                return
            }
            if env["BLAZE_SEQUENCE"] == "disc-sidecar" {
                // A generated short stream with a single external SRT covering the first seconds.
                menuAction("play_pause")
                for _ in 0..<200 {
                    if videoPlaying && subtitleTrackRows().count > 2 { break }
                    await wait(0.05)
                }
                let rows = subtitleTrackRows()
                let found = rows.count == 3 && rows[2].label.contains("English")
                if found { selectSubtitleTrack(2) }
                for _ in 0..<80 {
                    if subtitleImage != nil { break }
                    await wait(0.05)
                }
                event("disc-sidecar passed=\(found && subtitleImage != nil && videoPlaying) rows=\(rows.count)")
                NSApp.terminate(nil)
                return
            }
            if env["BLAZE_SEQUENCE"] == "disc-pgs" {
                // Use row indices, position in seconds and original pixel widths.
                // Do not record titles, paths, language names or frame contents.
                menuAction("play_pause")
                for _ in 0..<240 {
                    if videoPlaying && subtitleTrackRows().count >= 3 { break }
                    await wait(0.05)
                }
                let rows = subtitleTrackRows()
                let labels = rows.dropFirst(2).map(\.label)
                var passed = videoPlaying && !labels.isEmpty &&
                    labels.allSatisfy { $0.contains(dvd ? " · VobSub" : " · PGS") } && Set(labels).count == labels.count
                event("disc-pgs labels=\(passed) tracks=\(labels.count)")
                if !passed { NSApp.terminate(nil); return }
                menuAction("play_pause")
                await wait(0.4)
                func expect(_ width: Int) async -> Bool {
                    for _ in 0..<120 {
                        let pixels = subtitleImage?.width ?? 0
                        let canvas = CGFloat(Double(env["BLAZE_PGS_CANVAS"] ?? "") ?? 1920)
                        let scale = hostWindow?.backingScaleFactor ?? 1
                        let expected = CGFloat(width) * CGFloat(videoPlacement().w) / canvas
                        if pixels == width && abs(subtitleRect.width * scale - expected) < 0.5 {
                            event("disc-pgs width=\(width) points=\(Int(subtitleRect.width))")
                            return true
                        }
                        await wait(0.05)
                    }
                    event("disc-pgs miss=\(width) actual=\(subtitleImage?.width ?? 0) pos=\(videoFraction * duration)")
                    return false
                }
                let steps = (env["BLAZE_PGS_STEPS"] ?? "").split(separator: ",")
                if steps.isEmpty { passed = false }
                for (index, step) in steps.enumerated() {
                    let fields = step.split(separator: "/")
                    guard fields.count == 3, let row = Int(fields[0]), rows.indices.contains(row),
                          let seconds = Double(fields[1]), let width = Int(fields[2]) else { passed = false; break }
                    selectSubtitleTrack(row)
                    if seconds >= 0 { seek(seconds) }
                    await wait(0.35)
                    if !(await expect(width)) { passed = false; break }
                    if index == 0, env["BLAZE_PGS_CONTROLS"] == "1" {
                        // Start on a low caption in a short window. Clear transient
                        // reveals first so we can exercise the persistent bar twice.
                        menuAction("info")
                        await wait(0.4)
                        if videoControlsVisible {
                            menuAction("info")
                            await wait(0.4)
                        }
                        let authored = subtitleRect
                        menuAction("info")
                        await wait(0.4)
                        let raised = subtitleRect
                        let lifted = videoControlsVisible && raised.minY < authored.minY &&
                            raised.size == authored.size && raised.minX == authored.minX
                        menuAction("info")
                        await wait(0.4)
                        let restored = !videoControlsVisible && subtitleRect == authored
                        let original = SubtitleStyleDraft(form: subtitleStyleForm())
                        var draft = original
                        let videoWidth = CGFloat(videoPlacement().w) / (hostWindow?.backingScaleFactor ?? 1)
                        var scaled = true
                        for requested in [0.40, 1.33] {
                            draft.pictureScale = requested
                            subtitleStyleEdited(draft.toForm())
                            await wait(0.4)
                            let factor = min(CGFloat(requested), videoWidth / authored.width)
                            scaled = scaled && subtitleImage?.width == width &&
                                abs(subtitleRect.width - authored.width * factor) < 0.5 &&
                                abs(subtitleRect.height - authored.height * factor) < 0.5 &&
                                abs(subtitleRect.midX - authored.midX) < 0.5 &&
                                abs(subtitleRect.maxY - authored.maxY) < 0.5
                            event("disc-pgs requested=\(requested) actual=\(subtitleRect.width / authored.width)")
                        }
                        subtitleStyleEdited(original.toForm())
                        await wait(0.4)
                        event("disc-pgs lifted=\(lifted) restored=\(restored) scaled=\(scaled)")
                        passed = passed && lifted && restored && scaled && subtitleRect == authored
                    }
                    if index == 0, let win = hostWindow, env["BLAZE_PGS_RESIZE"] == "1" {
                        // 520 pt minimum on a Retina display.
                        for px in [1040, 1920, 3840, 1282] {
                            let w = CGFloat(px) / win.backingScaleFactor
                            win.setContentSize(NSSize(width: w, height: w * 0.6 + 60))
                            await wait(0.35)
                            let actual = Int(videoPlacement().w.rounded())
                            event("disc-pgs requested=\(px) video=\(actual)")
                            if abs(actual - px) > 2 { passed = false }
                            if !(await expect(width)) { passed = false }
                        }
                    }
                }
                // Paused frame steps use the displayed PTS. A live poll can
                // observe the transition up to a whole display tick later.
                if passed, let boundaries = env["BLAZE_PGS_EDGES"] {
                    for edge in boundaries.split(separator: ",") {
                        let fields = edge.split(separator: "/")
                        guard fields.count == 2, let at = Double(fields[0]), let width = Int(fields[1]) else {
                            passed = false
                            break
                        }
                        seek(at - 0.15)
                        await wait(1.1)
                        var samples = 0
                        var before = false
                        var after = false
                        for _ in 0..<7 {
                            menuAction("frame_next")
                            await wait(0.18)
                            let time = videoFraction * duration
                            let pixels = subtitleImage?.width ?? 0
                            event("disc-pgs step=\(time) width=\(pixels)")
                            guard abs(time - at) < 0.05 else { continue }
                            if time < at - 0.002 {
                                before = pixels != width
                            } else {
                                after = pixels == width
                            }
                            samples += 1
                        }
                        passed = passed && samples >= 2 && before && after
                    }
                }
                if passed && !videoPlaying, let end = Double(env["BLAZE_PGS_CLEAR"] ?? ""),
                   env["BLAZE_PGS_EDGES"] == nil {
                    menuAction("play_pause")
                    for _ in 0..<300 {
                        if subtitleImage == nil { break }
                        await wait(0.025)
                    }
                    let actual = videoFraction * duration
                    passed = abs(actual - end) < 0.2 && subtitleImage == nil
                    event("disc-pgs live-clear=\(actual) passed=\(passed)")
                    menuAction("play_pause")
                    await wait(0.35)
                }
                event("disc-pgs passed=\(passed && videoShowing && !videoPlaying)")
                NSApp.terminate(nil)
                return
            }
            if env["BLAZE_SEQUENCE"] == "disc-audio" {
                // Check the actual menu and decoder against the expected
                // audio rows without recording file names or track titles.
                let expected = (env["BLAZE_AUDIO_LANGUAGES"] ?? "").components(separatedBy: ",")
                let first = Int(env["BLAZE_AUDIO_DEFAULT"] ?? "0") ?? 0
                let other = Int(env["BLAZE_AUDIO_SWITCH"] ?? "1") ?? 1
                let rows = audioTrackRows()
                let labelled = rows.count == expected.count && zip(rows, expected).allSatisfy {
                    !$1.isEmpty && $0.label.hasPrefix($1 + " · ")
                }
                event("disc-audio rows=\(rows.count) labelled=\(labelled)")
                guard labelled, rows.indices.contains(first), rows.indices.contains(other), first != other else {
                    NSApp.terminate(nil)
                    return
                }
                func activeRow() -> Int { audioTrackRows().first(where: { $0.active })?.id ?? -1 }
                let pick = env["BLAZE_POSTER_AUDIO"] == "1"
                let expectedStart = pick ? other : first
                var passed = activeRow() == first
                if pick { selectAudioTrack(other) }
                passed = passed && activeRow() == expectedStart
                event("disc-audio poster=\(activeRow())")
                menuAction("play_pause")
                for _ in 0..<200 {
                    if videoPlaying && activeRow() >= 0 { break }
                    await wait(0.05)
                }
                let initial = activeRow()
                passed = passed && videoPlaying && initial == expectedStart
                for row in (pick ? [first, other] : [other, first]) where passed {
                    selectAudioTrack(row)
                    for _ in 0..<160 {
                        if activeRow() == row { break }
                        await wait(0.05)
                    }
                    await wait(0.4)
                    passed = activeRow() == row && videoPlaying
                    event("disc-audio selected=\(activeRow())")
                }
                event("disc-audio initial=\(initial) passed=\(passed)")
                NSApp.terminate(nil)
                return
            }
            if env["BLAZE_SEQUENCE"] == "disc-assets" {
                // Cross the normal 3 s expiry after a hover exit, browse a real
                // asset, then return and start the film with the P action.
                playHintHover(true)
                playHintHover(false)
                await wait(3.5)
                let pinned = playHintVisible && playHintKind == 5
                menuAction("next")
                for _ in 0..<160 {
                    if !infoLineText.contains(featureLabel) && !infoLineText.isEmpty { break }
                    await wait(0.05)
                }
                let advanced = !infoLineText.contains(featureLabel) && !infoLineText.isEmpty &&
                    !(playHintVisible && playHintKind == 5)
                event("disc pinned=\(pinned) advanced=\(advanced)")
                if !advanced { NSApp.terminate(nil); return }
                menuAction("prev")
                for _ in 0..<160 {
                    if playHintVisible && playHintKind == 5 { break }
                    await wait(0.05)
                }
                let back = playHintVisible && playHintKind == 5 && infoLineText.contains(featureLabel)
                if back { menuAction("play_pause") }
                for _ in 0..<240 {
                    if !back || videoPlaying { break }
                    await wait(0.05)
                }
                let playing = videoPlaying && !playHintVisible
                if playing { toggleVideoPlay() }
                await wait(0.5)
                let paused = videoShowing && !videoPlaying && !playHintVisible
                event("disc back=\(back) playing=\(playing) paused=\(paused) passed=\(pinned && advanced && back && playing && paused)")
                NSApp.terminate(nil)
                return
            }
        }
        if env["BLAZE_SEQUENCE"] == "chapter-poster" {
            // Open the menu before ever asking for playback. A chapter choice
            // should be the first and only command needed to start there.
            let playback = NSApp.mainMenu?.items.first { $0.submenu?.title == "Playback" }?.submenu
            let submenu = playback?.item(withTitle: "Chapters")?.submenu
            if let submenu { submenu.delegate?.menuNeedsUpdate?(submenu) }
            let menu = chapterMenuID
            let chapter = env["BLAZE_CHAPTER_INDEX"].flatMap(Int.init) ?? 2
            let index = submenu?.items.firstIndex { $0.tag == chapter && $0.representedObject as? UInt64 == menu }
            let ready = !videoShowing && chapterSessionID == 0 && menu != 0 &&
                activeChapter == -1 && chapters.indices.contains(chapter) && index != nil
            let start = ready ? chapters[chapter].seconds : 0
            if ready, let index { submenu?.performActionForItem(at: index) }
            for _ in 0..<100 {
                if !ready || (videoPlaying && chapterDuration > 0) { break }
                await wait(0.05)
            }
            let elapsed = videoFraction * chapterDuration
            let passed = ready && videoPlaying && !playHintVisible && trackCatalogReady && activeChapter == chapter &&
                chapterSessionID != menu && abs(elapsed - start) < 1
            event("chapter-poster ready=\(ready) target=\(start) elapsed=\(elapsed) passed=\(passed)")
            NSApp.terminate(nil)
            return
        }
        if env["BLAZE_SEQUENCE"] == "chapters" {
            // Let the probe land during a scrub. Release the mouse without
            // leaving the bar, just as a user parking over the timeline would.
            videoBarHoverChanged(true)
            scrubbingChanged(true)
        }
        if !videoShowing {
            if env["BLAZE_DISC_TEST"] == "1" { triggerPlay() }
            else { toggleVideoPlay() }
        }
        for _ in 0..<120 {
            if videoPlaying { break }
            await wait(0.1)
        }
        guard videoPlaying else {
            event("failed")
            NSApp.terminate(nil)
            return
        }
        event("playing")
        if env["BLAZE_SEQUENCE"] == "scrub-controls" {
            // Sample the actual button state on each seek and throughout the
            // wait for new frames, including the tail after mouse-up.
            await wait(0.4)
            for shouldPlay in [true, false] {
                if !shouldPlay {
                    toggleVideoPlay()
                    await wait(0.3)
                }
                var wrong = 0
                var gainErrors = 0
                var held = true
                let initialGain = nativeOutputGain
                var samples = 0
                func sample() {
                    samples += 1
                    if movieShowsPause != shouldPlay { wrong += 1 }
                    if let initialGain, nativeOutputGain != (held ? 0 : initialGain) {
                        gainErrors += 1
                    }
                }
                scrubbingChanged(true)
                var scrub = MovieScrub()
                for i in 0..<24 {
                    let fraction = Double(i < 12 ? i + 2 : 25 - i) / 16
                    if let step = scrub.change(to: fraction, at: CACurrentMediaTime()) {
                        scrubVideo(step)
                    }
                    sample()
                    for _ in 0..<7 {
                        await wait(0.009)
                        sample()
                    }
                }
                scrubVideo(scrub.end(at: 2.0 / 16))
                held = false
                scrubbingChanged(false)
                for _ in 0..<40 {
                    await wait(0.01)
                    sample()
                }
                let before = videoFraction * duration
                await wait(0.3)
                let delta = videoFraction * duration - before
                if let initialGain, !shouldPlay {
                    // A disappearing control can cancel the drag before mouse-up.
                    scrubbingChanged(true)
                    scrubVideo(.press(0.5))
                    releaseVideoBar()
                    if nativeOutputGain != initialGain { gainErrors += 1 }
                }
                let passed = wrong == 0 && gainErrors == 0 && (shouldPlay ? delta > 0.1 : abs(delta) < 0.05)
                if let initialGain { event("native-gain initial=\(initialGain) errors=\(gainErrors)/\(samples)") }
                event("scrub-controls playing=\(shouldPlay) wrong=\(wrong)/\(samples) delta=\(delta) passed=\(passed)")
            }
            NSApp.terminate(nil)
            return
        }
        if env["BLAZE_SEQUENCE"] == "chapters" {
            // Test a movie with at least four chapters starting at zero. Exercise
            // the same command paths as the buttons and the Chapters menu.
            await wait(0.6)
            toggleVideoPlay()
            await wait(0.3)
            let session = chapterSessionID
            let marks = chapters
            // A disc already has its full chapter list before the drag.
            let heldLayout = env["BLAZE_DISC_TEST"] == "1" ? chapterButtons : !chapterButtons
            scrubbingChanged(false)
            let shownOnRelease = chapterButtons
            videoBarHoverChanged(false)
            event("chapter-controls held=\(heldLayout) shown-on-release=\(shownOnRelease)")
            func check(_ row: Int) async -> Bool {
                // During an outstanding seek the thumb reflects the request.
                // Wait for the decoder to display the actual landing as well.
                if env["BLAZE_DISC_TEST"] == "1" { await wait(0.65) }
                for _ in 0..<100 {
                    if !videoPlaying && activeChapter == row &&
                        abs(videoFraction * chapterDuration - marks[row].seconds) < 0.25 {
                        return true
                    }
                    await wait(0.05)
                }
                event("chapter-miss target=\(marks[row].seconds) expected=\(row) observed=\(activeChapter) elapsed=\(videoFraction * duration)")
                return false
            }
            var passed = marks.count >= 4 && activeChapter == 0 && heldLayout && shownOnRelease && !videoPlaying
            if passed {
                menuAction("chapter_next")
                menuAction("chapter_next")
                passed = await check(2)
                menuAction("chapter_prev")
                if !(await check(1)) { passed = false }
                let last = marks.count - 1
                selectChapter(session: session, row: last)
                if !(await check(last)) || canNextChapter { passed = false }
                // Let the player reach a real end, including the final progress
                // callback. The parked frame must keep a working chapter menu.
                seek(max(0, chapterDuration - 1))
                await wait(0.35)
                toggleVideoPlay()
                for _ in 0..<100 {
                    if !videoPlaying && (1 - videoFraction) * chapterDuration < 0.1 { break }
                    await wait(0.05)
                }
                await wait(0.25)
                let parked = !videoPlaying && videoFraction > 0.99
                let retained = chapterSessionID == session && chapters == marks &&
                    chapterButtons && activeChapter == last && !canNextChapter
                event("chapter-end parked=\(parked) retained=\(retained) count=\(chapters.count)")
                if !parked || !retained { passed = false }
                selectChapter(session: session, row: 1)
                if !(await check(1)) { passed = false }
                selectChapter(session: session, row: 0)
                if !(await check(0)) || canPreviousChapter { passed = false }
            }
            event("chapters count=\(chapters.count) passed=\(passed)")
            NSApp.terminate(nil)
            return
        }
        let initialChanges = labDisplayChanges
        let start = CACurrentMediaTime()
        let remaining = { seconds - (CACurrentMediaTime() - start) }
        await wait(2)
        if env["BLAZE_SEQUENCE"] == "display" {
            guard let layer = canvasView?.layer as? MovieLabMetalLayer else {
                event("failed")
                NSApp.terminate(nil)
                return
            }
            // Multiple ambient sensors can report in one AppKit turn. Exercise
            // the actual observers, without changing any display settings.
            for _ in 0..<3 {
                let initial = layer.drawableRequests
                let received = labDisplayChanges
                let before = CACurrentMediaTime()
                for _ in 0..<6 {
                    NotificationCenter.default.post(
                        name: NSApplication.didChangeScreenParametersNotification, object: NSApp)
                }
                let micros = Int((CACurrentMediaTime() - before) * 1_000_000)
                let draws = layer.drawableRequests - initial
                event("display count=\(labDisplayChanges - received) draws=\(draws) us=\(micros)")
                await wait(1)
            }
        } else if env["BLAZE_SEQUENCE"] == "concert" {
            // Land just before the reported trouble spot. No other commands for
            // the rest of this case, so a delayed refill will be visible.
            seek(min(duration * 0.9, 58 * 60 + 30))
        } else if env["BLAZE_SEQUENCE"] == "exercise" {
            event("pause")
            toggleVideoPlay()
            await wait(1)
            event("resume")
            toggleVideoPlay()
            await wait(2)
            seek(duration * 0.52)
            await wait(4)
            if remaining() > 7 {
                for fraction in [0.20, 0.70, 0.13] {
                    seek(duration * fraction)
                    await wait(0.22)
                }
                await wait(4)
            }
            if remaining() > 14 {
                // Opening the menu can start a background catalog probe. Wait
                // for its answer before calling a slow share's menu empty.
                var rows = audioTrackRows()
                for _ in 0..<16 {
                    if !rows.isEmpty { break }
                    await wait(0.25)
                    rows = audioTrackRows()
                }
                event("tracks count=\(rows.count)")
                if let original = rows.first(where: { $0.active }),
                   let other = rows.last(where: { !$0.active }) {
                    for row in [other, original] {
                        event("switch")
                        selectAudioTrack(row.id)
                        await wait(5)
                        let ok = audioTrackRows().first(where: { $0.active })?.id == row.id
                        event("switched ok=\(ok ? 1 : 0)")
                    }
                }
            }
        }
        if remaining() > 0 { await wait(remaining()) }
        event("screen_changes count=\(labDisplayChanges - initialChanges)")
        event("done")
        NSApp.terminate(nil)
    }
}
#endif
