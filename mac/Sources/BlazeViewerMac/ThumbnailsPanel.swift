// The native Thumbnails strip (⇧T, task #83) — the left pane's second tab beside
// Folders: a scrollable vertical strip of neighbor thumbnails with click-to-jump,
// auto-follow (manual scroll detaches; the next nav re-engages, generation-fenced
// so our own scroll animation is never mistaken for the user's), fixed uniform
// cells (image fit-within a 3:2 box + a middle-truncated filename), type badges,
// session rotation at draw, and a broken-image glyph for failed items. Pixels
// come from the core's RAM-only thumb store over per-cell pull-once FFI.

import SwiftUI

/// The shared left-pane tab bar (Folders | Thumbnails) — the Inspector's
/// segmented-control header, two segments, used by BOTH left-pane tabs so the
/// pane reads as one panel with two facets.
struct LeftPaneTabBar: View {
    let model: CoreModel
    /// The selected segment is supplied by the HOSTING panel (0 = Folders in
    /// FolderTreePanelView, 1 = Thumbnails in ThumbnailsPanelView): the mount
    /// condition already encodes which tab is showing, so the highlight can
    /// never go stale against the visible content (the ⇧F-switch bug class).
    let selected: Int
    let width: CGFloat
    let closeHelp: String
    let onClose: () -> Void

    /// Two segments fit icon+label down to ~233pt (the Inspector's 300 is for
    /// three). Below that, rather than let "Folders"/"Thumbnails" truncate to
    /// "Thumb…", we drop the words entirely and keep just the SF Symbol — so the
    /// pane shrinks all the way to its 120pt floor staying legible. 225 left the
    /// glyphs kissing the pill edges (owner screenshot); +8pt is the breathing
    /// room, and it doubles as the word-shed point.
    private var iconOnlyTabs: Bool { width < (model.bookHasContents ? 330 : 233) }
    private let segMargin: CGFloat = 6
    private let trackPad: CGFloat = 2
    private var segTrackHeight: CGFloat { PanelMetrics.headerHeight - 2 * segMargin }
    private var segRadius: CGFloat { PanelMetrics.cornerRadius - segMargin }
    private var pillRadius: CGFloat { segRadius - trackPad }

    var body: some View {
        HStack(spacing: 10) {
            HStack(spacing: 2) {
                if model.treeIsLibrary {
                    tab(0, "Albums", "rectangle.stack")
                } else {
                    tab(0, "Folders", "folder")
                }
                tab(1, "Thumbnails", "photo.on.rectangle")
                // Only for a book that has any.
                if model.bookHasContents { tab(2, "Contents", "list.bullet") }
            }
            .frame(height: segTrackHeight - 2 * trackPad)
            .padding(trackPad)
            .background(.quaternary, in: RoundedRectangle(cornerRadius: segRadius))
            PanelCloseButton(action: onClose)
        }
        .padding(.leading, segMargin)
        .padding(.trailing, PanelMetrics.closeInset)
        .frame(height: PanelMetrics.headerHeight)
        .help(closeHelp)
    }

    private func tab(_ index: Int, _ label: String, _ icon: String) -> some View {
        let selected = self.selected == index
        // Three signs alone say too little: the one that's open keeps its word.
        let named = !iconOnlyTabs || (selected && model.bookHasContents && width >= 190)
        return Button(action: { model.showLeftTab(index) }) {
            HStack(spacing: 4) {
                // The icon is always present; below 233pt the word drops so it
                // never truncates, leaving the SF Symbol alone.
                Image(systemName: icon)
                if named {
                    Text(label).lineLimit(1).fixedSize()
                }
            }
            .font(.callout)
            .foregroundStyle(selected ? Color.white : Color.panelSecondary)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background {
                if selected {
                    RoundedRectangle(cornerRadius: pillRadius).fill(Color.accentColor)
                }
            }
            .contentShape(RoundedRectangle(cornerRadius: pillRadius))
        }
        .buttonStyle(.plain)
        // Keep the name reachable when the word is gone: VoiceOver reads it, and
        // hovering the bare glyph shows it as a tooltip.
        .accessibilityLabel(label)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .help(named ? "" : label)
    }
}

