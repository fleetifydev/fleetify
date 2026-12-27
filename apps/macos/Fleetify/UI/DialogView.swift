import SwiftUI

/// A question over the window, or over a page (`ui/confirm-dialog.tsx`). Return agrees and
/// Escape cancels, which the window's keys see to.
struct DialogView: View {
    @Bindable var dialog: Dialog
    let agreed: @MainActor () -> Void
    let cancelled: @MainActor () -> Void

    @FocusState private var focus: Dialog.Part?
    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            Color.black.opacity(0.55)
                .contentShape(Rectangle())
                // Beside a question of ssh's it doesn't throw away what was typed.
                .onTapGesture { if dialog.ssh == nil { cancelled() } }
                .comesIn(Motion.Easing.easeOut.animation(0.16))
                .accessibilityHidden(true)
            panel
                .padding(20)
                .comesIn(Motion.Easing.arrive.animation(0.22), from: CGSize(width: 0, height: 8))
        }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        .onAppear {
            focus = dialog.firstFocus
            if let selected = dialog.selected { select(selected) }
        }
        .onChange(of: focus) { if dialog.focus != focus { dialog.focus = focus } }
        .onChange(of: dialog.focus) { if focus != dialog.focus { focus = dialog.focus } }
    }

    /// Selects the start of what is in the field, once the keyboard is there.
    private func select(_ start: String) {
        Task {
            try? await Task.sleep(for: .milliseconds(50))
            let field = NSApplication.shared.keyWindow?.firstResponder as? NSTextView
            guard let field, field.string.hasPrefix(start) else { return }
            field.setSelectedRange(NSRange(location: 0, length: (start as NSString).length))
        }
    }

    private var panel: some View {
        VStack(alignment: .leading, spacing: 0) {
            if dialog.warnings.isEmpty {
                Paragraph(dialog.title, 14, .semibold, spacing: -0.005, leading: 1.3).foregroundStyle(look.high)
            } else {
                warning
            }
            if let message = dialog.message {
                Paragraph(message, 12).foregroundStyle(look.dim).padding(.top, 6)
            }
            if let key = dialog.ssh?.key { self.key(key) }
            if dialog.hasField { field }
            if let problem = dialog.problem {
                Paragraph(problem, 11.5).foregroundStyle(rgb(0xfca5a5)).padding(.top, 6)
            }
            if let note = dialog.ssh?.note {
                Paragraph(note, 11.5).foregroundStyle(look.dim).padding(.top, 10)
            }
            HStack(spacing: 6) {
                Spacer(minLength: 0)
                if !dialog.isNotice {
                    let color = isWarning ? look.high : look.med
                    button(dialog.cancel, color, Color.clear, Color.clear, look.theme.color.border.sidebar) {
                        cancelled()
                    }
                    .focused($focus, equals: .cancel)
                }
                agree.focused($focus, equals: .agree)
            }
            .padding(.top, 18)
        }
        .padding(18)
        .frame(maxWidth: (isWarning ? 440 : 380) - 2, alignment: .leading)
        .padding(1)
        .background(box(12).fill(look.theme.color.surface.sidebar))
        .overlay(box(12).strokeBorder(edge, lineWidth: 1).allowsHitTesting(false))
        .shadows(isWarning ? Self.warningShadow : look.theme.shadow.confirm, radius: 12)
        // A press on the panel isn't one on what is around it.
        .contentShape(box(12))
        .onTapGesture {}
    }

    private var isWarning: Bool { !dialog.warnings.isEmpty }

    private var edge: Color { isWarning ? rgb(Self.red, 0.45) : look.theme.color.border.sidebar }

    /// A warning's own red (`settings/general/permissions-card.tsx`).
    private static let red: UInt32 = 0xe5534b
    private static let warningShadow = [TokenShadow(.black.opacity(0.45), y: 20, blur: 50)]

    /// What the user is warned of, under its title.
    @ViewBuilder private var warning: some View {
        HStack(spacing: 8) {
            Icon(.triangleAlert, 15)
            Line(dialog.title, 14, .semibold)
        }
        .foregroundStyle(rgb(0xf07168))
        VStack(alignment: .leading, spacing: 8) {
            ForEach(dialog.warnings, id: \.self) { Paragraph($0, 12.5, leading: 1.55) }
        }
        .foregroundStyle(look.med)
        .padding(.top, 10)
    }

    @ViewBuilder private var agree: some View {
        if isWarning {
            button(dialog.agree, rgb(0xf08c84), rgb(Self.red, 0.16), rgb(Self.red, 0.16), rgb(Self.red, 0.4)) {
                agreed()
            }
        } else if dialog.isDestructive {
            let red: UInt32 = 0xf87171
            button(dialog.agree, rgb(0xfca5a5), rgb(red, 0x29 / 255), rgb(red, 0x38 / 255), rgb(red, 0x59 / 255)) {
                agreed()
            }
        } else {
            let color = look.theme.color
            button(dialog.agree, look.high, color.surface.active, color.surface.active, color.border.sidebar) {
                agreed()
            }
        }
    }

    /// What a server is known by.
    private func key(_ key: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            if let name = dialog.ssh?.keyName { Line(name, 11).foregroundStyle(look.dim) }
            RichText(content: RichContent(key, 11.5, TextLook(color: look.high, isCode: true), wrap: .letters))
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, 8)
        .padding(.horizontal, 10)
        .onCard(radius: 7, look.theme.color.surface.hover, line: look.theme.color.border.sidebar)
        .padding(.top, 12)
    }

    private var field: some View {
        // ssh's is a little higher, and less round.
        let radius: CGFloat = dialog.ssh == nil ? 8 : 7
        return typed
            .textFieldStyle(.plain)
            .font(.geist(12.5))
            .foregroundStyle(look.high)
            .focused($focus, equals: .field)
            .frame(height: 12.5 * Typography.Body.leading)
            .padding(.vertical, dialog.ssh == nil ? 6 : 8)
            .padding(.horizontal, 11)
            .background(box(radius).fill(look.theme.color.surface.hover))
            .overlay(box(radius).strokeBorder(look.theme.color.border.sidebar, lineWidth: 1).allowsHitTesting(false))
            .padding(.top, 12)
            .accessibilityLabel(dialog.title)
    }

    @ViewBuilder private var typed: some View {
        if dialog.ssh?.isSecret == true {
            SecureField("", text: $dialog.typed)
        } else {
            TextField("", text: $dialog.typed)
        }
    }

    private func button(
        _ name: String,
        _ color: Color,
        _ fill: Color,
        _ hovered: Color,
        _ border: Color,
        action: @escaping @MainActor () -> Void
    ) -> some View {
        Press(name, radius: 7, action: action) { isHovered in
            Words(name, 11.5, .medium)
                .foregroundStyle(color)
                .padding(.horizontal, 11)
                .frame(height: isWarning ? 27 : 26)
                .background(box(7).fill(isHovered ? hovered : fill))
                .overlay(box(7).strokeBorder(border, lineWidth: 1))
        }
        .fixedSize()
    }
}
