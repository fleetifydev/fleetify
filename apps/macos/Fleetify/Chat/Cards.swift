import AppKit
import FleetifyCore
import SwiftUI

/// The cards of a chat, each with the space that it wants around it.
@MainActor
func cardFlow(_ card: ChatCard) -> Flow {
    switch card {
    case .pages(let sources, let citations):
        Flow(top: 8) { Pages(sources: sources, citations: citations) }
    case .artifact(let made): Flow(top: 8, bottom: 14) { Artifact(made: made) }
    case .signIn(let provider, let url, let inBrowser, let takesCode):
        Flow(top: 6, bottom: 6) { SignIn(provider: provider, url: url, inBrowser: inBrowser, takesCode: takesCode) }
    case .signedIn(let provider): Flow(top: 6, bottom: 6) { SignedIn(provider: provider) }
    case .agentSignIn(let provider):
        Flow(top: 6, bottom: 6) {
            PlainCard(title: "Sign in to \(provider)", more: "You can sign in from Settings → Providers.")
        }
    case .refusal(let refusal): Flow(top: 6, bottom: 6) { RefusalCardView(refusal: refusal) }
    case .info(let tone, let title, let message):
        tone == .error
            ? Flow { Failure(title: title.uppercased(), why: message) }
            : Flow(bottom: 12) { InfoCard(isWarning: tone == .warning, title: title, message: message) }
    case .mode(let mode, let note): Flow(bottom: 18) { ModeLine(mode: mode, note: note) }
    case .context(let used, let percent, let free):
        Flow(bottom: 12) { ContextCard(used: used, percent: percent, free: free) }
    case .usage(let sections): Flow(bottom: 12) { UsageCard(sections: sections) }
    case .list(let list): Flow(bottom: 12) { ListCardView(list: list) }
    case .diff(let files, let text): Flow(bottom: 12) { DiffCard(files: files, text: text) }
    case .memory(let files): Flow(bottom: 12) { MemoryTexts(files: files) }
    }
}

// MARK: Pages on the web

/// The pages an answer rests on (`citation-card.tsx`).
private struct Pages: View {
    let sources: [WebPage]
    let citations: [WebPage]

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            section("SOURCES", sources)
            section("CITATIONS", citations)
        }
    }

    @ViewBuilder
    private func section(_ title: String, _ pages: [WebPage]) -> some View {
        if !pages.isEmpty { PageSection(title: title, pages: pages) }
    }
}

private struct PageSection: View {
    let title: String
    let pages: [WebPage]

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Line(title, Typography.Size.s10_5, .semibold, spacing: 0.05)
                Line("\(pages.count)", Typography.Size.s10_5, spacing: 0.05)
            }
            .foregroundStyle(look.dim)
            ForEach(Array(pages.enumerated()), id: \.offset) { WebPageRow(page: $1) }
        }
    }
}

private struct WebPageRow: View {
    let page: WebPage

    @Environment(\.look) private var look

