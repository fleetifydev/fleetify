import FleetifyCore
import SwiftUI

/// What is picked from while typing: the slash commands, or the files to
/// mention.
struct PickingPopup: View {
    let composer: ComposerModel
    let picking: ComposerPicking
    /// How wide the composer is.
    let width: CGFloat

    var body: some View {
        switch picking.rows {
        case .commands(let commands):
            Commands(composer: composer, commands: commands, on: picking.on)
                .modifier(AsWideAs(least: 268, most: max(268, width - 2)))
                .surface(radius: 9, [TokenShadow(.black.opacity(0.5), y: 16, blur: 40)])
                .padding(.bottom, 6)
        case .files(let files, let isSearching):
            Files(composer: composer, files: files, isSearching: isSearching, typed: picking.typed, on: picking.on)
                .frame(width: max(0, min(width, 480) - 2))
                .surface(
                    radius: 12,
                    [
                        TokenShadow(.black.opacity(0.32), y: 12, blur: 36),
                        TokenShadow(.black.opacity(0.16), y: 2, blur: 8),
                    ]
                )
                .comesIn(Motion.Easing.standard.animation(0.12), from: CGSize(width: 0, height: -4))
                .padding(.bottom, 8)
        }
    }
}

extension View {
    fileprivate func surface(radius: CGFloat, _ shadows: [TokenShadow]) -> some View {
        modifier(Surface(radius: radius, shadows: shadows))
    }
}

private struct Surface: ViewModifier {
    let radius: CGFloat
    let shadows: [TokenShadow]

    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        content
            .onCard(radius: radius, look.theme.color.surface.popover, line: look.line)
            .shadows(shadows, radius: radius)
    }
}

/// Rows of which the keys pick one: that one stays in sight.
private struct PickingList<Rows: View>: View {
    let composer: ComposerModel
    let most: CGFloat
    let on: Int
    @ViewBuilder let rows: Rows

    var body: some View {
        ScrollViewReader { list in
            AtMost(height: most) { rows }
                .onChange(of: composer.steps) { list.scrollTo(on) }
        }
    }
}

private struct Commands: View {
    let composer: ComposerModel
    let commands: [CommandRow]
    let on: Int

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Line("Commands", Typography.Size.s10_5, .medium)
                .foregroundStyle(look.dim)
                .padding(.top, 5)
                .padding(.horizontal, 10)
                .padding(.bottom, 3)
            PickingList(composer: composer, most: 264, on: on) {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(Array(commands.enumerated()), id: \.offset) { nth, command in
                        row(nth, command).id(nth)
                    }
                }
                .padding(.bottom, 3)
            }
        }
        .padding(.vertical, 3)
    }

    private func row(_ nth: Int, _ command: CommandRow) -> some View {
        Press(command.name, radius: 0) {
            composer.act { $0.pick(row: nth) }
        } content: { _ in
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Line(command.name, Typography.Size.s12_5, .medium, isCode: true).foregroundStyle(look.high).fixedSize()
                Line(command.about, Typography.Size.s11_5).foregroundStyle(look.dim)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 10)
            .frame(height: 28.75)
            .background(look.srf.opacity(nth == on ? 1 : 0))
        }
        .onHover { if $0 { composer.act { $0.pointAt(row: nth) } } }
    }
}

private struct Files: View {
    let composer: ComposerModel
    let files: [FileRow]
    let isSearching: Bool
    let typed: String
    let on: Int

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                Line("FILES & FOLDERS", Typography.Size.s10_5, .semibold, spacing: 0.06)
                    .foregroundStyle(look.ghost)
                    .fixedSize()
                Spacer(minLength: 0)
                // The React UI writes what was typed in capitals here too.
                Line("@\(typed)".uppercased(), Typography.Size.s10, .semibold, spacing: 0.04)
                    .foregroundStyle(look.dim.opacity(0.7))
            }
            .padding(.top, 7)
            .padding(.horizontal, 12)
            .padding(.bottom, 5)
            PickingList(composer: composer, most: 260, on: on) {
                VStack(alignment: .leading, spacing: 0) {
                    if files.isEmpty {
                        Line(isSearching ? "Searching…" : "No matches for “\(typed)”", Typography.Size.s12)
                            .foregroundStyle(look.dim)
                            .padding(.vertical, 12)
                            .padding(.horizontal, 14)
                    }
                    ForEach(Array(files.enumerated()), id: \.offset) { nth, file in
                        row(nth, file).id(nth)
                    }
                }
                .padding(.top, 2)
                .padding(.horizontal, 4)
                .padding(.bottom, 6)
            }
        }
    }

    private func row(_ nth: Int, _ file: FileRow) -> some View {
        Press(file.name, radius: 7) {
            composer.act { $0.pick(row: nth) }
        } content: { _ in
            HStack(spacing: 9) {
                Icon(file.isFolder ? .folder : .fileText, 13)
                    .foregroundStyle(file.isFolder ? look.med : look.dim)
                Line(file.name, Typography.Size.s12_5, .medium)
                    .foregroundStyle(look.high)
                    .modifier(AsWideAs(most: 180))
                Line(file.folder, Typography.Size.s11, isCode: true)
                    .foregroundStyle(look.dim.opacity(0.7))
                    .frame(maxWidth: .infinity, alignment: .trailing)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .background(box(7).fill(look.srf2.opacity(nth == on ? 1 : 0)))
        }
        .onHover { if $0 { composer.act { $0.pointAt(row: nth) } } }
    }
}
