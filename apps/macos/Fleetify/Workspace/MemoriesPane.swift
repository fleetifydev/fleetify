import FleetifyCore
import SwiftUI

/// What the agent of a session remembers (`workspace/panes/memories-view.tsx`).
struct MemoriesPane: View {
    let app: AppModel
    let chat: ChatModel
    @Bindable var memories: MemoriesModel

    @FocusState private var isSearching: Bool
    @Environment(\.look) private var look

    var body: some View {
        Group {
            if let shown = memories.look {
                if !shown.isRead {
                    HStack(spacing: 8) {
                        Loader(size: 12, stroke: 1.7, color: look.dim)
                        Line("Loading…", 12.5)
                    }
                    .foregroundStyle(look.dim)
                    .padding(.vertical, 24)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                } else if shown.isEmpty, shown.trouble == nil, memories.editors[MemoriesModel.new] == nil {
                    nothing
                } else {
                    page(shown)
                }
            } else {
                EmptyPane(
                    icon: .layers, title: "No session", text: "Open a session to see what its agent remembers."
                )
            }
        }
        .environment(\.pageTexts, memories.texts)
        .followsLinks(of: app)
        // Something may have changed them while they didn't show.
        .onAppear { memories.read() }
        .task(id: ObjectIdentifier(memories)) { await memories.follow() }
    }

    private var nothing: some View {
        let words = memoryWords()
        return EmptyPane(icon: .layers, title: words.nothing, text: words.nothingText) {
            PaneButton(name: "New memory") { memories.writeNew() }.padding(.top, 8)
        }
    }

    private func page(_ shown: MemoriesLook) -> some View {
        GeometryReader { page in
            ScrollView {
                list(shown)
                    .frame(minHeight: page.size.height, alignment: .top)
                    .background(SelectionArea(texts: memories.texts, scroll: memories.scroll))
                    .coordinateSpace(.named(PageScroll.space))
            }
            .scrollIndicators(.never)
        }
        .overlay(alignment: .topTrailing) { PageThumb(place: memories.scroll.place) }
    }

    private func list(_ shown: MemoriesLook) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            if shown.canSearch { search }
            if let trouble = shown.trouble {
                Paragraph(trouble, 12.5, leading: 1.5)
                    .foregroundStyle(rgb(look.isDark ? 0xe5735f : 0xc4432b))
                    .padding(.horizontal, 11)
                    .padding(.vertical, 8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(box(9).fill(rgb(0xe5735f, 0.08)))
                    .padding(EdgeInsets(top: 8, leading: 0, bottom: 2, trailing: 0))
            }
            if let editor = memories.editors[MemoriesModel.new] {
                MemoryEditorView(memories: memories, editor: editor).id(ObjectIdentifier(editor))
            }
            ForEach(shown.sections, id: \.title) { section($0) }
            if let says = shown.noMatch {
                Line(says, 12.5).foregroundStyle(look.dim).frame(maxWidth: .infinity).padding(.vertical, 24)
            }
        }
        .padding(EdgeInsets(top: 4, leading: 12, bottom: 18, trailing: 12))
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var search: some View {
        let hint = memoryWords().searchHint
        return HStack(spacing: 7) {
            Icon(.search, 13)
            TextField("", text: $memories.query, prompt: Text(verbatim: hint).foregroundStyle(look.dim))
                .textFieldStyle(.plain)
                .font(.geist(13))
                .foregroundStyle(look.high)
                .tint(look.high)
                .focused($isSearching)
                .accessibilityLabel(hint)
            if !memories.query.isEmpty {
                Press("Clear", radius: 4) {
                    memories.query = ""
                } content: { _ in
                    Icon(.x, 12).padding(2)
                }
            }
        }
        .foregroundStyle(look.dim)
        .padding(.horizontal, 9)
        .frame(height: 30)
        .background(box(8).fill(look.ink(0.06)))
        .overlay(box(8).strokeBorder(look.ink(isSearching ? 0.22 : 0), lineWidth: 1).allowsHitTesting(false))
        .contentShape(box(8))
        .onTapGesture { isSearching = true }
        .padding(EdgeInsets(top: 8, leading: 0, bottom: 2, trailing: 0))
    }

