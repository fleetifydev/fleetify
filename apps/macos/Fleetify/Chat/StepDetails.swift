import FleetifyCore
import SwiftUI

/// What a tool was given and what it answered (`message/tool-detail.tsx`,
/// `tool-views.tsx`).
struct StepCard: View {
    let step: ChatStep
    /// The message that the call is in.
    let message: String?

    @Environment(\.look) private var look
    @Environment(ChatModel.self) private var chat

    var body: some View {
        let isLive = message == ChatModel.live
        // What a tool writes while it runs changes nothing of its row.
        let _ = isLive || step.running ? chat.changes : 0
        let detail = chat.core.stepDetail(messageId: isLive ? nil : message, stepId: step.id)
        VStack(alignment: .leading, spacing: 0) {
            if let detail { content(detail) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .onCard(radius: 10, look.theme.color.surface.sidebar, line: look.cardLine)
    }

    @ViewBuilder
    private func content(_ detail: StepDetail) -> some View {
        switch detail {
        case .terminal(let command, let output, let failed, let whole):
            Terminal(id: step.id, command: command, output: output, failed: failed, whole: whole)
        case .change(let file, let removed, let added, let whole):
            Change(file: file, removed: removed, added: added, whole: whole)
        case .read(let file, let numbers, let lines):
            Head { FileLabel(file: file) }
            ReadLines(path: file.path, numbers: numbers, lines: lines).place(1)
        case .picture(let file, let address):
            Head { FileLabel(file: file) }
            if let picture = chat.picture("step \(step.id)", { address }) {
                BelowLine {
                    Picture(picture, says: file.name, most: 320, radius: 6)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 8)
                }
            }
        case .file(let file, let output):
            Head { FileLabel(file: file) }
            Output(text: output).place(1)
        case .search(let pattern, let place, let output):
            Head { RichText(content: search(pattern, place), isOnSurface: true).place(0) }
            Output(text: output).place(1)
        case .told(let text, let output):
            Head {
                RichText(
                    content: RichContent(text, Typography.Size.s12, TextLook(color: look.med)), isOnSurface: true
                )
                .place(0)
            }
            Output(text: output).place(1)
        case .input(let json, let output):
            Head { input(json).place(0) }
            Output(text: output).place(1)
        }
    }

    private func search(_ pattern: String, _ place: String?) -> RichContent {
        var runs = [TextRun(text: pattern, look: TextLook(color: rgb(0xfb923c, 0.8), isCode: true))]
        if let place { runs.append(TextRun(text: " in \(place)", look: TextLook(color: look.dim, isCode: true))) }
        return RichContent(runs: runs, size: Typography.Size.s11_5, isCode: true)
    }

    @ViewBuilder
    private func input(_ json: String?) -> some View {
        if let json {
            AtMost(height: 140) {
                WideText(
                    content: RichContent(
                        json, Typography.Size.s11, TextLook(color: look.dim, isCode: true), wrap: .never
                    )
                )
            }
        } else {
            RichText(
                content: RichContent(
                    "no further details", Typography.Size.s11_5, TextLook(color: look.dim, isItalic: true)
                ),
                isOnSurface: true
            )
        }
    }
}

/// What a tool was given, at the top of its card.
private struct Head<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        content
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .place(0)
    }
}

/// What comes below a line across the card.
private struct BelowLine<Content: View>: View {
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Rectangle().fill(look.cardLine).frame(height: 1)
            content
        }
    }
}

/// What a tool answered, as it is.
private struct Output: View {
    let text: String

    @Environment(\.look) private var look

    var body: some View {
        if !text.isEmpty {
            BelowLine {
                AtMost(height: 280) {
                    RichText(
                        content: RichContent(
                            // More of it says nothing.
                            String(text.unicodeScalars.prefix(4000)), Typography.Size.s11_5,
                            TextLook(color: look.med, isCode: true)
                        ),
                        isOnSurface: true
                    )
                    .padding(.horizontal, 12)
                    .padding(.vertical, 8)
                }
            }
        }
    }
}

/// A file's folder and name, to open it by.
private struct FileLabel: View {
    let file: FileName

    @Environment(\.look) private var look
    @Environment(AppModel.self) private var app

