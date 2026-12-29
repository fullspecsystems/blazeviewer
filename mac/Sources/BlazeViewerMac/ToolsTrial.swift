// Two tools at once (task #351): the Inspector's open tab, and one more tool below it in the same card.
//
// **A trial behind a switch** (`CoreModel.toolsTrial`), off for everybody. It's the plan's proof that each tool has
// rows, buttons, chapters and a transcript of its own (`.taskmaster/docs/panel-architecture-plan.md`). How tools are
// separated, moved and put back for good is the owner's to decide: this is the plainest way to see two of them.

import SwiftUI

/// Which tools are on screen: the Inspector's open tab, and maybe one more alongside. Worked out from what the core
/// says about the Inspector and what somebody asked for, with nothing else, so it can be tested by itself.
struct ToolsLayout: Equatable {
    /// Whether the trial is on at all.
    var trial: Bool
    /// The Inspector is on screen.
    var visible: Bool
    /// Its open tab, and the tabs that the file on screen has.
    var tab: Int
    var tabs: [Int]
    /// The tool that somebody asked to see alongside.
    var asked: Int?

    /// The tool that's alongside the tabs right now: somebody asked for it, and the file on screen has such a
    /// thing. For a file that hasn't, it waits. The open tab is never alongside itself.
    var alongside: Int? {
        guard trial, visible, let asked, asked != tab, tabs.contains(asked) else { return nil }
        return asked
    }

    /// The tabs in the Inspector's bar: the file's tools without the one that's alongside.
    var tabsInBar: [Int] {
        guard let alongside else { return tabs }
        return tabs.filter { $0 != alongside }
    }

    /// What the header's button offers: the other tools, while none is alongside.
    var offered: [Int] {
        guard trial, visible, alongside == nil else { return [] }
        return tabs.filter { $0 != tab }
    }

    func shows(_ tool: Int) -> Bool {
        visible && (tab == tool || alongside == tool)
    }

    /// For the core: the tools on screen as bits, when it's more than the one tab. 0: the Inspector as ever.
    var bits: UInt8 {
        guard let alongside, (0..<8).contains(tab), (0..<8).contains(alongside) else { return 0 }
        return UInt8(1) << UInt8(tab) | UInt8(1) << UInt8(alongside)
    }
}

extension InspectorTool {
    /// A tool's name, as on its tab.
    static func name(_ tool: Int) -> String {
        switch tool {
        case text: return "Text"
        case describe: return "Describe"
        case transcript: return "Transcript"
        default: return "Details"
        }
    }

    /// And its picture there.
    static func icon(_ tool: Int) -> String {
        switch tool {
        case text: return "text.viewfinder"
        case describe: return "sparkles"
        case transcript: return "text.bubble"
        default: return "info.circle"
        }
    }
}

/// The button in the Inspector's header that offers the other tools, to be seen below the open one.
struct ShowAlongsideMenu: View {
    let model: CoreModel

    var body: some View {
        Menu {
            ForEach(model.toolsToShowAlongside, id: \.self) { tool in
                Button("Show \(InspectorTool.name(tool)) Alongside") { model.showAlongside(tool) }
            }
        } label: {
            Image(systemName: "rectangle.split.1x2")
                .foregroundStyle(Color.panelSecondary)
                .imageScale(.medium)
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
        .help("Show another panel alongside")
        .accessibilityLabel("Show another panel alongside")
    }
}

/// The same offer on a tab itself, with the secondary click. Without the trial a tab is as it was.
struct ShowAlongsideOnTab: ViewModifier {
    let model: CoreModel
    let tool: Int

    func body(content: Content) -> some View {
        if model.toolsTrial, model.inspectorTabs.count > 1 {
            content.contextMenu {
                Button("Show \(InspectorTool.name(tool)) Alongside") { model.showAlongside(tool) }
            }
        } else {
            content
        }
    }
}

/// The tool below the tabs: its name, Copy, the way back among the tabs, and what it shows.
struct ToolAlongsideView: View {
    let model: CoreModel
    /// The core's number for the tool (`InspectorTool`).
    let tool: Int
    /// The room for what it shows.
    let height: CGFloat

    /// Its two dividers and its header.
    static let chrome: CGFloat = 34 + 2

    @State private var contentHeight: CGFloat = 0
    @State private var copied = false

    var body: some View {
        VStack(spacing: 0) {
            PanelDivider()
            HStack(spacing: 10) {
                Label(InspectorTool.name(tool), systemImage: InspectorTool.icon(tool))
                    .font(.callout.weight(.semibold))
                Spacer(minLength: 8)
                Button(action: { copy() }) {
                    Image(systemName: copied ? "checkmark" : "doc.on.doc")
                        .foregroundStyle(copied ? Color.green : Color.panelSecondary)
                        .imageScale(.medium)
                        .contentTransition(.symbolEffect(.replace))
                }
                .buttonStyle(.plain)
                .help(model.copyLabel(forTool: tool))
                .accessibilityLabel(model.copyLabel(forTool: tool))
                .disabled(copied)
                Button(action: { model.rejoinTabs() }) {
                    Image(systemName: "rectangle.stack")
                        .foregroundStyle(Color.panelSecondary)
                        .imageScale(.medium)
                }
                .buttonStyle(.plain)
                .help("Show as tab")
                .accessibilityLabel("Show as tab")
            }
            .padding(.leading, 16)
            .padding(.trailing, PanelMetrics.closeInset)
            .frame(height: 34)
            PanelDivider()
            if tool == InspectorTool.transcript {
                TranscriptView(model: model, height: height)
            } else {
                ToolRowsView(model: model, tool: tool, maxHeight: height, contentHeight: $contentHeight)
            }
        }
    }

    /// As the Inspector's own Copy button does it.
    private func copy() {
        model.copyTool(tool)
        withAnimation(.easeInOut(duration: 0.12)) { copied = true }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.55) {
            withAnimation(.easeInOut(duration: 0.15)) { copied = false }
        }
    }
}
