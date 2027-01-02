// The native Inspector panel (task #54, ADR-023) — the single tabbed content panel that
// replaces the HUD's separate Info / Text / Describe overlays: Details (full EXIF), Text
// (recognized text + QR), Describe (the AI description, rendered as Markdown). The core
// owns the state machine (which tab, when to scan) and the semantic rows; this view
// renders the active tab's rows (flattened over FFI as typed `(kind, a, b)` rows). The
// tab bar doubles as the header (no redundant "Inspector" title) with an inline ✕; tab
// switches and ✕ route back to the core, which re-signals `PanelsChanged` — including when
// an async OCR / describe result lands.

import BlazeMacFfi
import SwiftUI

/// Measures the content's natural height so the panel fits its content up to the window's
/// available height, then scrolls.
private struct InspectorContentHeight: PreferenceKey {
    static var defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = max(value, nextValue())
    }
}

/// One flattened Inspector row. `kind`: 0 header (bold span — filename / section title),
/// 1 label/value pair (metadata), 2 body paragraph (OCR text, or Describe prose rendered
/// as Markdown), 3 status (muted — "Reading text…", "Press D to describe", errors),
/// 4 sub-header (regular-weight span tucked directly under its header — the folder path
/// under the filename). `a` = header/body/status text or the pair label; `b` = the pair
/// value (empty otherwise).
struct InspectorRow: Identifiable {
    let id: Int
    let kind: Int
    let a: String
    let b: String
    /// Inline actions rendered as buttons on a heading (task #137): a generation Section's
    /// Copy prompt / Copy JSON|parameters. Empty for every other row.
    var actions: [InspectorRowAction] = []
}

/// One inline action button on an Inspector heading (task #137): a display label and the stable
/// Action id it dispatches through `CoreModel.panelAction`.
struct InspectorRowAction: Identifiable {
    let id: String // the Action id, e.g. "copy_gen_prompt" — unique within a heading
    let label: String
}

/// The core's numbers for the tools beside the picture (task #351). They're the Inspector's tabs as well.
enum InspectorTool {
    static let details = 0
    static let text = 1
    static let describe = 2
    static let transcript = 3
}

/// The floating Inspector card: a custom icon+text tab bar (Details / Text / Describe)
/// with an inline ✕, over the active tab's scrollable rows. Top-right anchored (parallel
/// to the folder tree, no layout shift on tab switch); content is selectable.
struct InspectorPanelView: View {
    let model: CoreModel
    /// The available height the overlay grants (window height minus insets). The panel
    /// grows to fit its content up to this, then scrolls.
    let maxHeight: CGFloat
    /// The widest the panel may be dragged (the window minus a margin).
    let maxWidth: CGFloat

    /// How high the open tab's rows are. Kept here, so it outlasts a look at the Transcript.
    @State private var contentHeight: CGFloat = 0
    /// The copy button briefly swaps to a checkmark to confirm the copy landed.
    @State private var copied = false

    /// Tab bar + groove — subtracted from `maxHeight` for the scroll budget.
    private let chromeHeight = PanelMetrics.headerHeight + 2  // header + groove

    /// Below this width the segmented control's icon + label pair overflows (the
    /// "Describe" segment is the tightest), so drop the icons and keep the labels —
    /// the words carry the meaning; the glyphs are only reinforcement. Lets the panel
    /// shrink to the 260pt floor cleanly. (Threshold sits just above the ~294pt where
    /// icon+label starts to clip.)
    private var compactTabs: Bool {
        // Four need the room of their icons for their words (task #293).
        min(model.inspectorWidth, maxWidth) < (model.tabsInBar.count > 3 ? 440 : 300)
    }

    /// Narrower still, four words don't fit either: icons, and the open tab says its name.
    private var iconTabs: Bool {
        model.tabsInBar.count > 3 && min(model.inspectorWidth, maxWidth) < 325
    }

    /// The segmented control is inset from the header's top, bottom, and leading edges by one
    /// `segMargin` (a symmetric inset), with a corner radius concentric with the panel corner
    /// (`cornerRadius − segMargin`). Because the header is `2·cornerRadius` tall, that works out
    /// to a capsule track (height = 2·radius); the selected pill nests one more step in, by the
    /// track's inner padding, so it's concentric with the track.
    private let segMargin: CGFloat = 6
    private let trackPad: CGFloat = 2
    private var segTrackHeight: CGFloat { PanelMetrics.headerHeight - 2 * segMargin }
    private var segRadius: CGFloat { PanelMetrics.cornerRadius - segMargin }
    private var pillRadius: CGFloat { segRadius - trackPad }

