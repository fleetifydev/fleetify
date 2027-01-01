import AppKit
import FleetifyCore
import SwiftUI

extension View {
    /// Puts this on a surface with a line around it, which takes a point of room
    /// at each side as CSS's `border` does.
    func onCard(radius: CGFloat, _ fill: Color, line: Color) -> some View {
        padding(1)
            .background(box(radius).fill(fill).allowsHitTesting(false))
            .clipShape(box(radius))
            .overlay(box(radius).strokeBorder(line, lineWidth: 1).allowsHitTesting(false))
    }

    /// Has it fade in as `.fade-in` does.
    func fadesIn() -> some View {
        comesIn(Motion.Easing.ease.animation(0.12), from: CGSize(width: 0, height: 3))
    }

    /// Tells whether the pointer is over this, also between what it holds.
    func hovers(_ isHovered: Binding<Bool>) -> some View {
        background(HoverArea(isHovered: isHovered))
    }
}

/// Opens a page on the web, or a mail to write, and says so if `address` leads to
/// neither. Every address that the app opens comes through here: it is not the user's
/// own, and another scheme could start a program. False where nothing opens, which
/// whoever passes `tells: false` says themselves.
@MainActor
@discardableResult
func openPage(_ address: String, tells: Bool = true) -> Bool {
    switch linkToOpen(address: address) {
    case .at(let address):
        guard let url = URL(string: address) else { return false }
        return NSWorkspace.shared.open(url)
    case .refused(let why):
        if tells { AppModel.inWindow?.tell("Couldn't open the link", why) }
        return false
    }
}

/// A line of text on the web: `Words` with the height that CSS gives it.
struct Line: View {
    let text: String
    let size: CGFloat
    var weight = Font.Weight.regular
    var spacing: CGFloat = 0
    var isCode = false
    var leading: CGFloat = Typography.Body.leading

    init(
        _ text: String,
        _ size: CGFloat,
        _ weight: Font.Weight = .regular,
        spacing: CGFloat = 0,
        isCode: Bool = false,
        leading: CGFloat = Typography.Body.leading
    ) {
        self.text = text
        self.size = size
        self.weight = weight
        self.spacing = spacing
        self.isCode = isCode
        self.leading = leading
    }

    var body: some View {
        Text(verbatim: text)
            .font(isCode ? .code(size, weight) : .geist(size, weight))
            .tracking(spacing * size)
            .lineLimit(1)
            .truncationMode(.tail)
            .frame(height: size * leading)
    }
}

/// A picture at its own size, or as large as its place lets it be.
struct Picture: View {
    let picture: NSImage
    let says: String
    let most: CGFloat?
    let radius: CGFloat

    init(_ picture: NSImage, says: String = "", most: CGFloat? = nil, radius: CGFloat = 0) {
        self.picture = picture
        self.says = says
        self.most = most
        self.radius = radius
    }

    var body: some View {
        Within(size: picture.size, most: most) {
            Image(nsImage: picture)
                .resizable()
                .interpolation(.high)
                .clipShape(box(radius))
                .accessibilityLabel(says.isEmpty ? "Image" : says)
        }
    }
}

/// Gives a picture the room it needs in its own proportions, and not more than
/// there is.
private struct Within: Layout {
    let size: CGSize
    let most: CGFloat?

    func sizeThatFits(proposal: ProposedViewSize, subviews _: Subviews, cache _: inout ()) -> CGSize {
        var scale: CGFloat = 1
        if let width = proposal.width, width.isFinite { scale = min(scale, max(width, 1) / size.width) }
        if let most { scale = min(scale, most / size.height) }
        return CGSize(width: size.width * scale, height: size.height * scale)
    }

    func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache _: inout ()) {
        subviews.first?.place(at: bounds.origin, proposal: ProposedViewSize(bounds.size))
    }
}

// MARK: Small buttons

/// How a small button of a message or a card looks.
struct SmallLook {
    /// Behind it, under the pointer.
    var hovered: Color
    var rest: Color
    var under: Color
    var radius: CGFloat = 4
    var stroke: CGFloat = 2
    /// How long it says that it did what it does.
    var stays = 1.6

