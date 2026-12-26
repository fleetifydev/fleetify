import FleetifyCore
import SwiftUI

/// The form of an item of the library.
struct ItemFormView: View {
    let app: AppModel
    let form: LibraryFormModel
    /// How high the window is.
    let window: CGFloat

    /// What an item says shows only as it is written anew.
    private static let keeps = "leave blank to keep current"

    /// How often the name of a rule's text was pressed, which leads into it.
    @State private var calls = 0

    var body: some View {
        switch form.kind {
        case .rule: ItemSheet(form: form, title: "Rule", width: 600, window: window) { rule }
        case .hook: ItemSheet(form: form, title: "Hook", width: 600, window: window) { HookParts(app: app, form: form) }
        case .prompt: item("Prompt")
        case .skill: item("Skill")
        case .subagent: item("Subagent")
        case .template: item("Template")
        }
    }

    // MARK: A prompt, a skill, a subagent or a template

    private func item(_ title: String) -> some View {
        @Bindable var form = form
        return ItemSheet(form: form, title: title, width: 560, window: window) {
            ItemNames(form: form, hint: "My \(title.lowercased())")
            ItemField(
                name: "Description",
                about: form.needsAbout
                    ? "required · injected into frontmatter (≤\(LibraryFormModel.limits.about))" : "optional",
                hint: aboutHint, keeps: { form.kept(about: $0) }, text: $form.about
            )
            if !form.offered.isEmpty {
                ItemPart("Providers", "where this materializes") { AgentSelect(app: app, form: form) }
            }
            ItemPart("Body", bodyHint) {
                ItemImport(form: form)
                ItemBody(form: form, lines: 8)
            }
        }
    }

    private var aboutHint: String {
        switch form.kind {
        case .skill: "What this skill does and when to use it"
        case .subagent: "What this agent does and when to delegate to it"
        default: ""
        }
    }

    private var bodyHint: String {
        if !form.isNew { return Self.keeps }
        return switch form.kind {
        case .skill: "SKILL.md content. Frontmatter is optional — name + description are set for you."
        case .subagent: "The agent's system prompt. Frontmatter is optional — name + description are set for you."
        case .template: "The system prompt for this agent preset."
        default: "The reusable prompt text. Available to every agent."
        }
    }

    // MARK: A rule

    @ViewBuilder private var rule: some View {
        @Bindable var form = form
        ItemScope(form: form, note: "Writes to your home rule files (~/.claude/CLAUDE.md, …).")
        RuleTabs(form: form)
        ItemNames(form: form, hint: "My rule")
        switch form.format {
        case .general:
            ItemPart("Providers", "CLAUDE.md / GEMINI.md / AGENTS.md") { AgentSelect(app: app, form: form) }
        case .copilot:
            ItemField(
                name: "Description", about: "optional · written to the rule file", hint: "What this rule covers",
                text: $form.about
            )
            ItemField(
                name: "Applies to (globs)", about: "optional · path-specific rule",
                hint: "**/*.ts,**/*.tsx — blank = repo-wide copilot-instructions.md", isCode: true,
                remark: form.look.hasLooseGlobs
                    ? "Path rules are repo-relative — pick Folder scope, or this falls back to the plain file." : nil,
                text: $form.globs
            )
        }
        ItemPart("Body", form.isNew ? "the rule text" : Self.keeps) { ItemBody(form: form, lines: 7, calls: calls) }
            .contentShape(Rectangle())
            .onTapGesture { calls += 1 }
    }
}

/// What it is called, and what its files are.
private struct ItemNames: View {
    @Bindable var form: LibraryFormModel
    let hint: String

    var body: some View {
        ItemField(name: "Name", hint: hint, startsFocused: true, text: $form.name)
        ItemField(
            name: "Slug", about: "lowercase, digits, hyphens", isFixed: !form.isNew,
            wrong: form.look.hasWrongSlug ? "Must match ^[a-z0-9][a-z0-9-]*$" : nil, text: $form.slug
        )
    }
}

/// Takes what an item says from a file.
private struct ItemImport: View {
    let form: LibraryFormModel

    @Environment(\.look) private var look

    var body: some View {
        Press("Import from file", radius: 6) {
            form.importFile()
        } content: { _ in
            HStack(spacing: 5) {
                Icon(.upload, 12)
                Line("Import from file", 11.5, .semibold)
            }
            .foregroundStyle(look.med)
            .padding(.vertical, 3)
            .padding(.horizontal, 9)
            .padding(1)
            .overlay(box(6).strokeBorder(look.line, lineWidth: 1))
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
        // The part has some of that between what is in it.
        .padding(.bottom, 11 - 5)
    }
}

/// For whom a rule is: the agents with a file of rules, or the one that has
/// several.
private struct RuleTabs: View {
    let form: LibraryFormModel

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 2) {
            tab("General", .general)
            tab("GitHub Copilot CLI", .copilot)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        // Under the tabs, whose own line covers it.
        .background(alignment: .bottom) { look.line.frame(height: 1) }
        .accessibilityElement(children: .contain)
    }

