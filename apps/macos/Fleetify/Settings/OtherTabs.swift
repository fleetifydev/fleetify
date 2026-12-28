import FleetifyCore
import SwiftUI

/// Settings → Plugins, which leads to the plugins' own page.
struct PluginsTab: View {
    let app: AppModel

    @Environment(\.look) private var look

    var body: some View {
        SettingHeading("Plugins")
        SettingCard {
            SettingRow(
                "Browse plugins", "Discover agents, tools, and rule packs published by the community."
            ) {
                lead("Open")
            }
            SettingRow(
                "Installed plugins",
                "Manage what you've installed. Switch to the Installed tab inside Plugins.", isLast: true
            ) {
                lead("Manage")
            }
        }
    }

    private func lead(_ name: String) -> some View {
        SettingButton(name, .ghost(look)) { app.leave(for: .plugins) } content: {
            Line(name, 12.5, .medium)
            Icon(.arrowUpRight, 11)
        }
    }
}

// MARK: Rules

/// Settings → Rules: `FLEET.md`, and the files that each agent reads itself.
struct RulesTab: View {
    @Bindable var rules: RulesModel

    private static let files = [
        (
            "AGENTS.md",
            """
            The cross-tool standard. Read by Codex, Kimi, OpenCode, and Antigravity (CLAUDE.md / GEMINI.md fall back \
            to it).
            """
        ),
        ("CLAUDE.md", "Claude Code's file. Read at the project root, nested dirs, and ~/.claude/CLAUDE.md."),
        ("GEMINI.md", "Gemini CLI's file. Read at the project root and ~/.gemini/GEMINI.md."),
        (
            ".github/copilot-instructions.md",
            """
            GitHub Copilot's repo-wide file. Path-specific rules go in .github/instructions/*.instructions.md with an \
            applyTo glob.
            """
        ),
    ]

    @Environment(\.look) private var look

    var body: some View {
        SettingHeading("Fleet rules")
        SettingIntro(
            .strong("FLEET.md"),
            .plain(
                """
                 holds your general rules for Fleet itself — the orchestration layer that routes, dispatches, and \
                coordinates your agents. It lives at \

                """
            ),
            .code("~/.fleetify/FLEET.md"), .plain(" and applies across every project. Edit it right here.")
        )
        SettingCard {
            VStack(alignment: .leading, spacing: 6) {
                head
                if rules.draft == nil { preview } else { editor }
            }
            .settingRow(isLast: true)
        }
        SettingHeading("Per-agent rule files")
        SettingIntro(
            .plain(
                """
                Each CLI agent also reads its own rule file from the project (or your home dir). Drop one at the \
                project root and every run inside that folder picks it up automatically — or author them \
                per-provider, global or per-folder, from \

                """
            ),
            .strong("Library → Rules"), .plain(".")
        )
        SettingCard {
            ForEach(Self.files, id: \.0) { name, about in
                SettingRow(name, about, isLast: name == Self.files.last?.0) { SettingValue("Auto-detected") }
            }
        }
    }

    /// The file's name, and the way to change it.
    private var head: some View {
        HStack(spacing: 8) {
            Icon(.fileText, 14).foregroundStyle(look.dim)
            Line("FLEET.md", 13, .semibold, isCode: true).foregroundStyle(look.high).fixedSize()
            Line("~/.fleetify/FLEET.md", 11, isCode: true).foregroundStyle(look.ghost)
            Spacer(minLength: 0)
            if let saved = rules.saved, rules.draft == nil {
                let name = isBlank(saved) ? "Add rules" : "Edit"
                let tones = Tones(
                    Tones.Tone(text: look.med, fill: look.srf2.opacity(0), edge: look.line),
                    hovered: Tones.Tone(text: look.high, fill: look.srf2, edge: look.line)
                )
                SettingButton(name, tones, radius: 6, beside: 10, above: 3) { rules.edit() } content: {
                    Icon(.pencil, 12)
                    Line(name, 12, .medium)
                }
            }
        }
    }

    private func isBlank(_ text: String) -> Bool { text.allSatisfy(\.isWhitespace) }

    /// What the file says.
    @ViewBuilder private var preview: some View {
        if rules.hasFailed {
            FailedRow(why: "Couldn't read FLEET.md.") { rules.read() }
        } else if let saved = rules.saved {
            if isBlank(saved) {
                quiet(
                    """
                    No Fleet rules yet — add general instructions for how Fleet should orchestrate your agents.
                    """
                )
            } else {
                // The end of the last line starts none.
                let shown = saved.hasSuffix("\n") ? String(saved.unicodeScalars.dropLast()) : saved
                AtMost(height: 220) {
                    RichText(content: RichContent(shown, 12.5, TextLook(color: look.med, isCode: true), leading: 1.55))
                        .padding(.vertical, 10)
                        .padding(.horizontal, 12)
                        .selectsTexts()
                }
                .background(box(8).fill(look.srf))
                .clipShape(box(8))
            }
        } else {
            quiet("Loading…")
        }
    }

