import FleetifyCore
import SwiftUI

/// The branches the session can start from.
struct BranchMenu: View {
    let app: AppModel
    let draft: DraftModel

    /// Empty whenever it opens, with the keyboard in it.
    @State private var typed = ""
    @FocusState private var isFocused: Bool
    @Environment(\.look) private var look

    var body: some View {
        // Asked for again whenever the core tells of something.
        let _ = draft.changes
        let list = draft.core.branches(typed: typed)
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 6) {
                Icon(.search, 11).foregroundStyle(look.dim)
                BareField(hint: "Search branches", size: 12.5, text: $typed).focused($isFocused)
                if list.isLoading { Line("Loading…", 10.5).foregroundStyle(look.dim).fixedSize() }
            }
            .padding(.top, 6)
            .padding(.bottom, 4)
            .padding(.horizontal, 8)
            SetupLine()
            if let why = list.failed {
                Paragraph(why, SetupText.size)
                    .foregroundStyle(rgb(0xf87171))
                    .padding(.vertical, 8)
                    .padding(.horizontal, 12)
            }
            if list.isNothing {
                Paragraph("No branches match \"\(typed)\".", 12)
                    .foregroundStyle(look.low)
                    .padding(.top, 10)
                    .padding(.horizontal, 12)
                    .padding(.bottom, 14)
            }
            if !list.isClone, !list.local.isEmpty { heading("Local", top: 6) }
            ForEach(list.local, id: \.name) { row($0, remote: false) }
            if !list.remote.isEmpty { heading("Remote", top: 8) }
            ForEach(list.remote, id: \.name) { row($0, remote: true) }
        }
        .padding(4)
        .onAppear { isFocused = true }
    }

    private func heading(_ name: String, top: CGFloat) -> some View {
        SetupHeading(text: name, size: 10.5, weight: .medium, spacing: 0.3)
            .padding(.top, top)
            .padding(.bottom, 2)
            .padding(.horizontal, 10)
    }

    private func row(_ branch: BranchRow, remote: Bool) -> some View {
        SetupItem(name: branch.name, radius: 6, fill: look.ink(0.06)) {
            draft.pick(branch, remote: remote) { app.tell($0.title, $0.why) }
        } content: {
            HStack(spacing: 10) {
                Line(branch.name, 12.5, .medium)
                    .foregroundStyle(look.high)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if branch.isOn {
                    Icon(.check, 11).foregroundStyle(look.high)
                } else if branch.isUsual {
                    Line("default", 10).foregroundStyle(look.dim).fixedSize()
                }
            }
            .padding(.vertical, 7)
            .padding(.horizontal, 10)
        }
        .accessibilityAddTraits(branch.isOn ? .isSelected : [])
    }
}