    private func tab(_ name: String, _ format: LibraryFormat) -> some View {
        let isOn = form.format == format
        return Press(name, radius: 0) {
            form.format = format
        } content: { _ in
            Line(name, 12.5, isOn ? .semibold : .medium)
                .foregroundStyle(isOn ? look.high : look.med)
                .padding(.vertical, 8)
                .padding(.horizontal, 12)
                .padding(.bottom, 2)
                .overlay(alignment: .bottom) { if isOn { look.high.frame(height: 2) } }
        }
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }
}

// MARK: A hook

private struct HookParts: View {
    let app: AppModel
    @Bindable var form: LibraryFormModel

    @Environment(\.look) private var look

    var body: some View {
        ItemPart("Provider", "which agent this hook targets — triggers are that provider's native events") {
            AgentSelect(app: app, form: form)
        }
        if form.look.mode == .gateway {
            ItemPart("Hermes hook type") {
                ItemSegments(
                    options: [
                        .init(name: "Gateway (handler.py)", isOn: true),
                        .init(name: "Shell — n/a v1", isOn: false, isFree: false),
                    ],
                    isWide: true
                )
            }
        }
        ItemNames(form: form, hint: "My hook")
        ItemPart("Scope") { ItemScope(form: form) }
        switch form.look.mode {
        case .command: command
        case .plugin:
            ItemPart("Plugin file", "required · an OpenCode 2 plugin (.ts), copied to ~/.config/opencode/plugin/") {
                file
            }
        case .gateway:
            ItemPart("Events", "required · gateway events the handler subscribes to") { events }
            ItemPart("Handler", "required · handler.py copied to ~/.hermes/hooks/<slug>/") { file }
        }
        ItemField(name: "Description", about: "optional", text: $form.about)
    }

    /// What is asked of a hook that runs a command.
    @ViewBuilder private var command: some View {
        ItemPart("Trigger", "the provider's native event") {
            if form.look.triggers.isEmpty {
                Line("This provider has no configurable command triggers.", 12).foregroundStyle(look.dim)
            } else {
                ChoiceField(
                    app: app, choices: form.triggers,
                    shape: ChoiceShape(
                        above: 7, before: 14, after: 24, radius: 7, size: 13, arrow: 1, mark: 13, isWide: true,
                        isPlain: true
                    )
                )
            }
        }
        if form.look.takesTools {
            ItemField(
                name: "Matcher", about: "optional · tool-name regex (e.g. Bash, Edit|Write)", hint: "Bash",
                isCode: true, text: $form.matcher
            )
        }
        ItemPart("Handler file", "optional · copied into the hooks dir; sets ${file}") { file }
        ItemField(
            name: "Command", about: "${file} = the copied handler's path", hint: "npx prettier --write ${file}",
            isCode: true,
            remark: form.look.lacksFile && form.savedFile == nil
                ? "Choose a handler file for ${file} to save this hook." : nil,
            text: $form.command
        )
        ItemField(
            name: "Timeout", about: "optional · seconds", hint: "30", keeps: { form.kept(timeout: $0) },
            text: $form.timeout
        )
    }

    /// The file that the hook runs, or a button to pick one.
    @ViewBuilder private var file: some View {
        let says = form.look.file == nil ? "Choose file…" : "Replace file"
        HStack(spacing: 8) {
            ItemPicker(name: says) {
                form.pickHandler()
            } content: {
                Icon(.upload, 13)
                Line(says, 12)
            }
            .fixedSize()
            if let file = form.look.file {
                HStack(spacing: 6) {
                    Line(file, 12, isCode: true).foregroundStyle(look.high)
                    Press("Remove", radius: 2) {
                        form.dropHandler()
                    } content: { _ in
                        Line("×", 12).foregroundStyle(look.dim)
                    }
                }
            }
        }
        if form.look.lacksFile, let name = form.savedFile {
            ItemRemark("Choose “\(name)” again to save this hook.")
        }
    }

    /// What Hermes's gateway can call a hook at.
    private var events: some View {
        Wrapped(gap: 6) {
            ForEach(LibraryFormModel.limits.events, id: \.self) { event in
                let isOn = form.events.contains(event)
                Press(event, radius: 7) {
                    form.turn(event: event)
                } content: { _ in
                    Line(event, 12, isOn ? .semibold : .medium, isCode: true)
                        .foregroundStyle(isOn ? look.high : look.med)
                        .padding(.vertical, 5)
                        .padding(.horizontal, 11)
                        .onCard(
                            radius: 7, isOn ? look.srf : .clear,
                            line: isOn ? look.theme.color.border.strong : look.line
                        )
                }
                .fixedSize()
                .accessibilityAddTraits(isOn ? .isSelected : [])
            }
        }
    }
}
