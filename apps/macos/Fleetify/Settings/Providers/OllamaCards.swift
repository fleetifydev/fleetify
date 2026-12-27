import FleetifyCore
import SwiftUI

/// Ollama (`models/ollama-card.tsx`).
struct OllamaCardView: View {
    let app: AppModel
    @Bindable var card: OllamaCard

    @Environment(\.look) private var look

    var body: some View {
        ProviderCardFrame(isOpen: card.isOpen) {
            CardHeader(
                tool: card.id,
                name: card.tile.name,
                about: card.about,
                standing: card.standing,
                isOpen: card.isOpen,
                beforeArrow: 4
            ) {
                card.turn()
            } action: {
                if card.canInstall {
                    PrimaryCardButton(
                        name: "Install Ollama",
                        icon: .download,
                        iconSize: 11,
                        hint: "Run the official Ollama installer for your OS"
                    ) { card.install() }
                }
            }
        } content: {
            switch card.stage {
            case .installer: installing("Running native installer…", inBrowser: false)
            case .starting(let inBrowser): installing("Starting Ollama…", inBrowser: inBrowser)
            case .timedOut(let inBrowser):
                installing("Install didn't complete in 10 minutes", inBrowser: inBrowser)
            case .failed(let why): WentWrong(why, 12).padding(.top, 14).padding(.bottom, 4)
            case .looking, .missing, .running: EmptyView()
            }
            key
            if card.isRunning {
                found
                if let library = card.library { OllamaLibraryView(app: app, library: library) }
            }
        }
        // What is loaded is followed while the card is closed too.
        .task(id: card.library != nil) { await card.library?.follow() }
    }

    private func installing(_ says: String, inBrowser: Bool) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 10) {
                Loader(size: 14, stroke: 2, color: look.high)
                Line(says, 13, .semibold).foregroundStyle(look.high)
            }
            .padding(.bottom, 8)
            Paragraph(
                inBrowser
                    ? """
                    Installer opened in your browser — finish it there, we'll detect the daemon automatically.
                    """
                    : """
                    Native script: curl … | sh (or irm … | iex). This may take up to 10 minutes. We'll detect the \
                    daemon automatically.
                    """,
                11.5,
                leading: 1.55
            )
            .foregroundStyle(look.low)
            CardButton.ghost(
                "Cancel",
                look,
                icon: .x,
                hint: "Stop waiting (the native installer may keep running in the background)"
            ) { card.stopWaiting() }
            .padding(.top, 10)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, 13)
        .padding(.horizontal, 14)
        .onCard(radius: 8, look.srf, line: look.line)
        .padding(.top, 14)
        .padding(.bottom, 4)
    }

    // MARK: Its key

    private var key: some View {
        let wanted = card.wanted
        return VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 3.3) {
                PartTitle("API key")
                if wanted != nil {
                    Line("· required by this endpoint", 12, .medium).foregroundStyle(providerAmber)
                } else {
                    Line("(optional)", 12).foregroundStyle(look.dim)
                }
            }
            .padding(.bottom, 6)
            HStack(spacing: 6) {
                BoxedField(
                    name: "API key of Ollama",
                    hint: card.preview != nil
                        ? "Replace saved key"
                        : wanted != nil ? "Paste the key for this endpoint" : "Usually not needed for local Ollama",
                    isSecret: true,
                    text: $card.key
                )
                PrimaryCardButton(name: "Save", isBusy: card.isSaving) { card.saveKey() }.disabled(!card.canSave)
            }
            .levelRow()
            if let error = card.keyError { WentWrong(error).padding(.top, 6) }
            MixedText(size: 11, color: look.dim, parts: aboutKey(wanted)).padding(.top, 6)
        }
        .padding(.vertical, 12)
        .partLine()
    }

    private func aboutKey(_ wanted: OllamaKey?) -> [MixedText.Part] {
        switch (wanted, card.preview) {
        case (.refused, _):
            [.plain("The saved key was rejected (401/403). Replace it with a valid key for this endpoint.")]
        case (.missing, _): [.plain("This endpoint requires an API key to connect — paste it above.")]
        case (nil, let preview?):
            [.plain("Saved: "), .code(preview), .plain(" · only needed for an authenticated remote Ollama.")]
        case (nil, nil):
            [.plain("Only needed for an authenticated remote Ollama (secured LAN rig or proxy).")]
        }
    }

    // MARK: Its models

    @ViewBuilder private var found: some View {
        if !card.models.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                PartTitle("Detected models")
                TickGrid(models: card.models, name: \.name, isCode: true, isOn: card.isOn, turn: card.turn) { model in
                    if model.isRunning {
                        Line("RUNNING", 9.5, .semibold, spacing: 0.3 / 9.5)
                            .foregroundStyle(providerGreen)
                            .padding(.vertical, 1)
                            .padding(.horizontal, 6)
                            .onCard(radius: 5, providerGreen.opacity(0.14), line: providerGreen.opacity(0.3))
                            .fixedSize()
                    }
                    if let size = model.size { Line(size, 10).foregroundStyle(look.dim).fixedSize() }
                }
            }
            .padding(.top, 12)
            .padding(.bottom, 4)
            .partLine()
        } else if !card.isProbing {
            Line("No models found — download one below.", 12).foregroundStyle(look.low).padding(.vertical, 8)
        }
    }
}

/// The models that Ollama can load (`models/ollama-model-browser.tsx`).
private struct OllamaLibraryView: View {
    let app: AppModel
    @Bindable var library: OllamaLibrary

