import FleetifyCore
import SwiftUI

/// The card on which Fleet asks where a new agent is to work
/// (`chat/spawn-form-card.tsx`).
struct SpawnCardView: View {
    /// The message that it is in.
    let message: String

    @Environment(AppModel.self) private var app
    @Environment(ChatModel.self) private var chat

    var body: some View {
        if let model = chat.spawn(message) { Shown(app: app, model: model) }
    }

    private struct Shown: View {
        let app: AppModel
        let model: SpawnModel

        var body: some View {
            Group {
                switch model.look {
                case .gone: EmptyView()
                case .made(let name, let place, let tool, let session):
                    Told(tool: tool) { Made(app: app, name: name, place: place, session: session) }
                        .padding(.top, 2)
                        .padding(.bottom, 12)
                case .asks(let asks):
                    Told(tool: asks.tool, works: asks.isBusy) { AsksCard(app: app, model: model, asks: asks) }
                        .comesIn(Motion.Easing.arrive.animation(0.18), from: CGSize(width: 0, height: 6))
                        .padding(.bottom, 12)
                }
            }
            .task { await model.follow() }
        }
    }
}

private struct Made: View {
    let app: AppModel
    let name: String
    let place: String
    let session: String?

    @Environment(\.look) private var look

    var body: some View {
        Wrapped(gap: 7) {
            RichText(
                content: RichContent(
                    runs: [
                        TextRun(text: "Created agent ", look: TextLook(color: look.med)),
                        TextRun(text: name, look: TextLook(color: look.high, weight: .medium)),
                        TextRun(text: place, look: TextLook(color: look.dim)),
                    ],
                    size: Typography.Size.s12_5
                )
            )
            if let session {
                Press("Open", radius: 2) { app.open(session) } content: { isHovered in
                    Line("Open", Typography.Size.s12_5, .medium)
                        .foregroundStyle(isHovered ? look.high : look.med)
                        .overlay(alignment: .bottom) {
                            Rectangle().fill(isHovered ? look.high : look.med).frame(height: 1).offset(y: 1)
                        }
                }
                .fixedSize()
            }
        }
    }
}

/// The card's colours. In the dark theme they are its own.
private struct Ink {
    let hint, faint, dim, med, high, field, edge: Color
    /// Of the button that makes the agent, on and off.
    let button, off: (fill: Color, words: Color)

    static let red = rgb(0xe0706a)
    /// What a folder's field has around it until one is picked.
    static let purple = rgb(0x7c6af7)

    @MainActor
    init(_ look: Look) {
        if look.isDark {
            (hint, faint, dim) = (rgb(0x7a7a7a), rgb(0x6a6a6a), rgb(0xa8a8a8))
            (med, high) = (rgb(0xc4c4c4), rgb(0xececec))
            (field, edge) = (rgb(0x0e0e0e), .white.opacity(0.1))
            button = (rgb(0xf5f5f5), rgb(0x0a0a0a))
            off = (.white.opacity(0.15), rgb(0x777777))
        } else {
            (hint, faint, dim) = (look.dim, look.dim, look.dim)
            (med, high) = (look.med, look.high)
            (field, edge) = (look.theme.color.surface.card, look.line)
            button = (look.high, look.theme.color.surface.card)
            off = (look.ink(0.15), look.dim)
        }
    }
}

private struct AsksCard: View {
    let app: AppModel
    let model: SpawnModel
    let asks: SpawnAsks

    private static let manage = "Manage servers…"

    @Environment(\.look) private var look

    var body: some View {
        let ink = Ink(look)
        VStack(alignment: .leading, spacing: 8) {
            Line(asks.title.uppercased(), Typography.Size.s10, .semibold, spacing: 0.12, isCode: true)
                .foregroundStyle(ink.dim)
            RichText(content: about(ink))
            if let approval = asks.approval { self.approval(approval, ink) }
            place(ink)
            if !asks.folders.isEmpty {
                Wrapped(gap: 6) {
                    ForEach(asks.folders, id: \.path) { folder in
                        chip(folder.name) { model.act { $0.pickFolder(folder: folder.path) } }
                    }
                }
            }
            if let error = asks.error {
                Paragraph(error, Typography.Size.s11_5).foregroundStyle(Ink.red)
            }
            HStack(spacing: 6) {
                Spacer(minLength: 0)
                Press("Cancel", radius: 6) { model.act { $0.callOff() } } content: { _ in
                    Line("Cancel", Typography.Size.s12, .medium)
                        .foregroundStyle(ink.dim)
                        .padding(.horizontal, 10)
                        .frame(height: 26)
                }
                Press(asks.create, radius: 6) { model.act { $0.create() } } content: { _ in
                    let tone = asks.canCreate ? ink.button : ink.off
                    Line(asks.create, Typography.Size.s12, .semibold)
                        .foregroundStyle(tone.words)
                        .padding(.horizontal, 12)
                        .frame(height: 26)
                        .onCard(radius: 6, tone.fill, line: ink.button.fill)
                }
                .disabled(!asks.canCreate)
            }
        }
        .padding(.horizontal, 13)
        .padding(.vertical, 11)
        .onCard(radius: 10, look.theme.color.surface.sidebar, line: look.ink(0.1))
    }

    private func about(_ ink: Ink) -> RichContent {
        let mode = TextLook(color: asks.approval == nil ? ink.med : Ink.red, isCode: true)
        var runs = [
            TextRun(text: asks.before, look: TextLook(color: ink.med)),
            TextRun(text: asks.mode, look: mode),
            TextRun(text: asks.after, look: TextLook(color: ink.med)),
        ]
        if let task = asks.task { runs.append(TextRun(text: " — \(task)", look: TextLook(color: ink.faint))) }
        return RichContent(runs: runs, size: Typography.Size.s12)
    }

