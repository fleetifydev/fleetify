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
                .isOpen(in: composer)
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
                .isOpen(in: composer)
                .comesIn(Motion.Easing.standard.animation(0.12), from: CGSize(width: 0, height: -4))
                .padding(.bottom, 8)
        case .agents(let agents):
            Agents(composer: composer, agents: agents, on: picking.on)
                .modifier(AsWideAs(least: 260, most: 340))
                .surface(radius: 9, [TokenShadow(.black.opacity(0.55), y: 16, blur: 40)])
                .isOpen(in: composer)
                .padding(.bottom, 6)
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

/// The agents to mention, and the folders they work in.
private struct Agents: View {
    let composer: ComposerModel
    let agents: [MentionRow]
    let on: Int

    @Environment(\.look) private var look

    var body: some View {
        let folders = agents.firstIndex { $0.status == nil } ?? agents.count
        PickingList(composer: composer, most: max(120, composer.place.minY - 60), on: on) {
            VStack(alignment: .leading, spacing: 0) {
                if folders > 0 { heading("Agents") }
                ForEach(0..<folders, id: \.self) { row($0).id($0) }
                if folders > 0, folders < agents.count {
                    look.line.frame(height: 1).opacity(0.6).padding(.vertical, 3)
                }
                if folders < agents.count { heading("Folders") }
                ForEach(folders..<agents.count, id: \.self) { row($0).id($0) }
            }
        }
        .padding(.vertical, 3)
    }

    private func heading(_ says: String) -> some View {
        Line(says, Typography.Size.s10_5, .medium)
            .foregroundStyle(look.dim)
            .padding(EdgeInsets(top: 5, leading: 10, bottom: 3, trailing: 10))
    }

    private func row(_ nth: Int) -> some View {
        let agent = agents[nth]
        return Press(agent.name, radius: 0) {
            composer.act { $0.pick(row: nth) }
        } content: { _ in
            HStack(spacing: 8) {
                Group {
                    if let status = agent.status {
                        AgentSign(status: status)
                    } else {
                        Icon(.folderOpen, 11).foregroundStyle(look.dim)
                    }
                }
                .frame(width: 14, height: 14)
                Line(agent.name, Typography.Size.s12_5, .medium)
                    .foregroundStyle(look.high)
                    .frame(maxWidth: .infinity, alignment: .leading)
                beside(agent, isOn: nth == on)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 5)
            .background(look.srf.opacity(nth == on ? 1 : 0))
        }
        .onHover { if $0 { composer.act { $0.pointAt(row: nth) } } }
    }

    /// What is said of it at the row's end.
    @ViewBuilder private func beside(_ agent: MentionRow, isOn: Bool) -> some View {
        if agent.status == nil {
            Line(agent.about, Typography.Size.s10_5).foregroundStyle(look.ghost).modifier(AsWideAs(most: 140))
        } else if isOn {
            Text(verbatim: "↵").font(.system(size: 9)).foregroundStyle(look.dim).opacity(0.7)
        } else {
            Line(agent.about, agent.hasFolder ? Typography.Size.s10_5 : Typography.Size.s11)
                .foregroundStyle(look.ghost)
                .modifier(AsWideAs(most: 80))
        }
    }
}

/// How a session stands that can be mentioned.
private struct AgentSign: View {
    let status: String

    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        switch status {
        case "running":
            HStack(spacing: 2) {
                ForEach(0..<3, id: \.self) { _ in Circle().fill(look.high).frame(width: 3, height: 3) }
            }
        case "waiting":
            HStack(spacing: 2) {
                ForEach(0..<2, id: \.self) { _ in box(1.25).fill(FleetInk.amber).frame(width: 2.5, height: 7) }
            }
        case "starting":
            TimelineView(.animation(paused: reduceMotion)) { time in
                let turns = time.date.timeIntervalSinceReferenceDate / 1.2
                ring(look.ink(0.45), width: 1.5, dash: [3, 2], isRound: true)
                    .rotationEffect(.degrees(reduceMotion ? 0 : 360 * turns.truncatingRemainder(dividingBy: 1)))
            }
        default: ring(look.ink(0.22), width: 1.4, dash: [2.5, 2.5])
        }
    }

    private func ring(_ color: Color, width: CGFloat, dash: [CGFloat], isRound: Bool = false) -> some View {
        Circle()
            .stroke(color, style: StrokeStyle(lineWidth: width, lineCap: isRound ? .round : .butt, dash: dash))
            .frame(width: 7, height: 7)
            .frame(width: 10, height: 10)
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
                // What was typed is in capitals here too, as the design has it.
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