    private func quiet(_ text: String) -> some View {
        Paragraph(text, 12.5).foregroundStyle(look.dim)
    }

    /// The field, and what is done with what is in it.
    @ViewBuilder private var editor: some View {
        let line = 12.5 * 1.55
        CodeArea(
            text: $rules.draft, name: "FLEET.md", size: 12.5, line: line, color: look.high,
            wash: look.theme.color.selection.normal
        )
        .background(alignment: .topLeading) {
            if rules.draft?.isEmpty == true {
                Text(verbatim: "e.g. Always summarize what each agent did before dispatching the next task.")
                    .font(.code(12.5))
                    .foregroundStyle(look.dim)
                    .padding(.top, 2)
            }
        }
        .stretches(from: 10 * line, line: line, EdgeInsets(top: 10, leading: 12, bottom: 10, trailing: 12))
        .onCard(radius: 8, look.srf, line: look.line)
        if let error = rules.error { Paragraph(error, 11.5).foregroundStyle(settingsRed) }
        HStack(spacing: 8) {
            Spacer(minLength: 0)
            SettingButton("Cancel", .still(look), beside: 14) { rules.cancel() } content: {
                Line("Cancel", 12.5, .medium)
            }
            // This one has no line around it.
            let off = Tones(Tones.Tone(text: look.dim, fill: look.srf2, edge: .clear))
            SettingButton("Save", rules.canSave ? .primary(look) : off, beside: 13, above: 5) { rules.save() } content: {
                Line(rules.isSaving ? "Saving…" : "Save", 12.5, .semibold)
            }
            .disabled(!rules.canSave)
        }
    }
}

// MARK: Diagnostics

/// Settings → Diagnostics: what support asks for when something goes wrong.
struct DiagnosticsTab: View {
    let diagnostics: DiagnosticsModel

    private static let width: CGFloat = 540

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 22) {
            VStack(alignment: .leading, spacing: 4) {
                Line("Logs & diagnostics", 14, .semibold).foregroundStyle(look.high)
                Paragraph(
                    """
                    Fleetify keeps the last 30 days of logs locally on your machine — tokens, API keys, and message \
                    bodies are scrubbed before they hit disk. Export the bundle and share it with support when you \
                    run into a bug.
                    """, 12.5, leading: 1.55
                )
                .foregroundStyle(look.med)
            }
            VStack(spacing: 8) {
                BigButton(
                    name: "Export logs", shown: diagnostics.isExporting ? "Bundling…" : "Export logs",
                    hint: "Pick a location and save a .zip of recent logs + system info", icon: .fileText,
                    isBusy: diagnostics.isExporting
                ) {
                    diagnostics.export()
                }
                BigButton(
                    name: "Open log folder", shown: diagnostics.isOpening ? "Opening…" : "Open log folder",
                    hint: "Reveal the on-disk log directory", icon: .folderOpen, isBusy: diagnostics.isOpening
                ) {
                    diagnostics.openFolder()
                }
                BigButton(
                    name: "Copy diagnostic info", shown: diagnostics.isCopied ? "Copied" : "Copy diagnostic info",
                    hint: "Build version + OS + locale on the clipboard",
                    icon: diagnostics.isCopied ? .check : .copy
                ) {
                    diagnostics.copy()
                }
            }
            switch diagnostics.outcome {
            case .done(let says): told(says, 0x4ade80, 0.25)
            case .failed(let why): told(why, 0xf87171, 0.3)
            case nil: EmptyView()
            }
        }
        .frame(maxWidth: Self.width, alignment: .leading)
    }

    /// How the last of them went, in its colour.
    private func told(_ text: String, _ color: UInt32, _ edge: Double) -> some View {
        Paragraph(text, 12.5)
            .foregroundStyle(rgb(color))
            .padding(.vertical, 9)
            .padding(.horizontal, 12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .onCard(radius: 7, rgb(color, 0.08), line: rgb(color, edge))
    }
}

/// One of that page's buttons.
private struct BigButton: View {
    let name: String
    /// What it says meanwhile, or right after.
    let shown: String
    let hint: String
    let icon: Glyph
    var isBusy = false
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(name, radius: 8, action: action) { isHovered in
            HStack(spacing: 10) {
                if isBusy { Loader(size: 14, stroke: 2, color: look.high) } else { Icon(icon, 14) }
                VStack(alignment: .leading, spacing: 1) {
                    Line(shown, 13, .semibold)
                    Line(hint, 11.5).foregroundStyle(look.low)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .foregroundStyle(look.high)
            .padding(.vertical, 11)
            .padding(.horizontal, 13)
            .onCard(radius: 8, look.ink(isHovered ? 0.07 : 0.04), line: look.line)
            .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
        }
        .disabled(isBusy)
        .opacity(isBusy ? 0.55 : 1)
    }
}
