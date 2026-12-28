import FleetifyCore
import SwiftUI

/// The saved prompts, to search and to send one (`prompts-picker.tsx`). Its keys
/// are the window's.
struct PromptsDialog: View {
    let app: AppModel
    @Bindable var prompts: PromptsModel
    /// How high the window is.
    let window: CGFloat

    @FocusState private var isWriting: Bool
    @Environment(\.look) private var look

    var body: some View {
        TopSheet(name: "Saved prompts", width: 560, share: 0.7, window: window, close: prompts.close) {
            HStack(spacing: 8) {
                Icon(.search, 15).foregroundStyle(look.dim)
                TextField(
                    "", text: $prompts.typed,
                    prompt: Text(verbatim: "Search prompts by name…").foregroundStyle(look.ghost)
                )
                .textFieldStyle(.plain)
                .font(.geist(14))
                .foregroundStyle(look.high)
                .tint(look.high)
                .focused($isWriting)
                .accessibilityLabel("Search prompts by name")
                CloseSheet(close: prompts.close)
            }
            .padding(.horizontal, 12)
            .frame(height: 41)
            look.line.frame(height: 1)
            ScrollViewReader { place in
                AtMost(height: TopSheet<EmptyView>.room(window, share: 0.7, under: 42)) {
                    VStack(alignment: .leading, spacing: 0) {
                        if let says = prompts.look.says {
                            Paragraph(says, 12.5)
                                .foregroundStyle(look.low)
                                .multilineTextAlignment(.center)
                                .frame(maxWidth: .infinity)
                                .padding(.vertical, 28)
                                .padding(.horizontal, 16)
                        }
                        ForEach(Array(prompts.look.rows.enumerated()), id: \.element.id) { nth, row in
                            PromptLine(row: row, isOn: prompts.look.on == UInt32(nth)) {
                                prompts.point(at: nth)
                                prompts.send()
                            }
                            .onContinuousHover { phase in
                                if case .active = phase { prompts.point(at: nth) }
                            }
                            .id(row.id)
                        }
                    }
                    .padding(6)
                }
                .onChange(of: prompts.reveals) {
                    let (rows, on) = (prompts.look.rows, Int(prompts.look.on))
                    if rows.indices.contains(on) { place.scrollTo(rows[on].id) }
                }
            }
        }
        .task { await prompts.read() }
        .onAppear { takeKeyboard() }
        .onChange(of: app.dialog == nil) {
            if app.dialog == nil { takeKeyboard() }
        }
    }

    /// Not at once: what had it is turned off just now, and would take it along.
    private func takeKeyboard() {
        isWriting = false
        Task { isWriting = true }
    }
}

private struct PromptLine: View {
    let row: PromptRow
    let isOn: Bool
    let send: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(row.name, radius: 8, action: send) { _ in
            HStack(alignment: .top, spacing: 9) {
                Icon(.fileText, 14).foregroundStyle(look.dim).padding(.top, 2)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 8) {
                        Line(row.name, 13, .medium).foregroundStyle(look.high)
                        Line(row.slug, 10.5, isCode: true).foregroundStyle(look.ghost).fixedSize()
                        Line(row.badge, 9.5, .bold, spacing: 0.04)
                            .foregroundStyle(look.med)
                            .padding(.vertical, 1)
                            .padding(.horizontal, 5)
                            .background(box(4).fill(look.srf))
                            .fixedSize()
                    }
                    if let about = row.about {
                        Line(about, 11.5).foregroundStyle(look.dim)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.vertical, 8)
            .padding(.horizontal, 10)
            .background(box(8).fill(isOn ? look.srf : .clear))
        }
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }
}