    private func section(_ section: MemorySection) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 6) {
                Line(section.title, 12.5, .medium).foregroundStyle(look.dim)
                Line("\(section.cards.count)", 12.5, .medium).monospacedDigit().foregroundStyle(look.ghost)
            }
            .padding(EdgeInsets(top: 6, leading: 4, bottom: 2, trailing: 4))
            if let hint = section.hint {
                Line(hint, 11.5, leading: 1.5)
                    .foregroundStyle(look.ghost)
                    .help(hint)
                    .padding(EdgeInsets(top: 0, leading: 4, bottom: 8, trailing: 4))
            }
            VStack(spacing: 6) {
                ForEach(section.cards, id: \.key) { card in
                    if card.kind == .note, let editor = memories.editors[card.key] {
                        MemoryEditorView(memories: memories, editor: editor).id(ObjectIdentifier(editor))
                    } else {
                        MemoryCardView(memories: memories, card: card, editor: memories.editors[card.key])
                            .environment(\.textPath, TextPath(part: card.key))
                    }
                }
            }
        }
        .padding(.top, 10)
    }
}

/// One of the memories, which opens to be read.
private struct MemoryCardView: View {
    let memories: MemoriesModel
    let card: MemoryCard
    let editor: MemoryEditor?

    @State private var isHovered = false
    @Environment(\.look) private var look

    var body: some View {
        let isOpen = memories.isOpen(card)
        VStack(spacing: 0) {
            // The buttons aren't in the one that opens it.
            ZStack(alignment: .trailing) {
                Press(card.title, radius: 11) {
                    memories.turn(card)
                } content: { _ in
                    head(isOpen)
                }
                .accessibilityValue(isOpen ? "Expanded" : "Collapsed")
                actions.padding(.trailing, 10)
            }
            Unfold(isOpen: isOpen, height: Motion.Easing.snap.animation(0.3), fade: Motion.Easing.ease.animation(0.22)) {
                Group {
                    if let editor {
                        MemoryEditorView(memories: memories, editor: editor).id(ObjectIdentifier(editor))
                    } else {
                        text
                    }
                }
                .padding(EdgeInsets(top: 0, leading: 29, bottom: 13, trailing: 14))
            }
        }
        .background(box(11).fill(look.ink(isOpen ? 0.055 : isHovered ? 0.06 : 0.04)))
        .hovers($isHovered)
        .moves(Motion.Easing.ease.animation(0.14), with: isHovered)
    }

    // MARK: The head