    /// All that a press on the button approves.
    private func approval(_ approval: SpawnApproval, _ ink: Ink) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            RichText(
                content: RichContent(
                    approval.facts.joined(separator: "\n"), Typography.Size.s11_5,
                    TextLook(color: ink.dim, isCode: true), leading: 1.6
                )
            )
            Line("First task", Typography.Size.s11, .semibold).foregroundStyle(ink.dim)
            if !approval.task.isEmpty {
                AtMost(height: approval.isLong && !model.showsAll ? 166 : 478) {
                    RichText(
                        content: RichContent(
                            approval.task, Typography.Size.s11_5, TextLook(color: look.med, isCode: true),
                            leading: 1.55, wrap: .letters
                        ),
                        isOnSurface: true
                    )
                    .padding(.horizontal, 11)
                    .padding(.vertical, 8)
                }
                .onCard(radius: 7, look.ink(0.04), line: look.line)
            }
            if approval.isLong {
                let name = model.showsAll ? "Show less" : "Show all · \(approval.lines) lines"
                Press(name, radius: 5) { model.showsAll.toggle() } content: { _ in
                    Line(name, Typography.Size.s11, .medium)
                        .foregroundStyle(look.dim)
                        .padding(.horizontal, 6)
                        .frame(height: 20)
                }
            }
        }
    }

    @ViewBuilder
    private func place(_ ink: Ink) -> some View {
        switch asks.place {
        case .servers(let servers):
            if servers.isEmpty {
                Wrapped(gap: 8) {
                    Line("You have no saved servers.", Typography.Size.s12).foregroundStyle(ink.med)
                    chip(Self.manage) { app.openSettings(.remote) }
                }
            } else {
                Wrapped(gap: 6) {
                    ForEach(servers, id: \.name) { server in
                        chip(server.name, hint: server.stands) { model.act { $0.pickServer(name: server.name) } }
                    }
                }
            }
        case .onServer(_, _, let folder?):
            field(folder, ink.high, ink.edge, ink) { model.act { $0.pickFolder(folder: nil) } }
        case .onServer(_, let isKnown, nil):
            onServer(isKnown: isKnown)
                .clipShape(box(6))
                .overlay(box(7).strokeBorder(ink.edge, lineWidth: 1))
        case .here(let folder?): field(folder, ink.high, ink.edge, ink) { model.pickHere() }
        case .here(nil): field("Pick a folder…", ink.hint, Ink.purple, ink) { model.pickHere() }
        }
    }

    private func field(
        _ says: String, _ color: Color, _ edge: Color, _ ink: Ink, action: @escaping @MainActor () -> Void
    ) -> some View {
        Press(says, radius: 7, action: action) { _ in
            Line(says, Typography.Size.s12_5)
                .foregroundStyle(color)
                .padding(.horizontal, 9)
                .frame(maxWidth: .infinity, alignment: .leading)
                .frame(height: 30)
                .onCard(radius: 7, ink.field, line: edge)
        }
    }

    /// Something that can be picked, a server or a folder.
    private func chip(_ name: String, hint: String? = nil, action: @escaping @MainActor () -> Void) -> some View {
        Press(name, radius: 99, hint: hint, action: action) { _ in
            Line(name, Typography.Size.s11)
                .foregroundStyle(look.med)
                .padding(.horizontal, 8)
                .padding(.vertical, 3)
                .onCard(radius: 99, look.srf, line: look.line)
        }
        .fixedSize()
    }

    /// The folders of the agent's server, and the button that takes the one that
    /// shows.
    @ViewBuilder
    private func onServer(isKnown: Bool) -> some View {
        switch model.places {
        case .on(let server, let folder) where isKnown:
            VStack(alignment: .leading, spacing: 0) {
                ServerFolderList(
                    app: app, server: server, folder: folder, highest: 220,
                    acts: ServerFolderList.Acts(
                        crumb: { nth in model.act { $0.openCrumb(nth: nth) } },
                        above: { model.act { $0.openAbove() } },
                        inside: { name in model.act { $0.openInside(name: name) } },
                        again: { model.act { $0.openAgain() } }
                    )
                )
                SetupLine()
                take(folder.canPick)
            }
        case .failed(let why):
            ServerNote(look.theme.color.error.text) {
                ServerNote.said("Couldn't load your servers: \(why)")
                ServerNoteButton("Retry") { model.readServers() }
            }
        case .servers where !isKnown:
            ServerNote(look.dim) {
                ServerNote.said("That server isn't saved any more.")
                ServerNoteButton(Self.manage) { app.openSettings(.remote) }
            }
        default: ServerNote(look.dim) { ServerNote.said("Loading servers…") }
        }
    }

    private func take(_ canPick: Bool) -> some View {
        Press("Use this folder", radius: 4, ring: .soft) {
            if canPick { model.act { $0.pickServerFolder() } }
        } content: { _ in
            Line("Use this folder", SetupText.size, .semibold)
                .foregroundStyle(look.theme.color.surface.card)
                .padding(.vertical, 4)
                .padding(.horizontal, 12)
                .background(box(4).fill(look.high))
        }
        .fixedSize()
        .opacity(canPick ? 1 : 0.4)
        .frame(maxWidth: .infinity, alignment: .trailing)
        .padding(.vertical, 7)
        .padding(.horizontal, 10)
    }
}