    private static let page = "https://ollama.com/library"
    private static let sizes = ChoiceShape(above: 5, after: 24, radius: 7, size: 11.5, arrow: 7, isCode: true)

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            PartTitle("Download a model")
            MixedText(
                size: 11,
                color: look.dim,
                parts: [
                    .plain("Pull a curated model below, or any tag from the "),
                    .link("Ollama library", to: Self.page), .plain("."),
                ]
            )
            .padding(.top, 3)
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(library.offered.enumerated()), id: \.element.name) { nth, model in
                    row(isFirst: nth == 0) { offered(model) }
                }
                ForEach(library.others, id: \.self) { target in
                    row(isFirst: library.offered.isEmpty && target == library.others.first) {
                        Line(target, 12, isCode: true).foregroundStyle(look.high)
                        PullAction(library: library, target: target).padding(.top, 8)
                        error(of: target)
                    }
                }
            }
            .padding(.top, 6)
            anyModel
        }
        .padding(.top, 14)
        .padding(.bottom, 2)
        .partLine()
    }

    @ViewBuilder
    private func row(isFirst: Bool, @ViewBuilder _ content: () -> some View) -> some View {
        let row = VStack(alignment: .leading, spacing: 0, content: content)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.vertical, 10)
        if isFirst { row } else { row.partLine() }
    }

    @ViewBuilder
    private func offered(_ model: PullableModel) -> some View {
        let target = library.target(of: model)
        Wrapped(gap: 8) {
            Line(model.name, 12.5, .semibold, isCode: true).foregroundStyle(look.high)
            ForEach(model.can, id: \.self) { what in
                Line(what.uppercased(), 9, .semibold, spacing: 0.5 / 9, leading: 1.6)
                    .foregroundStyle(look.dim)
                    .padding(.vertical, 1)
                    .padding(.horizontal, 5)
                    .onCard(radius: 4, .clear, line: look.line)
            }
        }
        Paragraph(model.about, 11).foregroundStyle(look.low).padding(.top, 3)
        HStack(spacing: 8) {
            if !model.sizes.isEmpty, library.pull(of: target) == nil, let sizes = library.sizes[model.name] {
                ChoiceField(app: app, choices: sizes, shape: Self.sizes)
            }
            PullAction(library: library, target: target)
        }
        .padding(.top, 8)
        error(of: target)
    }

    @ViewBuilder
    private func error(of target: String) -> some View {
        if let error = library.error(of: target) { WentWrong(error).padding(.top, 6) }
    }

    /// Any other, by its name.
    private var anyModel: some View {
        let named = trimmed(library.named)
        return VStack(alignment: .leading, spacing: 0) {
            Line("Pull any tag", 11.5, .medium).foregroundStyle(look.med).padding(.bottom, 6)
            HStack(spacing: 6) {
                BoxedField(
                    name: "Pull any tag",
                    hint: "model:tag — e.g. llama3.3:70b",
                    text: $library.named
                )
                if named.isEmpty { DownloadButton {}.disabled(true) } else {
                    PullAction(library: library, target: named, isBeside: true)
                }
            }
            error(of: named)
        }
        .padding(.top, 12)
        .partLine()
        .padding(.top, 4)
    }
}

/// What can be done with a model now.
private struct PullAction: View {
    let library: OllamaLibrary
    let target: String
    /// It is beside a field, which has the room that is left.
    var isBeside = false

    @Environment(\.look) private var look

    var body: some View {
        if let pull = library.pull(of: target) {
            HStack(spacing: 8) {
                bar(part: min(max(pull.percent / 100, 0), 1))
                Line("\(pull.status) \(Int(pull.percent.rounded()))%", 10.5)
                    .monospacedDigit()
                    .foregroundStyle(look.dim)
                    .fixedSize()
                    .frame(minWidth: 66, alignment: .trailing)
                outline("Cancel", .x) { library.cancel(target) }
            }
        } else {
            HStack(spacing: 10) {
                if library.isInstalled(target) {
                    HStack(spacing: 5) {
                        Circle().frame(width: 6, height: 6)
                        Line("Installed", 11, .medium)
                    }
                    .foregroundStyle(providerGreen)
                    outline("Delete", .trash) { library.delete(target) }
                } else {
                    DownloadButton { library.pull(target) }
                }
            }
            .fixedSize()
            .frame(maxWidth: isBeside ? nil : .infinity, alignment: .trailing)
        }
    }

    private func bar(part: Double) -> some View {
        GeometryReader { room in
            box(2).fill(providerGreen).frame(width: room.size.width * part)
        }
        .frame(height: 3)
        .onCard(radius: 3, look.srf, line: look.line)
        .moves(Motion.Easing.ease.animation(0.2), with: part)
    }

    private func outline(_ name: String, _ icon: Glyph, _ action: @escaping @MainActor () -> Void) -> some View {
        SettingButton(name, .still(look), beside: 11, above: 5, action: action) {
            Icon(icon, 11)
            Line(name, 11.5, .medium)
        }
    }
}

private struct DownloadButton: View {
    let action: @MainActor () -> Void

    @Environment(\.look) private var look
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        let tone = Tones.Tone(
            text: look.theme.color.surface.card, fill: look.high.opacity(isEnabled ? 1 : 0.5), edge: .clear
        )
        SettingButton("Download", Tones(tone), beside: 11, above: 4, action: action) {
            Icon(.download, 11)
            Line("Download", 11.5, .semibold)
        }
    }
}