    var body: some View {
        let name = "Open \(file.path) in the editor"
        Press(name, radius: 4, hint: name) {
            app.openFile(file.path)
        } content: { isHovered in
            HStack(spacing: 0) {
                Line(file.folder, Typography.Size.s12, isCode: true).foregroundStyle(look.dim).fixedSize()
                Line(file.name, Typography.Size.s12, .medium, isCode: true).foregroundStyle(look.high)
            }
            .underline(isHovered)
        }
    }
}

/// A command and what it wrote.
private struct Terminal: View {
    /// More lines than this and a few are cut.
    private static let shown = 12

    let id: String
    let command: String
    let output: String
    let failed: Bool
    let whole: String

    @State private var isHovered = false
    @State private var colors = CodeColors()
    @Environment(\.look) private var look
    @Environment(ChatModel.self) private var chat

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            RichText(content: typed, isOnSurface: true)
                .place(0)
                .padding(EdgeInsets(top: 10, leading: 12, bottom: 10, trailing: 40))
            BelowLine {
                if output.isEmpty {
                    Line(failed ? "Failed with no output" : "No output", Typography.Size.s11_5, leading: 1.6)
                        .foregroundStyle(look.dim)
                        .padding(EdgeInsets(top: 7, leading: 12, bottom: 8, trailing: 12))
                } else {
                    written
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .overlay(alignment: .topTrailing) {
            CopyButton(text: whole).padding(6).opacity(isHovered ? 1 : 0)
        }
        .hovers($isHovered)
    }

    private var typed: RichContent {
        let sign = TextLook(color: look.dim, isCode: true)
        return RichContent(
            runs: [TextRun(text: "$\u{a0}", look: sign)] + colors.runs(of: command, in: "shell", look),
            size: Typography.Size.s12,
            leading: 1.6,
            isCode: true
        )
    }

    @ViewBuilder private var written: some View {
        let lines = output.lines
        let state = chat.state(of: "output \(id)")
        let isLong = lines.count > Self.shown + 3
        let isCut = isLong && !state.isOpen
        let card = look.theme.color.surface.sidebar
        AtMost(height: 420) {
            RichText(
                content: RichContent(
                    isCut ? lines.prefix(Self.shown).joined(separator: "\n") : output,
                    Typography.Size.s11_5,
                    TextLook(color: look.low, isCode: true),
                    leading: 1.6
                ),
                isOnSurface: true
            )
            .place(1)
            .padding(EdgeInsets(top: 9, leading: 12, bottom: 10, trailing: 12))
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay {
                // The last part fades into the card.
                if isCut {
                    LinearGradient(
                        stops: [
                            Gradient.Stop(color: card.opacity(0), location: 0.6), Gradient.Stop(color: card, location: 1),
                        ],
                        startPoint: .top,
                        endPoint: .bottom
                    )
                    .allowsHitTesting(false)
                }
            }
        }
        if isLong {
            let says = state.isOpen ? "Show less" : "Show all \(lines.count) lines"
            Press(says, radius: 4) {
                chat.turn(state)
            } content: { isHovered in
                Line(says, Typography.Size.s11_5, leading: 1.6).foregroundStyle(isHovered ? look.high : look.dim)
            }
            .fixedSize()
            .padding(EdgeInsets(top: -4, leading: 12, bottom: 9, trailing: 12))
        }
    }
}

/// What a file's change took out and wrote.
private struct Change: View {
    private static let shown = 60

    let file: FileName
    let removed: [String]
    let added: [String]
    let whole: String

    /// Each side has its own.
    @State private var colorsBefore = CodeColors()
    @State private var colorsAfter = CodeColors()
    @Environment(\.look) private var look
    @Environment(AppModel.self) private var app

    private struct Row {
        let runs: [TextRun]
        let sign: String
        let color: Color
        let wash: Double
    }