    var body: some View {
        Press(page.title ?? page.host, radius: 6) {
            openPage(page.url)
        } content: { isHovered in
            HStack(alignment: .top, spacing: 9) {
                Icon(.globe, 14).foregroundStyle(look.dim).frame(width: 16, height: 16).padding(.top, 1)
                VStack(alignment: .leading, spacing: 0) {
                    if let title = page.title {
                        Line(title, Typography.Size.s12, .medium).foregroundStyle(look.high)
                    }
                    HStack(spacing: 6) {
                        Line(page.host, Typography.Size.s11).foregroundStyle(look.low)
                        if let date = page.date {
                            Line("· \(date)", Typography.Size.s11).foregroundStyle(look.dim).fixedSize()
                        }
                    }
                    .padding(.top, 1)
                    if let snippet = page.snippet {
                        Paragraph(snippet, Typography.Size.s11_5, leading: 1.4)
                            .foregroundStyle(look.low)
                            .lineLimit(2)
                            .padding(.top, 4)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                Icon(.link, 12).foregroundStyle(look.dim).padding(.top, 2)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .background(box(6).fill(look.srf.opacity(isHovered ? 1 : 0)))
            .overlay(box(6).strokeBorder(look.line, lineWidth: 1))
            .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
        }
    }
}

// MARK: What an agent made

/// Something an agent made (`ArtifactCard`).
private struct Artifact: View {
    let made: ChatArtifact

    @Environment(\.look) private var look
    @Environment(AppModel.self) private var app

    private static let blue = rgb(0x60a5fa)

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            head
            Rectangle().fill(look.line).frame(height: 1)
            content
            if let author = made.author {
                Rectangle().fill(look.line).frame(height: 1)
                HStack(spacing: 4) {
                    Line("from", Typography.Size.s10_5).foregroundStyle(look.ghost)
                    Line(author, Typography.Size.s10_5, .medium).foregroundStyle(look.dim)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 5)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .onCard(radius: 10, look.srf, line: look.line)
    }

    private var head: some View {
        HStack(spacing: 8) {
            let (icon, isCode): (Glyph, Bool) =
                switch made.kind {
                case "code": (.codeXml, true)
                case "data": (.chartNoAxesColumn, true)
                case "report": (.bookOpen, false)
                case "image": (.picture, false)
                default: (.fileText, false)
                }
            Icon(icon, 13).foregroundStyle(Self.blue.opacity(0.8))
            Line(made.name, Typography.Size.s12_5, .semibold, isCode: isCode)
                .foregroundStyle(look.high)
                .frame(maxWidth: .infinity, alignment: .leading)
            Line(made.kind.uppercased(), Typography.Size.s10, .semibold, spacing: 0.08)
                .foregroundStyle(Self.blue.opacity(0.8))
                .fixedSize()
                .padding(.horizontal, 7)
                .padding(.vertical, 2)
                .background(box(4).fill(Self.blue.opacity(0.1)))
                .overlay(box(4).strokeBorder(Self.blue.opacity(0.18), lineWidth: 1))
            if made.kind == "code", let language = made.language {
                Line(language, Typography.Size.s10, isCode: true)
                    .foregroundStyle(look.dim)
                    .fixedSize()
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(box(4).fill(look.srf))
                    .overlay(box(4).strokeBorder(look.line, lineWidth: 1))
            }
            if let size = made.size {
                Line(size, Typography.Size.s10_5).foregroundStyle(look.ghost).fixedSize()
            }
            if made.kind != "file" { CopyContent(content: made.content) }
            HeadButton(name: "Download", icon: .download, says: "Save") { save() }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 9)
        .background(look.srf2)
    }

    @ViewBuilder private var content: some View {
        switch made.kind {
        case "code": LongCode(made: made)
        case "report":
            Whole(flows: [markdown(made.content, look)])
                .padding(.horizontal, 16)
                .padding(.vertical, 12)
        case "data": FirstRows(content: made.content)
        case "image": MadePicture(made: made)
        default: EmptyView()
        }
    }

    /// Saves it where the user says.
    private func save() {
        let panel = NSSavePanel()
        panel.nameFieldStringValue = made.name
        // An image is in a `data:` address.
        let content = (made.kind == "image" ? dataIn(made.content) : nil) ?? Data(made.content.utf8)
        panel.begin { [app] answer in
            guard answer == .OK, let url = panel.url else { return }
            do {
                try content.write(to: url)
            } catch {
                app.tell("Couldn't save \(url.lastPathComponent)", error.localizedDescription)
            }
        }
    }
}

private struct MadePicture: View {
    let made: ChatArtifact

    @Environment(ChatModel.self) private var chat

    var body: some View {
        if let picture = chat.picture("artifact \(made.id)", { made.content }) {
            Picture(picture, says: made.name, radius: 6)
                .padding(.horizontal, 16)
                .padding(.vertical, 12)
        }
    }
}

/// A button in the head of what an agent made.
private struct HeadButton: View {
    let name: String
    let icon: Glyph
    let says: String
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(name, radius: 5, hint: name, action: action) { isHovered in
            HStack(spacing: 3) {
                Icon(icon, 10)
                Line(says, Typography.Size.s11)
            }
            .foregroundStyle(isHovered ? look.med : look.dim)
            .padding(.horizontal, 8)
            .padding(.vertical, 3)
            .background(box(5).fill(look.srf))
            .overlay(box(5).strokeBorder(look.line, lineWidth: 1))
        }
        .fixedSize()
    }
}

private struct CopyContent: View {
    let content: String

    @State private var copied = 0
    @State private var isCopied = false

    var body: some View {
        HeadButton(name: "Copy content", icon: isCopied ? .check : .copy, says: isCopied ? "Copied" : "Copy") {
            copyToPasteboard(content)
            isCopied = true
            copied += 1
        }
        .task(id: copied) {
            guard isCopied, await rest(1.8) else { return }
            isCopied = false
        }
    }
}

/// Code of which the first lines show until it is unfolded.
private struct LongCode: View {
    let made: ChatArtifact

    @Environment(\.look) private var look
    @Environment(ChatModel.self) private var chat

    var body: some View {
        let state = chat.state(of: "artifact \(made.id)")
        let lines = made.content.lines.count
        let isLong = lines > 8
        VStack(spacing: 0) {
            WideText(
                content: RichContent(
                    made.content, Typography.Size.s12, TextLook(color: look.high, isCode: true), leading: 1.7,
                    wrap: .never
                ),
                beside: 16, under: 14
            )
            .padding(.top, 14)
            .background(look.theme.color.surface.code.allowsHitTesting(false))
            .modifier(CutAt(height: isLong && !state.isOpen ? 200 : nil))
            if isLong {
                let says = state.isOpen ? "Collapse" : "Expand · \(lines) lines"
                Press(says, radius: 5) {
                    chat.turn(state)
                } content: { isHovered in
                    HStack(spacing: 5) {
                        Icon(.chevronRight, 10)
                            .rotationEffect(.degrees(state.isOpen ? 270 : 90))
                            .moves(Motion.Easing.glide.animation(0.22), with: state.isOpen)
                        Line(says, Typography.Size.s11, spacing: -0.005)
                    }
                    .foregroundStyle(isHovered ? look.med : look.dim)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 5)
                    .background(isHovered ? look.srf2 : look.srf)
                }
            }
        }
    }
}

/// Shows no more than the upper part of something.
private struct CutAt: ViewModifier {
    let height: CGFloat?

