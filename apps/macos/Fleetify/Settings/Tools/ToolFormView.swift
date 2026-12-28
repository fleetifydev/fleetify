import FleetifyCore
import SwiftUI

/// What an MCP server is added or changed with, over the settings
/// (`settings/mcp-edit-dialog.tsx`).
struct ToolFormView: View {
    @Bindable var form: ToolFormModel
    /// How high the window is.
    let window: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        ToolSheet(width: 520, window: window, below: 12, form: form) {
            Line(form.isNew ? "Add MCP server" : "Edit MCP server", 15, .semibold)
        } content: {
            name
            ToolPart("Type") {
                ToolChoices(name: "Type", options: form.kinds.map { ($0.kind, $0.name) }, picked: form.kind) {
                    form.kind = $0
                }
            }
            if form.kind == .stdio {
                field("Command", "npx", $form.command)
                args
                pairs("Env")
            } else {
                field("URL", address, $form.url)
                pairs("Headers")
                signIn
            }
            if !form.tools.isEmpty { tools }
            ToolPart("Status") {
                ToolChoices(name: "Status", options: [(true, "On"), (false, "Off")], picked: form.isOn) {
                    form.isOn = $0
                }
            }
            if let error = form.error {
                ErrorBox(why: error, beside: 10, color: toolRed).padding(.vertical, 10)
            }
            ToolSheetButtons(says: form.isSaving ? "Saving…" : form.isNew ? "Add" : "Save", form: form) {
                form.save()
            }
            .padding(.top, 14)
        }
    }

    private func field(
        _ name: String,
        _ hint: String,
        _ text: Binding<String>,
        isCode: Bool = false,
        isSecret: Bool = false
    ) -> some View {
        ToolPart(name) {
            BoxedField(name: name, hint: hint, shape: .tool(isCode: isCode), isSecret: isSecret, text: text)
        }
    }

    /// The name of a saved one stays.
    @ViewBuilder private var name: some View {
        if form.isNew {
            field("Name", "filesystem", $form.name)
        } else {
            ToolPart("Name") {
                Line(form.name, 13)
                    .foregroundStyle(look.high)
                    .padding(.vertical, 7)
                    .padding(.horizontal, 10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .onCard(radius: 7, look.srf, line: look.line)
            }
        }
    }

    /// An address like the one that a server of this kind has.
    private var address: String {
        form.kind == .ws ? "wss://mcp.example.com/ws" : "https://mcp.example.com/mcp"
    }

    private var args: some View {
        let name = "Args (one per line)"
        return ToolPart(name) {
            CodeArea(
                text: $form.openArgs, name: name, size: 13, line: 19.5, startsFocused: false,
                color: look.high, wash: look.ink(0.2)
            )
            .stretches(from: 58.5, line: 19.5, EdgeInsets(top: 7, leading: 10, bottom: 7, trailing: 10))
            .onCard(radius: 7, look.srf, line: look.line)
            // It stands on a line of text there.
            .padding(.bottom, 5.5)
        }
    }

    private func pairs(_ name: String) -> some View {
        ToolPart(name) {
            VStack(alignment: .leading, spacing: 6) {
                ForEach(form.pairs) { pair in
                    PairRow(pair: pair) { form.remove(pair) }
                }
                ToolButton("Add to \(name)", .outline(look)) {
                    form.addPair()
                } content: {
                    Line("+ add", 12)
                }
            }
        }
    }

    /// How the app signs in to the server.
    @ViewBuilder private var signIn: some View {
        let isOwn = form.signIn == .ownClient
        ToolPart("Sign-in") {
            VStack(alignment: .leading, spacing: 6) {
                ToolChoices(
                    name: "Sign-in", options: [(.automatic, "Automatic"), (.ownClient, "My own OAuth client")],
                    picked: form.signIn
                ) { form.signIn = $0 }
                Paragraph(
                    isOwn
                        ? "For servers that need a client you registered with their authorization server."
                        : """
                        Fleetify finds the server's sign-in and registers itself, or uses the headers below.
                        """,
                    11.5, leading: 1.5
                )
                .foregroundStyle(look.dim)
            }
        }
        if isOwn {
            field("Client ID", "", $form.clientId)
            field("Client secret (if the client has one)", "", $form.clientSecret, isSecret: true)
            field(
                "Authorization server metadata URL",
                "https://auth.example.com/.well-known/oauth-authorization-server", $form.metadataUrl
            )
        }
        field(
            "Headers helper (optional)", "a command that prints a JSON object of headers", $form.helper, isCode: true
        )
    }

    /// The tools that the server is known to have, to let run without asking.
    private var tools: some View {
        ToolPart("Run without asking") {
            Wrapped(gap: 6) {
                ForEach(form.tools, id: \.name) { tool in
                    let isOn = form.unasked.contains(tool.name)
                    let style = ToolButton<Line>.Style(
                        text: isOn ? look.high : look.low, fill: isOn ? look.srf2 : .clear, edge: look.line, above: 4,
                        beside: 9, radius: 6
                    )
                    ToolButton(tool.name, style, hint: tool.about) {
                        form.turn(tool: tool.name)
                    } content: {
                        Line(tool.name, 11.5, isCode: true)
                    }
                    .accessibilityAddTraits(isOn ? .isSelected : [])
                }
            }
        }
    }
}

/// A name with its value, and the button that takes both away.
private struct PairRow: View {
    @Bindable var pair: ToolFormModel.Pair
    let remove: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        OneToTwo(gap: 6) {
            BoxedField(name: "Name", hint: "KEY", shape: .tool(), text: $pair.name)
            BoxedField(name: "Value", hint: "value", shape: .tool(), text: $pair.value)
            ToolButton("Remove", .outline(look, above: 4, beside: 10), action: remove) { Line("×", 12) }
        }
    }
}

/// Three things in a row. The last is as wide as it is, and the second takes
/// twice as much of the rest as the first.
private struct OneToTwo: Layout {
    let gap: CGFloat

    private func widths(_ whole: CGFloat, _ subviews: Subviews) -> [CGFloat] {
        let last = subviews[2].sizeThatFits(.unspecified).width
        let part = max(0, whole - last - 2 * gap) / 3
        return [part, 2 * part, last]
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache _: inout ()) -> CGSize {
        let width = proposal.width ?? 0
        let heights = zip(subviews, widths(width, subviews)).map {
            $0.sizeThatFits(ProposedViewSize(width: $1, height: nil)).height
        }
        return CGSize(width: width, height: heights.max() ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache _: inout ()) {
        var x = bounds.minX
        for (view, width) in zip(subviews, widths(bounds.width, subviews)) {
            view.place(
                at: CGPoint(x: x, y: bounds.midY), anchor: .leading,
                proposal: ProposedViewSize(width: width, height: nil)
            )
            x += width + gap
        }
    }
}
