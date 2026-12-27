import FleetifyCore
import SwiftUI

/// The saved key and what can be done with it, or the field for one.
struct VoiceKeyView: View {
    @Bindable var key: VoiceKeyModel

    @FocusState private var isFocused: Bool
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            switch key.saved {
            case .asked: row { Color.clear.frame(height: 24) }
            case .known(let preview): if key.isEditing { asks(instead: preview) } else { kept(preview) }
            case .none: asks(instead: nil)
            }
            if let error = key.error {
                Paragraph(error, 11.5).foregroundStyle(settingsRed)
            } else if let done = key.done {
                Paragraph(done, 11.5).foregroundStyle(rgb(0x48c78e))
            }
        }
    }

    private func row(@ViewBuilder _ content: () -> some View) -> some View {
        HStack(spacing: 10) { content() }
            .padding(.vertical, 9)
            .padding(.horizontal, 12)
            .onCard(radius: 8, look.srf, line: look.line)
    }

    private func kept(_ preview: String) -> some View {
        row {
            Line(preview, 12.5, spacing: 0.04, isCode: true)
                .foregroundStyle(look.high)
                .frame(maxWidth: .infinity, alignment: .leading)
            VoiceButton("Edit") { key.edit() } content: { Line("Edit", 11.5, .medium) }
            VoiceButton("Remove", endsIt: true) { key.remove() } content: {
                Icon(.trash, 11)
                Line("Remove", 11.5, .medium)
            }
        }
    }

    private func asks(instead preview: String?) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            if let preview {
                HStack(spacing: 3) {
                    Line("Replacing", 11.5).foregroundStyle(look.dim).fixedSize()
                    Line(preview, 11.5, isCode: true).foregroundStyle(look.high)
                }
            }
            row {
                field
                save
                if key.isEditing {
                    VoiceButton("Cancel") { key.cancel() } content: { Line("Cancel", 11.5, .medium) }
                }
            }
        }
    }

    private var field: some View {
        let hint = "Paste \(key.name) API key…"
        return SecureField("", text: $key.typed, prompt: Text(verbatim: hint).foregroundStyle(look.high.opacity(0.5)))
            .textFieldStyle(.plain)
            .font(.geist(12.5))
            .foregroundStyle(look.high)
            .tint(look.high)
            .focused($isFocused)
            .onSubmit { key.save() }
            .frame(maxWidth: .infinity)
            .frame(height: 26)
            .contentShape(Rectangle())
            .onTapGesture { isFocused = true }
            .accessibilityLabel("\(key.name) API key")
            .onAppear { if key.isEditing { isFocused = true } }
    }

    private var save: some View {
        let on = Tones.Tone(text: look.theme.color.surface.card, fill: look.high, edge: look.high)
        let off = Tones.Tone(text: look.dim, fill: look.high.opacity(0), edge: look.line)
        return SettingButton("Save", Tones(key.canSave ? on : off), radius: 6, above: 3) { key.save() } content: {
            Line("Save", 12, .semibold)
        }
        .disabled(!key.canSave)
    }
}
