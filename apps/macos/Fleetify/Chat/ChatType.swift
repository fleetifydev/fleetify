import FleetifyCore
import SwiftUI

/// The sizes that a chat's text is set in, as the user wants to read it
/// (`[data-chat-style]` in `globals.css`).
struct ChatType: Equatable {
    var size: CGFloat
    /// The height of a line, of its size.
    var leading: CGFloat
    /// Below a paragraph.
    var gap: CGFloat
    /// The first three levels.
    var headings: [CGFloat]
    /// The user's own messages.
    var ownSize: CGFloat
    /// How far a bullet is below the top of its line.
    var bulletTop: CGFloat = 11
    /// A list's bullets and numbers are fainter than its text.
    var hasPaleMarks = true
    var tone = Tone.high
    var isSerif = false
    /// It is a file's own page, whose headings are set in another way.
    var isPage = false

    enum Tone { case high, soft, aside, med }

    static let clean = ChatType(
        size: Typography.Chat.Clean.size, leading: Typography.Chat.Clean.leading, gap: Typography.Chat.Clean.gap,
        headings: [Typography.Chat.Clean.h1, Typography.Chat.Clean.h2, Typography.Chat.Clean.h3],
        ownSize: Typography.Chat.Clean.ownSize
    )

    static let reading = ChatType(
        size: Typography.Chat.Reading.size, leading: Typography.Chat.Reading.leading,
        gap: Typography.Chat.Reading.gap,
        headings: [Typography.Chat.Reading.h1, Typography.Chat.Reading.h2, Typography.Chat.Reading.h3],
        ownSize: Typography.Chat.Reading.ownSize, bulletTop: 12, tone: .soft, isSerif: true
    )

    static let focused = ChatType(
        size: Typography.Chat.Focused.size, leading: Typography.Chat.Focused.leading,
        gap: Typography.Chat.Focused.gap,
        headings: [Typography.Chat.Focused.h1, Typography.Chat.Focused.h2, Typography.Chat.Focused.h3],
        ownSize: Typography.Chat.Focused.ownSize, hasPaleMarks: false
    )

    /// What an agent wrote between its steps, in a turn that is folded.
    static let slim = ChatType(
        size: 13.5, leading: 1.6, gap: 8, headings: clean.headings, ownSize: clean.ownSize, bulletTop: 8.5, tone: .med
    )

    /// An answer beside a chat.
    static let aside = ChatType(
        size: 14, leading: 1.65, gap: 14, headings: [18, 15.5, 14], ownSize: clean.ownSize, bulletTop: 9,
        hasPaleMarks: false, tone: .aside
    )

    /// A file that an agent keeps.
    static let kept = ChatType(
        size: 14, leading: 1.65, gap: 14, headings: [18, 15.5, 14], ownSize: clean.ownSize, bulletTop: 9,
        hasPaleMarks: false
    )

    /// A Markdown file's own page.
    static let page = ChatType(
        size: 13.5, leading: 1.65, gap: 10, headings: [19, 15, 13.5], ownSize: clean.ownSize, bulletTop: 9,
        hasPaleMarks: false, tone: .med, isPage: true
    )

    /// The colour of the text.
    func color(_ look: Look) -> Color {
        switch tone {
        case .high: look.high
        case .soft: look.high.opacity(0.92)
        case .aside: look.high.opacity(0.9)
        case .med: look.med
        }
    }

    /// The font of what is beside the text, such as a list's numbers.
    @MainActor var font: Font {
        guard isSerif, let family = TextFonts.serif else { return .geist(size) }
        return .custom(family, fixedSize: size)
    }
}

extension ChatStyle {
    var type: ChatType {
        switch self {
        case .reading: .reading
        case .clean: .clean
        case .focused: .focused
        }
    }

    /// How wide the messages and the composer are at most.
    var column: CGFloat {
        switch self {
        case .reading: Typography.Chat.Reading.column
        case .clean: Typography.Chat.Clean.column
        case .focused: Typography.Chat.Focused.column
        }
    }
}

extension ChatReads {
    static let usual = ChatReads(style: .clean, view: .normal)

    var opensThoughts: Bool { view == .thinking || view == .verbose }
    var opensSteps: Bool { view == .verbose }
}

private struct ChatReadsKey: EnvironmentKey {
    static let defaultValue = ChatReads.usual
}

private struct ChatTypeKey: EnvironmentKey {
    static let defaultValue = ChatType.clean
}

private struct StepsMessageKey: EnvironmentKey {
    static let defaultValue: String? = nil
}

extension EnvironmentValues {
    /// How the user wants to read the chat that this is in.
    var chatReads: ChatReads {
        get { self[ChatReadsKey.self] }
        set { self[ChatReadsKey.self] = newValue }
    }

    var chatType: ChatType {
        get { self[ChatTypeKey.self] }
        set { self[ChatTypeKey.self] = newValue }
    }

    /// The message that the steps in here are of, where that isn't the part of the
    /// page that they are in.
    var stepsMessage: String? {
        get { self[StepsMessageKey.self] }
        set { self[StepsMessageKey.self] = newValue }
    }
}