    func body(content: Content) -> some View {
        content
            .fixedSize(horizontal: false, vertical: true)
            .frame(height: height, alignment: .top)
            .clipped()
    }
}

/// The first ten rows of a table's file.
private struct FirstRows: View {
    private static let shown = 10

    let content: String

    @Environment(\.look) private var look

    var body: some View {
        let rows = content.lines
        let hasMore = rows.count > Self.shown
        VStack(alignment: .leading, spacing: 0) {
            WideText(
                content: RichContent(
                    rows.prefix(Self.shown).joined(separator: "\n"), Typography.Size.s11_5,
                    TextLook(color: look.med, isCode: true), leading: 1.65, wrap: .never
                ),
                beside: 16, under: hasMore ? 4 : 12
            )
            if hasMore {
                Line("… \(rows.count - Self.shown) more rows", Typography.Size.s11_5, isCode: true, leading: 1.65)
                    .foregroundStyle(look.ghost)
                    .padding(.horizontal, 16)
                    .padding(.bottom, 12)
            }
        }
        .padding(.top, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(look.theme.color.surface.code.allowsHitTesting(false))
    }
}

// MARK: Signing in

private struct SignedIn: View {
    let provider: String

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 7) {
            Icon(.check, 13).foregroundStyle(rgb(0x22c55e))
            Line("Successfully signed in to \(provider)", Typography.Size.s13, .semibold).foregroundStyle(look.high)
        }
    }
}