/// The floating Thumbnails card: tab bar over a virtualized fixed-cell strip.
struct ThumbnailsPanelView: View {
    let model: CoreModel
    let maxHeight: CGFloat
    let maxWidth: CGFloat

    /// Cells the LazyVStack currently has realized (≈ visible + SwiftUI's own
    /// render-ahead) — the demand viewport reported to the core, debounced.
    @State private var realized = Set<Int>()
    @State private var reportTask: Task<Void, Never>? = nil
    /// The generation of our own in-flight follow-scroll animation, so observed
    /// scroll movement during it is not treated as the user grabbing the list.
    @State private var animatingGen: UInt64 = 0
    /// The cell our last follow scroll centered — the smooth-vs-snap distance rule.
    @State private var lastCentered = -1

    /// The breadcrumb strip's height (task #129): a path-bar row + its divider. Folded into the
    /// chrome height only when a folder path is present (an fs deck), so the grid row math stays
    /// exact whether the bar shows or not.
    private let breadcrumbHeight: CGFloat = 33
    private var showBreadcrumb: Bool { !model.breadcrumbPath.isEmpty }
    private var chromeHeight: CGFloat {
        PanelMetrics.headerHeight + 2 + (showBreadcrumb ? breadcrumbHeight : 0)
            + StripFilterBar.height + 1 + (model.selectedCount > 0 ? (lowWindow ? 48 : model.selectedElsewhere.isEmpty ? 80 : 98) : 0)
    }
    /// Little height to spare: the foot gives some of its own to the thumbnails.
    private var lowWindow: Bool { maxHeight < 430 }
    /// Scroll bars that are always there (a mouse, or the system setting) take room of their own.
    private var scrollBar: CGFloat {
        guard NSScroller.preferredScrollerStyle == .legacy else { return 0 }
        return NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy)
    }
    /// Strip side inset + the cell's own inner padding around the photo
    /// (owner polish #1: ONE cell background, photo breathing room inside it).
    private let stripPad: CGFloat = 8
    private let cellInnerPad: CGFloat = 7
    /// The label band's own gaps run TIGHTER than the image margin (4 vs 7):
    /// the caption's internal leading adds ~3pt of visual air, so equal
    /// constants read as a bottom-heavy cell (owner note, 2026-07-12).
    private let labelGap: CGFloat = 4
    private let labelHeight: CGFloat = 15
    private let cellGap: CGFloat = 6
    private var paneWidth: CGFloat { min(model.treeWidth, maxWidth) }
    private var cellWidth: CGFloat { max(80, paneWidth - 2 * stripPad - scrollBar) }
    private var boxWidth: CGFloat { cellWidth - 2 * cellInnerPad }
    /// Fixed ~3:2 landscape box (the camera-library common case); portraits and
    /// panoramas letterbox inside it — cells NEVER vary, so rotation can't
    /// reflow the strip and scroll↔index stays O(1).
    private var boxHeight: CGFloat { (boxWidth * 2 / 3).rounded() }
    private var cellHeight: CGFloat {
        // Photo box + its top margin + the label band with its two tighter gaps.
        boxHeight + cellInnerPad + labelHeight + 2 * labelGap
    }
    private var rowHeight: CGFloat { cellHeight + cellGap }
    private var visibleRows: Int { max(1, Int((maxHeight - chromeHeight) / rowHeight)) }

    var body: some View {
        VStack(spacing: 0) {
            LeftPaneTabBar(
                model: model, selected: 1, width: paneWidth,
                closeHelp: "Close (⇧T)"
            ) { model.closeThumbs() }
            PanelDivider()

            // The folder path bar (task #129): where the current photo lives + one-click up the
            // tree. Works inside archives and PDFs too. An empty path hides the bar.
            if showBreadcrumb {
                FolderBreadcrumbView(model: model, width: paneWidth)
                PanelDivider()
            }

            StripFilterBar(model: model)
            PanelDivider()

            if model.selectedOnly && model.selectedInPanel == 0 {
                NothingSelectedView(model: model)
            } else {
                ScrollViewReader { proxy in
                    scrollBody
                        .onChange(of: model.thumbScrollSeq, initial: true) { _, _ in
                            followScroll(proxy)
                        }
                }
            }

            if model.selectedCount > 0 {
                PanelDivider()
                SelectionFoot(model: model, oneLine: lowWindow)
            }
        }
        // The strip takes what the rest leaves over.
        .frame(width: paneWidth, height: maxHeight)
        .panelBackground(opacity: model.panelOpacity)
        .overlay(alignment: .trailing) {
            // The SHARED left-pane width (both tabs, one knob — the Inspector
            // idiom); 120pt floor for both, where the tabs go icon-only and long
            // folder names truncate.
            ResizeHandle(
                model: model,
                width: Binding(get: { model.treeWidth }, set: { model.treeWidth = $0 }),
                minWidth: 120, maxWidth: maxWidth, sign: 1)
        }
        .arrowCursorOnHover()
    }

    private var scrollBody: some View {
        let scroll = ScrollView {
            LazyVStack(spacing: cellGap) {
                // A cell goes by its photo in both views, so it stays itself when others leave.
                if let items = model.thumbItems {
                    ForEach(items, id: \.self) { cell($0) }
                } else {
                    ForEach(0..<max(model.thumbCount, 0), id: \.self) { cell($0) }
                }
            }
            .padding(.vertical, 4)
        }
        .frame(minHeight: 60, maxHeight: .infinity)
        // User-scroll detection (macOS 15+): scroll movement while our own
        // follow animation is NOT in flight is the user grabbing the list →
        // detach auto-follow. On macOS 14 the strip simply always follows.
        if #available(macOS 15.0, *) {
            return AnyView(
                scroll.onScrollGeometryChange(for: CGFloat.self, of: { $0.contentOffset.y }) {
                    old, new in
                    if old != new && animatingGen == 0 {
                        model.thumbsUserScrolled()
                    }
                })
        }
        return AnyView(scroll)
    }

    private func cell(_ i: Int) -> some View {
        // Read here so that every cell on screen follows the selection.
        let _ = model.selectionChanges
        return ThumbCell(
            model: model,
            index: i,
            boxWidth: boxWidth,
            boxHeight: boxHeight,
            innerPad: cellInnerPad,
            labelGap: labelGap,
            labelHeight: labelHeight,
            isCurrent: i == model.thumbCurrent,
            isSelected: model.isSelected(i),
            dirty: model.thumbDirty
        )
        .id(i)
        .frame(height: cellHeight)
        .onAppear {
            realized.insert(i)
            scheduleViewportReport()
        }
        .onDisappear {
            realized.remove(i)
            scheduleViewportReport()
        }
    }

    /// Report the realized-cell span (visible + SwiftUI's render-ahead) as the
    /// demand viewport, debounced so a fling doesn't spam FFI per cell.
    private func scheduleViewportReport() {
        reportTask?.cancel()
        reportTask = Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(120))
            guard !Task.isCancelled,
                let lo = realized.min().flatMap(model.stripCell),
                let hi = realized.max().flatMap(model.stripCell)
            else { return }
            let over = visibleRows * 2
            model.thumbsSetViewport(lo, hi, max(0, lo - over), hi + over)
        }
    }

    /// Land a pending follow-scroll: smooth for short moves (≤ ~2 viewports),
    /// hard snap beyond (long jumps, wraps — animating through thousands of
    /// cells would be absurd). Reports the generation back when it lands so
    /// the core knows our animation ended (and stale ones are ignored).
    private func followScroll(_ proxy: ScrollViewProxy) {
        let item = model.thumbScrollItem
        let gen = model.thumbScrollGen
        guard item >= 0, gen != 0, gen != animatingGen else { return }
        animatingGen = gen
        let cell = model.stripCell(item) ?? item
        let near = lastCentered >= 0 && abs(cell - lastCentered) <= visibleRows * 2
        lastCentered = cell
        if near {
            withAnimation(.easeOut(duration: 0.14)) {
                proxy.scrollTo(item, anchor: .center)
            } completion: {
                model.thumbsScrollDone(gen)
                if animatingGen == gen { animatingGen = 0 }
            }
        } else {
            proxy.scrollTo(item, anchor: .center)
            model.thumbsScrollDone(gen)
            if animatingGen == gen { animatingGen = 0 }
        }
    }
}