    private func head(_ isOpen: Bool) -> some View {
        HStack(spacing: 8) {
            Turning(isOpen: isOpen, 13, Motion.Easing.ease.animation(0.16))
                .foregroundStyle(isOpen || isHovered ? look.dim : look.ghost)
                .opacity(isOpen || isHovered ? 1 : 0.55)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 7) {
                    Line(card.title, 13.5, spacing: -0.008, leading: 18 / 13.5).foregroundStyle(look.ink(0.92))
                    if let tag = card.tag { word(tag) }
                }
                HStack(spacing: 8) {
                    if let peek = card.peek, !isOpen {
                        Line(peek.split(whereSeparator: \.isWhitespace).joined(separator: " "), 12.5, leading: 16 / 12.5)
                            .foregroundStyle(look.dim)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        Line(card.about, 12.5, leading: 16 / 12.5).foregroundStyle(look.ghost).fixedSize()
                    } else {
                        Line(card.about, 12.5, leading: 16 / 12.5).foregroundStyle(look.ghost)
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            // Where the buttons are.
            Color.clear.frame(width: CGFloat(card.canEdit ? 28 : 0) + CGFloat(card.canDelete ? 28 : 0), height: 1)
        }
        .padding(EdgeInsets(top: 9, leading: 8, bottom: 9, trailing: 10))
        .frame(minHeight: 52)
        .contentShape(Rectangle())
    }

    private func word(_ tag: String) -> some View {
        let (color, wash) = tone
        return Line(tag, 11, .medium, spacing: 0.01)
            .foregroundStyle(color)
            .padding(.horizontal, 7)
            .frame(height: 18)
            .background(box(6).fill(wash))
            .fixedSize()
            .help(card.kind == .note ? "Saved by another session on this project" : "")
    }

    private var tone: (Color, Color) {
        switch card.tone {
        case .plain: (look.dim, look.ink(0.07))
        case .amber: (rgb(look.isDark ? 0xe0b367 : 0x9a6a12), rgb(0xe0b367, 0.12))
        case .blue: (rgb(look.isDark ? 0x8fb3ff : 0x2f62c8), rgb(0x6ea0ff, 0.12))
        case .green: (rgb(look.isDark ? 0x73c991 : 0x2f8a52), rgb(0x73c991, 0.12))
        }
    }

    private var actions: some View {
        let asks = memories.asks == card.key
        let red = rgb(0xe5735f)
        return HStack(spacing: 2) {
            if card.canEdit {
                Press("Edit", radius: 7, hint: "Edit") {
                    memories.write(card)
                } content: { isHovered in
                    Icon(.pencil, 12.5)
                        .foregroundStyle(isHovered ? look.high : look.dim)
                        .frame(width: 26, height: 26)
                        .background(box(7).fill(look.ink(isHovered ? 0.09 : 0)))
                }
            }
            if card.canDelete {
                Press("Delete", radius: 7, hint: asks ? "Click again to delete" : "Delete") {
                    memories.delete(card)
                } content: { isHovered in
                    HStack(spacing: 5) {
                        Icon(.trash, 13)
                        if asks { Line("Delete", 11.5, .medium) }
                    }
                    .foregroundStyle(asks ? red : isHovered ? look.high : look.dim)
                    .padding(.horizontal, 6)
                    .frame(minWidth: 26)
                    .frame(height: 26)
                    .background(box(7).fill(asks ? red.opacity(0.14) : look.ink(isHovered ? 0.09 : 0)))
                }
            }
        }
        .fixedSize()
        .opacity(isHovered || asks ? 1 : 0)
        .moves(Motion.Easing.ease.animation(0.12), with: isHovered || asks)
    }

    // MARK: What it says

    private var text: some View {
        VStack(alignment: .leading, spacing: 10) {
            if card.kind == .note {
                RichText(
                    content: RichContent(card.text, 13, TextLook(color: look.med), leading: 1.6), isOnSurface: false
                )
            } else {
                AtMost(height: 420) {
                    Whole(flows: [markdown(card.text.isEmpty ? "_Empty_" : card.text, look, .kept)])
                }
            }
            if let under = card.under {
                Line(under, 11, isCode: true, leading: 1.5).foregroundStyle(look.ghost)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// A title and a note, or the text of a file.
private struct MemoryEditorView: View {
    let memories: MemoriesModel
    @Bindable var editor: MemoryEditor

    @FocusState private var isInTitle: Bool
    @Environment(\.look) private var look

    private var isNote: Bool { editor.kind == .note }
    private var isCode: Bool { editor.kind == .instructions }
    private var line: CGFloat { isCode ? 19.2 : 20.15 }

    var body: some View {
        let words = memoryWords()
        VStack(spacing: 6) {
            if isNote {
                TextField("", text: $editor.title, prompt: Text(verbatim: words.titleHint).foregroundStyle(look.dim))
                    .textFieldStyle(.plain)
                    .font(.geist(13.5, .semibold))
                    .foregroundStyle(look.high)
                    .tint(look.high)
                    .focused($isInTitle)
                    .accessibilityLabel(words.titleHint)
                    .padding(.horizontal, 4)
                    .frame(height: 28)
            }
            field(words.textHint)
            HStack(spacing: 6) {
                Line("⌘↵ to save", 11.5).foregroundStyle(look.ghost)
                Spacer(minLength: 0)
                PaneButton(name: "Cancel") { memories.cancel(editor) }
                PaneButton(name: "Save", says: editor.isSaving ? "Saving…" : "Save", isPrimary: true) {
                    memories.save(editor)
                }
                .disabled(!editor.canSave)
                .opacity(editor.canSave ? 1 : 0.6)
            }
        }
        .padding(isNote ? 10 : 0)
        .background {
            if isNote {
                box(12).fill(look.theme.color.surface.sidebar)
                    .overlay(box(12).strokeBorder(look.theme.color.border.strong, lineWidth: 1))
            }
        }
        .onAppear { if isNote { isInTitle = true } }
        .onChange(of: isInTitle) { editor.hasTitle = isInTitle }
        .onDisappear { (editor.hasTitle, editor.hasText) = (false, false) }
    }

    private func field(_ hint: String) -> some View {
        let lines: CGFloat = isNote ? 4 : isCode ? 16 : 10
        let height = editor.height ?? lines * line
        return CodeArea(
            text: $editor.written, name: "Text", size: isCode ? 12 : 13, line: line, rows: nil, isCode: isCode,
            startsFocused: !isNote, color: look.high, wash: look.ink(0.2), focused: { editor.hasText = $0 }
        )
        .background(alignment: .topLeading) {
            if isNote, editor.text.isEmpty {
                Line(hint, 13, leading: 1.55).foregroundStyle(look.dim).accessibilityHidden(true)
            }
        }
        .frame(height: height)
        .padding(.horizontal, isNote ? 4 : 11)
        .padding(.vertical, isNote ? 4 : 9)
        .overlay(alignment: .bottomTrailing) {
            HeightCorner(height: $editor.height, now: height, least: isNote ? 64 : 54)
        }
        .background {
            if !isNote {
                let border = look.theme.color.border
                box(9).fill(look.ink(0.04))
                    .overlay(box(9).strokeBorder(editor.hasText ? border.strong : border.subtle, lineWidth: 1))
            }
        }
    }
}
