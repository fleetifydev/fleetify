import SwiftUI

/// A question over the whole window (`ui/confirm-dialog.tsx`). Return agrees and
/// Escape cancels, which the window's keys see to.
struct DialogView: View {
    let model: AppModel
    @Bindable var dialog: Dialog

    @FocusState private var focus: Dialog.Part?
    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            Color.black.opacity(0.55)
                .contentShape(Rectangle())
                .onTapGesture { model.cancelDialog() }
                .comesIn(Motion.Easing.easeOut.animation(0.16))
                .accessibilityHidden(true)
            panel
                .padding(20)
                .comesIn(Motion.Easing.arrive.animation(0.22), from: CGSize(width: 0, height: 8))
        }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        .onAppear { focus = dialog.firstFocus }
        .onChange(of: focus) { if dialog.focus != focus { dialog.focus = focus } }
        .onChange(of: dialog.focus) { if focus != dialog.focus { focus = dialog.focus } }
    }

    private var panel: some View {
        VStack(alignment: .leading, spacing: 0) {
            Paragraph(dialog.title, 14, .semibold, spacing: -0.005, leading: 1.3).foregroundStyle(look.high)
            if let message = dialog.message {
                Paragraph(message, 12).foregroundStyle(look.dim).padding(.top, 6)
            }
            if dialog.hasField { field }
            HStack(spacing: 6) {
                Spacer(minLength: 0)
                if !dialog.isNotice {
                    button("Cancel", look.med, Color.clear, Color.clear, look.theme.color.border.sidebar) {
                        model.cancelDialog()
                    }
                    .focused($focus, equals: .cancel)
                }
                agree.focused($focus, equals: .agree)
            }
            .padding(.top, 18)
        }
        .padding(18)
        .frame(maxWidth: 380 - 2, alignment: .leading)
        .padding(1)
        .background(box(12).fill(look.theme.color.surface.sidebar))
        .overlay(box(12).strokeBorder(look.theme.color.border.sidebar, lineWidth: 1).allowsHitTesting(false))
        .shadows(look.theme.shadow.confirm, radius: 12)
        // A press on the panel isn't one on what is around it.
        .contentShape(box(12))
        .onTapGesture {}
    }

    @ViewBuilder private var agree: some View {
        if dialog.isDestructive {
            let red: UInt32 = 0xf87171
            button(dialog.agree, rgb(0xfca5a5), rgb(red, 0x29 / 255), rgb(red, 0x38 / 255), rgb(red, 0x59 / 255)) {
                model.agree()
            }
        } else {
            let color = look.theme.color
            button(dialog.agree, look.high, color.surface.active, color.surface.active, color.border.sidebar) {
                model.agree()
            }
        }
    }

    private var field: some View {
        TextField("", text: $dialog.typed)
            .textFieldStyle(.plain)
            .font(.geist(12.5))
            .foregroundStyle(look.high)
            .focused($focus, equals: .field)
            .frame(height: 12.5 * Typography.Body.leading)
            .padding(.vertical, 6)
            .padding(.horizontal, 11)
            .background(box(8).fill(look.theme.color.surface.hover))
            .overlay(box(8).strokeBorder(look.theme.color.border.sidebar, lineWidth: 1).allowsHitTesting(false))
            .padding(.top, 12)
            .accessibilityLabel(dialog.title)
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
                .frame(height: 26)
                .background(box(7).fill(isHovered ? hovered : fill))
                .overlay(box(7).strokeBorder(border, lineWidth: 1))
        }
        .fixedSize()
    }
}