/// One fixed-size strip cell: the thumb fit-within a letterbox box, a type
/// badge, the session rotation, the current-item highlight, a hover affordance,
/// and the middle-truncated filename. `dirty` is observed so a landing thumb
/// re-renders the cell (the image pull itself is cached per generation).
struct ThumbCell: View {
    let model: CoreModel
    let index: Int
    let boxWidth: CGFloat
    let boxHeight: CGFloat
    let innerPad: CGFloat
    let labelGap: CGFloat
    let labelHeight: CGFloat
    let isCurrent: Bool
    let isSelected: Bool
    let dirty: UInt64

    @State private var hovered = false

    var body: some View {
        VStack(spacing: labelGap) {
            ZStack {
                cellImage
                badge
            }
            .frame(width: boxWidth, height: boxHeight)
            .clipShape(RoundedRectangle(cornerRadius: 5))

            // An exact-height, centered label band: the gap above the label
            // (the VStack spacing) and below it (the cell padding) both equal
            // the top-of-cell gap, so the filename sits visually centered.
            label
                .font(.caption)
                .lineLimit(1)
                .truncationMode(.middle)
                .foregroundStyle(isCurrent ? Color.primary : Color.panelSecondary)
                .frame(width: boxWidth, height: labelHeight)
        }
        .padding(.top, innerPad)
        .padding(.horizontal, innerPad)
        .padding(.bottom, labelGap)
        // ONE background for the whole cell (owner polish #1): a subtle
        // translucent card with a hairline border; the current item tints the
        // same card accent instead of stacking a second box.
        .background(
            RoundedRectangle(cornerRadius: 8)
                .fill(
                    isCurrent
                        ? AnyShapeStyle(Color.accentColor.opacity(0.24))
                        : hovered
                            ? AnyShapeStyle(Color.primary.opacity(0.09))
                            : AnyShapeStyle(.quaternary.opacity(0.45)))
        )
        .overlay(
            RoundedRectangle(cornerRadius: 8)
                .strokeBorder(
                    isCurrent ? Color.accentColor.opacity(0.8) : Color.primary.opacity(0.08),
                    lineWidth: isCurrent ? 1.5 : 1)
        )
        .contentShape(Rectangle())
        .onTapGesture { model.thumbClick(index) }
        // For a screen reader the picture and its name are one button that shows the photo, as a click does. They were an image without a name and
        // a text beside it, and nothing to press (task #427). The check stays a button of its own, beside it.
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Self.said(model.thumbName(index), inViewer: isCurrent))
        .accessibilityValue(isSelected ? "Checked" : "")
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { model.thumbClick(index) }
        .overlay(alignment: .topTrailing) {
            // Inside the picture's corner, and smaller in a narrow panel.
            SelectButton(
                model: model, item: index, on: isSelected,
                size: min(26, max(18, boxWidth * 0.11)), near: hovered)
        }
        .onHover { hovered = $0 }
        .help(model.thumbName(index))
    }

    /// What a screen reader says for it, in the words of Browse's rows and tiles.
    static func said(_ name: String, inViewer: Bool) -> String { inViewer ? "\(name), in the viewer" : name }

    /// A name can lose its middle. A date in a narrow panel loses its time.
    @ViewBuilder
    private var label: some View {
        let day = model.thumbDay(index)
        if day.isEmpty {
            Text(model.thumbName(index))
        } else {
            ViewThatFits(in: .horizontal) {
                Text(model.thumbName(index))
                Text(day)
            }
        }
    }

    @ViewBuilder
    private var cellImage: some View {
        // `dirty` participates so a freshly landed thumb invalidates this view.
        let _ = dirty
        // An archive door has no thumbnail to decode — its frame is a 1×1 transparent
        // sentinel (task #105), so the pixel path below would draw an empty cell. Draw the
        // same artwork the door card uses, from the one image cached for the process. The
        // archive itself is never touched: the strip has no more right to decompress one
        // than the prefetch ring does.
        if model.thumbArchive(index), let art = model.doorArtwork() {
            Image(nsImage: art)
                .resizable()
                .interpolation(.high)
                .aspectRatio(contentMode: .fit)
                .frame(width: boxWidth, height: boxHeight)
        } else if model.thumbText(index) {
            Image(nsImage: BrowseIcon.of(name: model.thumbName(index)))
                .resizable()
                .aspectRatio(contentMode: .fit)
                .frame(width: boxWidth, height: boxHeight)
        } else if let image = model.thumbImage(index) {
            let quarter = model.thumbRotation(index)
            Image(nsImage: image)
                .resizable()
                .interpolation(.high)
                .aspectRatio(contentMode: .fit)
                // Session rotation at draw: swap the fitting box for odd quarter
                // turns so the rotated image still letterboxes inside the cell.
                .frame(
                    width: quarter % 2 == 1 ? boxHeight : boxWidth,
                    height: quarter % 2 == 1 ? boxWidth : boxHeight
                )
                .rotationEffect(.degrees(Double(quarter) * 90))
                .frame(width: boxWidth, height: boxHeight)
        } else if model.thumbAway(index) {
            Image(systemName: "icloud")
                .font(.title2)
                .foregroundStyle(Color.panelSecondary)
                .accessibilityLabel("Only in the cloud")
                .help("Only in the cloud. Its picture comes when you look at it")
        } else if model.thumbFailed(index) {
            Image(systemName: "photo.badge.exclamationmark")
                .font(.title2)
                .foregroundStyle(Color.panelSecondary)
        } else {
            Image(systemName: "photo")
                .font(.title3)
                .foregroundStyle(.quaternary)
        }
    }

    @ViewBuilder
    private var badge: some View {
        let burst = model.thumbBurst(index)
        let kind = model.thumbBadge(index)
        if burst > 0 {
            // Deleting it takes all of them, so the number is there too (the owner's choice).
            HStack(spacing: 3) {
                Image(systemName: FolderTreePanelView.mediaIcons[10])
                Text("\(burst)").monospacedDigit()
            }
            .font(.caption2.weight(.medium))
            .foregroundStyle(.white)
            .padding(.horizontal, 6)
            .padding(.vertical, 4)
            .background(.black.opacity(0.5), in: Capsule())
            .padding(4)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomLeading)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Burst of \(burst)")
        } else if kind != 0 {
            VStack {
                Spacer()
                HStack {
                    Image(systemName: badgeIcon(kind))
                        .font(.caption2)
                        .foregroundStyle(.white)
                        .padding(4)
                        .background(.black.opacity(0.45), in: Circle())
                        .padding(4)
                    Spacer()
                }
            }
        }
    }

    private func badgeIcon(_ kind: Int) -> String {
        switch kind {
        case 1: return "play.fill"
        case 2: return "livephoto"
        case 4: return InfoLineView.audioMark
        default: return InfoLineView.animationMark
        }
    }
}