    var body: some View {
        let total = removed.count + added.count
        let language = codeLanguage(path: file.path)
        let before = colorsBefore.lines(of: removed.joined(separator: "\n"), in: language, look)
        let after = colorsAfter.lines(of: added.joined(separator: "\n"), in: language, look)
        let rows =
            before.prefix(removed.count).map { Row(runs: $0, sign: "-", color: rgb(0xf87171), wash: 0.14) }
            + after.prefix(added.count).map { Row(runs: $0, sign: "+", color: rgb(0x4ade80), wash: 0.13) }
        VStack(alignment: .leading, spacing: 0) {
            head
            AtMost(height: 360) {
                VStack(alignment: .leading, spacing: 0) {
                    if total == 0 {
                        Line("No textual diff captured for this edit.", Typography.Size.s11_5, isCode: true, leading: 1.6)
                            .foregroundStyle(look.dim)
                            .padding(.horizontal, 16)
                            .padding(.vertical, 14)
                    }
                    ForEach(Array(rows.prefix(Self.shown).enumerated()), id: \.offset) { nth, row in
                        line(nth, row)
                    }
                    if total > Self.shown {
                        let more = total - Self.shown
                        Line(
                            "… \(more) more line\(more == 1 ? "" : "s") hidden", Typography.Size.s10_5, isCode: true,
                            leading: 1.6
                        )
                        .foregroundStyle(look.dim)
                        .padding(EdgeInsets(top: 4, leading: 50, bottom: 4, trailing: 8))
                    }
                }
            }
        }
    }

    private var head: some View {
        HStack(spacing: 8) {
            let name = "Open \(file.path) in the editor"
            Press(name, radius: 4, hint: name) {
                app.openFile(file.path)
            } content: { isHovered in
                HStack(spacing: 10) {
                    Line(file.name, Typography.Size.s11, .medium, isCode: true, leading: 1.6)
                        .foregroundStyle(look.high)
                        .fixedSize()
                    Line(file.folder, Typography.Size.s11, isCode: true, leading: 1.6)
                }
                .underline(isHovered)
            }
            Spacer(minLength: 0)
            HStack(spacing: 10) {
                count("+", added.count, rgb(0x40b478))
                count("−", removed.count, rgb(0xf87171))
                CopyButton(text: whole)
            }
            .fixedSize()
        }
        .foregroundStyle(look.dim)
        .padding(EdgeInsets(top: 8, leading: 12, bottom: 4, trailing: 12))
    }

    @ViewBuilder
    private func count(_ sign: String, _ lines: Int, _ color: Color) -> some View {
        if lines > 0 {
            Line("\(sign)\(lines)", Typography.Size.s11, isCode: true, leading: 1.6).foregroundStyle(color)
        }
    }

    private func line(_ nth: Int, _ row: Row) -> some View {
        HStack(alignment: .top, spacing: 0) {
            Line("\(nth + 1)", Typography.Size.s11, isCode: true, leading: 1.6)
                .foregroundStyle(look.ghost)
                .opacity(0.55)
                .padding(.trailing, 8)
                .frame(width: 36, alignment: .trailing)
            Line(row.sign, Typography.Size.s12, isCode: true, leading: 1.6)
                .foregroundStyle(row.color)
                .opacity(0.9)
                .frame(width: 14, alignment: .leading)
            RichText(
                content: RichContent(
                    runs: row.runs, size: Typography.Size.s12, leading: 1.6, wrap: .letters, isCode: true
                ),
                isOnSurface: true
            )
            .place(nth)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.trailing, 8)
        }
        .background(row.color.opacity(row.wash).allowsHitTesting(false))
    }
}

/// What an agent read of a file.
private struct ReadLines: View {
    let path: String
    let numbers: [String]?
    let lines: [String]

    @State private var colors = CodeColors()
    @Environment(\.look) private var look

    var body: some View {
        BelowLine {
            AtMost(height: 320) {
                HStack(alignment: .top, spacing: 0) {
                    if let numbers {
                        RichText(content: column(numbers))
                            .environment(\.pageTexts, nil)
                            .allowsHitTesting(false)
                            .fixedSize()
                            .padding(.trailing, 14)
                            .frame(width: 46, alignment: .trailing)
                    }
                    WideText(
                        content: RichContent(
                            runs: colors.runs(
                                of: lines.joined(separator: "\n"), in: codeLanguage(path: path), look
                            ),
                            size: Typography.Size.s11_5, leading: 1.6, wrap: .never, isCode: true
                        ),
                        under: 6
                    )
                    .padding(.leading, numbers == nil ? 12 : 0)
                    .padding(.trailing, 12)
                }
                .padding(.top, 6)
            }
        }
    }

    /// The numbers below each other, as one text: a file can have thousands.
    private func column(_ numbers: [String]) -> RichContent {
        let widest = numbers.map(\.count).max() ?? 0
        let ends = numbers.map { String(repeating: " ", count: widest - $0.count) + $0 }
        return RichContent(
            ends.joined(separator: "\n"), Typography.Size.s11_5, TextLook(color: look.ghost, isCode: true),
            leading: 1.6, wrap: .never
        )
    }
}