    /// In the head of a card.
    static func ofCard(_ look: Look) -> SmallLook {
        SmallLook(hovered: look.srf, rest: look.ghost, under: look.med)
    }

    /// Below a message.
    static func ofMessage(_ look: Look) -> SmallLook {
        SmallLook(hovered: look.srf2, rest: look.dim, under: look.high, radius: 5, stroke: 1.75, stays: 2)
    }
}

private struct SmallButton: View {
    let name: String
    let icon: Glyph
    let stroke: CGFloat
    /// What it does is done.
    let isDone: Bool
    let fades: Double
    let style: SmallLook
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(name, radius: style.radius, hint: name, action: action) { isHovered in
            Icon(icon, 12, stroke: stroke)
                .foregroundStyle(isHovered ? style.under : isDone ? look.high : style.rest)
                .frame(width: 22, height: 22)
                .background(box(style.radius).fill(style.hovered.opacity(isHovered ? 1 : 0)))
                .moves(Motion.Easing.ease.animation(fades), with: isHovered)
        }
    }
}

/// A small button that copies `text` (`CopyIconOnly`).
struct CopyButton: View {
    let text: String
    var style: SmallLook?

    @State private var copied = 0
    @State private var isCopied = false
    @Environment(\.look) private var look

    var body: some View {
        let style = style ?? .ofCard(look)
        SmallButton(
            name: isCopied ? "Copied" : "Copy",
            icon: isCopied ? .check : .copy,
            stroke: isCopied ? 2 : style.stroke,
            isDone: isCopied,
            fades: 0.1,
            style: style
        ) {
            copyToPasteboard(text)
            isCopied = true
            copied += 1
        }
        .task(id: copied) {
            guard isCopied, await rest(style.stays) else { return }
            isCopied = false
        }
    }
}

/// Keeps a message in the memory of its project.
struct SaveButton: View {
    let text: String

    private enum Saving { case not, now, done }

    @State private var saving = Saving.not
    @Environment(\.look) private var look
    @Environment(ChatModel.self) private var chat

    var body: some View {
        let isSaved = saving == .done
        let style = SmallLook.ofMessage(look)
        SmallButton(
            name: isSaved ? "Saved to memory" : "Save to memory",
            icon: isSaved ? .bookmarkCheck : .bookmark,
            stroke: style.stroke,
            isDone: isSaved,
            fades: 0.12,
            style: style
        ) {
            guard saving != .now else { return }
            saving = .now
            Task {
                saving = await chat.core.remember(text: text) ? .done : .not
            }
        }
        .task(id: isSaved) {
            guard isSaved, await rest(2.4) else { return }
            saving = .not
        }
    }
}

/// Waits so many seconds. False when that was cut short.
func rest(_ seconds: Double) async -> Bool {
    (try? await Task.sleep(for: .seconds(seconds))) != nil
}

// MARK: The pointer

/// Hears of the pointer over its place, whatever lies over it, and leaves every
/// press to that.
private struct HoverArea: NSViewRepresentable {
    @Binding var isHovered: Bool

    func makeNSView(context _: Context) -> HoverAreaView { HoverAreaView() }

    func updateNSView(_ view: HoverAreaView, context _: Context) {
        view.tell = { isHovered = $0 }
    }
}

private final class HoverAreaView: NSView {
    var tell: (Bool) -> Void = { _ in }
    private var isOver = false

    init() {
        super.init(frame: .zero)
        // Else what is tracked reaches past its place.
        clipsToBounds = true
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("made in code only") }

    override func hitTest(_: NSPoint) -> NSView? { nil }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        tracksOnce([.mouseEnteredAndExited, .activeInKeyWindow])
        // Scrolled away from under the pointer, it may not hear that it left.
        if isOver, !isUnderPointer { Task { if !isUnderPointer { change(to: false) } } }
    }

    override func mouseEntered(with _: NSEvent) { change(to: true) }

    override func mouseExited(with _: NSEvent) { change(to: false) }

    private func change(to isOver: Bool) {
        guard isOver != self.isOver else { return }
        self.isOver = isOver
        tell(isOver)
    }
}