    var body: some View {
        VStack(spacing: 0) {
            // The tab bar is the header: three facets + an inline ✕ dismiss.
            HStack(spacing: 10) {
                // A segmented control: equal-width segments in a subtle track, the
                // selected one filled solid-accent with white text (the idiomatic macOS
                // selected-segment look — high contrast, and the fill can't wash out).
                HStack(spacing: 2) {
                    ForEach(model.tabsInBar, id: \.self) { which in
                        switch which {
                        case 0: tab(0, "Details", "info.circle")
                        case 1: tab(1, "Text", "text.viewfinder")
                        case 2: tab(2, "Describe", "sparkles")
                        default: tab(3, "Transcript", "text.bubble")
                        }
                    }
                }
                // Force the track to `segTrackHeight` (tabs + inner padding), so the vertical
                // margin equals `segMargin` — matching the leading inset below.
                .frame(height: segTrackHeight - 2 * trackPad)
                .padding(trackPad)
                .background(.quaternary, in: RoundedRectangle(cornerRadius: segRadius))
                // Copy the whole active tab (details / text / description) — one consistent
                // action across all three, so you never have to hand-select the text. It
                // swaps to a checkmark for ~1s so you can see the copy landed (a clearer,
                // in-place confirmation than the HUD toast).
                if !model.toolsToShowAlongside.isEmpty {
                    ShowAlongsideMenu(model: model)
                }
                Button(action: { copyTab() }) {
                    Image(systemName: copied ? "checkmark" : "doc.on.doc")
                        .foregroundStyle(copied ? Color.green : Color.panelSecondary)
                        .imageScale(.medium)
                        .contentTransition(.symbolEffect(.replace))
                }
                .buttonStyle(.plain)
                .help(model.inspectorCopyLabel)
                .disabled(copied)
                PanelCloseButton(action: { model.closeInspector() })
            }
            // Same header geometry as the other panels: forced to the shared header height (so
            // the ✕ stays vertically concentric, matching Folders / Help). The leading inset is
            // `segMargin` so the segmented control's top/bottom/left margins are uniform; the ✕
            // keeps its own concentric trailing inset.
            .padding(.leading, segMargin)
            .padding(.trailing, PanelMetrics.closeInset)
            .frame(height: PanelMetrics.headerHeight)

            PanelDivider()

            // With a tool alongside, the two share the room (task #351, a trial).
            let beside = model.alongsideShown
            let all = maxHeight - chromeHeight
            let room = beside == nil ? all : (all - ToolAlongsideView.chrome) / 2
            if model.inspectorTab == InspectorTool.transcript {
                TranscriptView(model: model, height: max(140, room))
            } else {
                ToolRowsView(
                    model: model, tool: model.inspectorTab, maxHeight: room,
                    contentHeight: $contentHeight)
            }
            if let beside {
                ToolAlongsideView(model: model, tool: beside, height: max(140, room))
            }
        }
        .frame(width: min(model.inspectorWidth, maxWidth))
        .panelBackground(opacity: model.panelOpacity)
        // Drag the leading edge to resize (260pt floor — the text-only tab labels
        // still fit there).
        .overlay(alignment: .leading) {
            ResizeHandle(
                model: model,
                width: Binding(
                    get: { model.inspectorWidth }, set: { model.inspectorWidth = $0 }),
                minWidth: 260, maxWidth: maxWidth, sign: -1)
        }
        .arrowCursorOnHover()
    }

    /// One segment: icon + label, equal-width. Selected → solid-accent fill + white text
    /// (idiomatic, high contrast); unselected → the dim panel-secondary. Constant weight,
    /// so the segment never resizes when it becomes active. Narrow panels drop the icon
    /// (see `compactTabs`) and keep the label.
    private func tab(_ index: Int, _ label: String, _ icon: String) -> some View {
        let selected = model.inspectorTab == index
        return Button(action: { model.showInspectorTab(index) }) {
            HStack(spacing: 4) {
                if !compactTabs || iconTabs {
                    Image(systemName: icon)
                }
                if !iconTabs || selected {
                    Text(label).lineLimit(1).fixedSize()
                }
            }
            .font(.callout)
            .foregroundStyle(selected ? Color.white : Color.panelSecondary)
            // Fill the track (its fixed height sizes the segments now), so the selected pill
            // fills it; the pill radius is concentric with the track.
            .padding(.horizontal, model.tabsInBar.count > 3 ? 7 : 0)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background {
                if selected {
                    RoundedRectangle(cornerRadius: pillRadius).fill(Color.accentColor)
                }
            }
            .contentShape(RoundedRectangle(cornerRadius: pillRadius))
        }
        .buttonStyle(.plain)
        .help(iconTabs ? label : "")
        .accessibilityLabel(label)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .modifier(ShowAlongsideOnTab(model: model, tool: index))
    }