/// A sign-in that ends with a code to paste (`auth-required-card.tsx`).
private struct SignIn: View {
    let provider: String
    let url: String
    let inBrowser: Bool
    let takesCode: Bool

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 8) {
                if inBrowser { Circle().fill(rgb(0xfbbf24)).frame(width: 6, height: 6) }
                Line(
                    inBrowser ? "Signing in to \(provider)…" : "\(provider) sign-in required", Typography.Size.s13,
                    .semibold
                )
                .foregroundStyle(look.high)
            }
            VStack(alignment: .leading, spacing: 4) {
                Paragraph(
                    inBrowser
                        ? "Finish the sign-in in your browser, copy the code it gives you, and paste it below."
                        : "Your session expired — sign in, copy the code, and paste it below.",
                    Typography.Size.s12
                )
                .foregroundStyle(look.dim)
                HStack(spacing: 16) {
                    action(inBrowser ? "Re-open sign-in" : "Open sign-in", after: .externalLink) { openPage(url) }
                    action("Copy link", before: .copy) { copyToPasteboard(url) }
                }
                if takesCode { CodeField(url: url).padding(.top, 1) }
            }
            .padding(.leading, inBrowser ? 14 : 0)
        }
    }

    private func action(
        _ name: String, before: Glyph? = nil, after: Glyph? = nil, _ action: @escaping @MainActor () -> Void
    ) -> some View {
        Press(name, radius: 4, action: action) { isHovered in
            HStack(spacing: 5) {
                if let before { Icon(before, 11) }
                Line(name, Typography.Size.s12, .medium)
                if let after { Icon(after, 11) }
            }
            .foregroundStyle(isHovered ? look.high : look.med)
        }
        .fixedSize()
    }
}

/// Takes the code of the sign-in at `url`.
private struct CodeField: View {
    let url: String

    @State private var typed = ""
    @Environment(\.look) private var look
    @Environment(ChatModel.self) private var chat

    var body: some View {
        if chat.signedIn.contains(url) {
            HStack(spacing: 6) {
                Icon(.check, 12)
                Line("Code sent — completing sign-in…", Typography.Size.s12)
            }
            .foregroundStyle(look.med)
        } else {
            let code = typed.trimmingCharacters(in: .whitespacesAndNewlines)
            let submit: @MainActor () -> Void = {
                if !code.isEmpty { chat.send(code: code, for: url) }
            }
            HStack(spacing: 0) {
                TextField(
                    "",
                    text: $typed,
                    prompt: Text(verbatim: "Paste the code from the browser").foregroundStyle(look.ghost)
                )
                .textFieldStyle(.plain)
                .font(.code(Typography.Size.s11_5))
                .foregroundStyle(look.high)
                .tint(look.high)
                .onSubmit(submit)
                .accessibilityLabel("Code from the browser")
                .frame(height: Typography.Size.s11_5 * Typography.Body.leading)
                .padding(.horizontal, 9)
                .padding(.vertical, 6)
                Rectangle().fill(look.line).frame(width: 1)
                Press("Submit", radius: 5, action: submit) { _ in
                    Line("Submit", Typography.Size.s11_5, .semibold)
                        .foregroundStyle(code.isEmpty ? look.dim : look.theme.color.surface.card)
                        .padding(.horizontal, 12)
                        .frame(maxHeight: .infinity)
                        .background(look.high.opacity(code.isEmpty ? 0 : 1))
                }
                .fixedSize(horizontal: true, vertical: false)
            }
            .fixedSize(horizontal: false, vertical: true)
            .onCard(radius: 6, look.srf2, line: look.line)
            .frame(maxWidth: 420)
        }
    }
}

/// What an agent needs first, in words.
private struct PlainCard: View {
    let title: String
    let more: String?

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 9) {
            Paragraph(title, Typography.Size.s13, .semibold).foregroundStyle(look.high)
            if let more { Paragraph(more, Typography.Size.s11_5).foregroundStyle(look.dim) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 13)
        .padding(.vertical, 11)
        .onCard(radius: 10, look.srf, line: look.line)
        .frame(maxWidth: 520)
    }
}
