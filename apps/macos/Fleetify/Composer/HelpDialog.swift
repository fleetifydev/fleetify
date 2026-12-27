import FleetifyCore
import SwiftUI

/// A dialog that opens under the window's top, `share` of it high at most.
struct TopSheet<Content: View>: View {
    let name: String
    let width: CGFloat
    let share: CGFloat
    /// How high the window is.
    let window: CGFloat
    let close: @MainActor () -> Void
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    var body: some View {
        ZStack(alignment: .top) {
            Color.black.opacity(0.45)
                .contentShape(Rectangle())
                .onTapGesture { close() }
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 0) { content }
                .frame(maxWidth: width - 2)
                .clipShape(box(12))
                .onCard(radius: 12, look.theme.color.surface.card, line: look.line)
                .shadows([TokenShadow(.black.opacity(0.4), y: 20, blur: 60)], radius: 12)
                // A press on it isn't one on what is around it.
                .contentShape(box(12))
                .onTapGesture {}
                .padding(.horizontal, 24)
                .padding(.top, window * 0.12)
        }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        .accessibilityLabel(name)
    }

    /// What is left for what scrolls, under a first row `head` high.
    static func room(_ window: CGFloat, share: CGFloat, under head: CGFloat) -> CGFloat {
        max(80, window * share - head - 3)
    }
}

/// The X at the end of such a dialog's first row.
struct CloseSheet: View {
    let close: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press("Close", radius: 4, action: close) { _ in
            Icon(.x, 15, stroke: 2).foregroundStyle(look.dim)
        }
        .fixedSize()
    }
}

/// What `/help` shows: the shortcuts and the slash commands
/// (`help-dialog.tsx`).
struct HelpDialog: View {
    let help: HelpModel
    /// How high the window is.
    let window: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        TopSheet(name: "Help", width: 600, share: 0.72, window: window, close: help.close) {
            HStack(spacing: 4) {
                ForEach(HelpModel.Tab.allCases, id: \.self) { tab($0) }
                Spacer(minLength: 0)
                CloseSheet(close: help.close)
            }
            .padding(.vertical, 8)
            .padding(.horizontal, 10)
            look.line.frame(height: 1)
            AtMost(height: TopSheet<EmptyView>.room(window, share: 0.72, under: 46)) {
                VStack(alignment: .leading, spacing: 0) { list }
                    .padding(.vertical, 12)
                    .padding(.horizontal, 14)
            }
            // Each starts at its top.
            .id(help.tab)
        }
    }

    private func tab(_ tab: HelpModel.Tab) -> some View {
        let isOn = tab == help.tab
        return Press(tab.rawValue, radius: 7) {
            help.tab = tab
        } content: { _ in
            Line(tab.rawValue, 12, isOn ? .semibold : .medium)
                .foregroundStyle(isOn ? look.high : look.low)
                .padding(.vertical, 6)
                .padding(.horizontal, 12)
                .background(box(7).fill(isOn ? look.srf : .clear))
                .overlay(box(7).strokeBorder(isOn ? look.theme.color.border.strong : .clear, lineWidth: 1))
        }
        .fixedSize()
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }

    @ViewBuilder private var list: some View {
        switch help.tab {
        case .shortcuts:
            ForEach(help.help.shortcuts, id: \.title) { group in
                VStack(alignment: .leading, spacing: 0) {
                    title(group.title)
                    ForEach(group.rows, id: \.does) { shortcut($0) }
                }
                .padding(.bottom, 10)
            }
        case .fleet:
            ForEach(help.help.fleet, id: \.name) { command($0) }
        case .session:
            ForEach(help.help.session, id: \.title) { group in
                VStack(alignment: .leading, spacing: 0) {
                    title(group.title, of: group.tool)
                    ForEach(group.rows, id: \.name) { command($0) }
                }
                .padding(.bottom, 10)
            }
        }
    }

    /// What is over the rows of a group, with the logo of its agent.
    private func title(_ text: String, of tool: String? = nil) -> some View {
        HStack(spacing: 6) {
            if let tool { Logo(tool: tool, size: 13) }
            Line(text, 9.5, .bold, spacing: 0.06)
        }
        .foregroundStyle(look.ghost)
        .opacity(0.6)
        .padding(.top, 2)
        .padding(.horizontal, 2)
        .padding(.bottom, 4)
        .accessibilityAddTraits(.isHeader)
    }

    private func shortcut(_ row: HelpShortcut) -> some View {
        HStack(spacing: 8) {
            Line(row.does, 12.5).foregroundStyle(look.low)
            Spacer(minLength: 0)
            Text(verbatim: row.keys)
                .font(.code(10))
                .foregroundStyle(look.dim)
                .frame(height: 16)
                .padding(.vertical, 2)
                .padding(.horizontal, 6)
                .background(box(4).fill(look.srf))
                .overlay(box(4).strokeBorder(look.theme.color.border.strong, lineWidth: 1))
                .fixedSize()
        }
        .padding(.vertical, 4)
        .padding(.horizontal, 2)
        .accessibilityElement(children: .combine)
    }

    private func command(_ row: HelpCommand) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Line(row.name, 12, isCode: true).foregroundStyle(look.med).fixedSize()
            Line(row.about, 12.5).foregroundStyle(look.dim)
        }
        .padding(.vertical, 4)
        .padding(.horizontal, 2)
        .accessibilityElement(children: .combine)
    }
}
