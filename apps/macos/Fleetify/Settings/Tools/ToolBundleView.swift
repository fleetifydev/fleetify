import FleetifyCore
import SwiftUI

/// What an MCP bundle is, and what it asks for before it is installed
/// (`settings/mcpb-install-dialog.tsx`).
struct ToolBundleView: View {
    @Bindable var bundle: ToolBundleModel
    /// How high the window is.
    let window: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        ToolSheet(width: 480, window: window, below: 6, form: bundle) {
            RichText(content: RichContent(runs: title, size: 15, leading: Typography.Body.leading))
        } content: {
            if let description = bundle.description {
                Paragraph(description, 12.5, leading: 1.5).foregroundStyle(look.low).padding(.bottom, 12)
            }
            Paragraph(bundle.about, 11.5).foregroundStyle(look.dim).padding(.bottom, 14)
            ForEach(bundle.settings.indices, id: \.self) { setting($0) }
            if let error = bundle.error {
                Paragraph(error, 12).foregroundStyle(toolRed).padding(.vertical, 8)
            }
            ToolSheetButtons(says: bundle.isInstalling ? "Installing…" : "Install", form: bundle) {
                bundle.install()
            }
            .padding(.top, 10)
        }
    }

    private var title: [TextRun] {
        let name = TextRun(text: bundle.name, look: TextLook(color: look.high, weight: .semibold))
        guard let version = bundle.version else { return [name] }
        return [name, TextRun(text: " · \(version)", look: TextLook(color: look.dim))]
    }

    private func setting(_ nth: Int) -> some View {
        let setting = bundle.settings[nth]
        return ToolPart(setting.isRequired ? "\(setting.title) *" : setting.title, spacing: 0) {
            VStack(alignment: .leading, spacing: 4) {
                if setting.isYesOrNo {
                    ToolChoices(
                        name: setting.title, options: [(true, "Yes"), (false, "No")], picked: bundle.isOn(nth)
                    ) { bundle.turn(nth, on: $0) }
                } else {
                    BoxedField(
                        name: setting.title, hint: setting.hint, shape: .tool(), isSecret: setting.isSecret,
                        text: $bundle.typed[nth]
                    )
                }
                if let about = setting.about {
                    Paragraph(about, 11, leading: 1.45).foregroundStyle(look.dim)
                }
            }
        }
    }
}