    /// Copy the active tab, then briefly flip the button to a checkmark as confirmation.
    private func copyTab() {
        model.copyInspectorTab()
        withAnimation(.easeInOut(duration: 0.12)) { copied = true }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.55) {
            withAnimation(.easeInOut(duration: 0.15)) { copied = false }
        }
    }
}

/// One tool's rows, scrolling: Details, Text or Describe (task #351). It's the Inspector's open tab, and it can
/// stand by itself. The rows, their buttons and a chapter's time are this tool's own.
struct ToolRowsView: View {
    let model: CoreModel
    /// The core's number for the tool (`InspectorTool`).
    let tool: Int
    /// As high as its content up to this, then it scrolls.
    let maxHeight: CGFloat
    @Binding var contentHeight: CGFloat

    private var rows: [InspectorRow] {
        model.toolRows.indices.contains(tool) ? model.toolRows[tool] : []
    }

    private var scrollHeight: CGFloat {
        let available = max(140, maxHeight)
        let content = contentHeight > 0 ? contentHeight : available
        return min(content, available)
    }

    var body: some View {
            ScrollView {
                VStack(alignment: .leading, spacing: 8) {
                    if let guide = model.contextGuide,
                       tool == InspectorTool.details || (guide == .pdf && tool == InspectorTool.text) {
                        guide.link
                            .font(.callout)
                    } else if tool == InspectorTool.text || tool == InspectorTool.describe {
                        Link("Text and Describe guide ↗", destination: Documentation.text)
                            .font(.callout)
                    }
                    if tool == InspectorTool.text, let text = model.pdfText.documentText {
                        HStack(alignment: .firstTextBaseline) {
                            DisclosureGroup("PDF text") {
                                Text(verbatim: text)
                                    .font(.callout).fontWeight(.regular)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .font(.headline)
                            Spacer(minLength: 4)
                            Button { model.copyPDFText(text) } label: {
                                Image(systemName: "doc.on.doc")
                            }
                            .buttonStyle(.plain)
                            .help("Copy PDF page text")
                            .accessibilityLabel("Copy PDF page text")
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        Text("Drag over text on the page to select it. Option-drag to pan.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        Text("Image text and QR codes").font(.headline).padding(.top, 4)
                    }
                    if rows.isEmpty {
                        Text("Nothing to show")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    } else {
                        ForEach(rows) { row in
                            rowView(row)
                        }
                    }
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 14)
                .frame(maxWidth: .infinity, alignment: .leading)
                // Enable selection at the container, not per row — so a drag selects across
                // rows (the whole readout) instead of one value at a time. The ⧉ button is the
                // one-click "copy everything" path; this is for grabbing a piece by hand.
                .textSelection(.enabled)
                .background(
                    GeometryReader { g in
                        Color.clear.preference(
                            key: InspectorContentHeight.self, value: g.size.height)
                    }
                )
            }
            .frame(height: scrollHeight)
            .onPreferenceChange(InspectorContentHeight.self) { contentHeight = $0 }
    }

    @ViewBuilder
    private func rowView(_ row: InspectorRow) -> some View {
        switch row.kind {
        case 0, 8:
            // A bold heading (the filename, or a Details section title). On the Describe tab
            // the heading is the always-present "Description" title, so it carries the Ask
            // button — a stable spot (the tab bar resized as the button showed/hid per tab).
            // A Details Section can carry its own inline buttons (the generation block's Copy
            // prompt / Copy JSON|parameters, task #137) — rendered the same way, right-aligned.
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(row.a)
                    .font(.headline)
                if row.kind == 8 {
                    // The summary of a text. Ask is about pictures.
                    Spacer(minLength: 0)
                } else if tool == InspectorTool.describe {
                    Spacer(minLength: 8)
                    Button(action: { model.panelAction("ask_image") }) {
                        Label("Ask", systemImage: "questionmark.bubble")
                            .font(.callout)
                            .foregroundStyle(Color.accentColor)
                    }
                    .buttonStyle(.plain)
                    .help("Ask a question about this image")
                } else if !row.actions.isEmpty {
                    Spacer(minLength: 8)
                    ForEach(row.actions) { action in
                        Button(action: { model.panelAction(action.id) }) {
                            Text(action.label)
                                .font(.callout)
                                .foregroundStyle(Color.accentColor)
                        }
                        .buttonStyle(.plain)
                        .help(action.label)
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.top, 4)
        case 4:
            // A sub-header (the folder path) in regular weight, pulled tight under the
            // filename header — the negative top padding cancels the VStack's row gap so
            // it reads as one stacked "name / path" pair.
            Text(row.a)
                .font(.callout)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.top, -8)
        case 1:
            // A label / value metadata pair — label in a fixed leading column.
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text(row.a)
                    .font(.callout)
                    .foregroundStyle(Color.panelSecondary)
                    .frame(width: 116, alignment: .leading)
                Text(row.b)
                    .font(.callout)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        case 7:
            // A chapter. Its time takes one there.
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                ChapterTime(time: row.a, title: row.b) { model.goToChapter(tool: tool, row: row.id) }
                    .frame(width: 116, alignment: .leading)
                Text(row.b)
                    .font(.callout)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        case 9:
            // What the tool can do for this picture or text, with its key: "Describe", and a D. Words alone said it once, and nobody could begin
            // it with the mouse there (the owner, 2027-01-01).
            if let action = row.actions.first {
                Button(action: { model.panelAction(action.id) }) {
                    HStack(spacing: 8) {
                        Label(row.a, systemImage: tool == InspectorTool.text ? "text.viewfinder" : "sparkles")
                        if !row.b.isEmpty { Keycap(text: row.b) }
                    }
                }
                .controlSize(.large)
                .accessibilityLabel(row.a)
                .textSelection(.disabled)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        case 3:
            // A muted status line (scanning / idle / error).
            Text(OnDeviceReadiness.linked(row.a))
                .font(.callout)
                .foregroundStyle(Color.panelSecondary)
                .frame(maxWidth: .infinity, alignment: .leading)
        case 6:
            // A status line for something that's going on and ends by itself (Apple's model, on its way).
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                ProgressView().controlSize(.small)
                    .alignmentGuide(.firstTextBaseline) { $0[.bottom] - 3 }
                Text(OnDeviceReadiness.linked(row.a))
                    .font(.callout)
                    .foregroundStyle(Color.panelSecondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        case 5:
            // An italic muted note (task #137): a label and an italic explanation of why a
            // value is what it is ("assembled by X"), styled so it can't read as the value.
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text(row.a)
                    .font(.callout)
                    .foregroundStyle(Color.panelSecondary)
                    .frame(width: 116, alignment: .leading)
                Text(row.b)
                    .font(.callout)
                    .italic()
                    .foregroundStyle(Color.panelSecondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        default:
            // A body paragraph. Describe = AI text → block-level Markdown (headings, lists,
            // emphasis); Text/OCR stays literal.
            if tool == InspectorTool.describe {
                MarkdownBlocksView(text: row.a)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                Text(WebLinks.linked(row.a))
                    .font(.callout)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }
}

/// Words with their web addresses as links, which a click opens in the browser.
enum WebLinks {
    static func linked(_ words: String) -> AttributedString {
        let found = web_links(words)
        guard found.len() > 0 else { return AttributedString(words) }
        let text = NSMutableAttributedString(string: words)
        for link in found {
            let parts = link.as_str().toString().split(separator: " ", maxSplits: 2).map(String.init)
            guard parts.count == 3, let from = Int(parts[0]), let length = Int(parts[1]), from + length <= text.length else { continue }
            guard let to = URL(string: parts[2]) else { continue }
            text.addAttribute(.link, value: to, range: NSRange(location: from, length: length))
        }
        return (try? AttributedString(text, including: \.foundation)) ?? AttributedString(words)
    }
}

/// The time of a chapter in Details, which looks and works like a link.
private struct ChapterTime: View {
    let time: String
    let title: String
    let go: () -> Void
    @State private var hovered = false

    var body: some View {
        Button(action: go) {
            Text(time)
                .font(.callout.monospacedDigit())
                .foregroundStyle(Color.accentColor)
                .underline(hovered)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onContinuousHover { phase in
            switch phase {
            case .active:
                hovered = true
                NSCursor.pointingHand.set()
            case .ended:
                hovered = false
                NSCursor.arrow.set()
            }
        }
        .help("Go to \(title)")
        .accessibilityLabel("Go to \(title), \(time)")
    }
}
