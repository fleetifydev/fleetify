import FleetifyCore
import SwiftUI

/// The providers that are reached with a key, and local models
/// (`models-section.tsx`).
struct ProviderCardsView: View {
    let app: AppModel
    let providers: ProviderCards

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if providers.isThere {
                SettingHeading("API Providers").padding(.top, 4)
                ForEach(providers.remote) { card in
                    switch card {
                    case .keyed(let card): ProviderCardView(app: app, card: card)
                    case .cloudflare(let card): CloudflareCardView(card: card)
                    }
                }
                SettingHeading("Local Models").padding(.top, 22)
                if let ollama = providers.ollama { OllamaCardView(app: app, card: ollama) }
                Footnote("Keys are stored in your OS keychain — never on disk, never sent to Fleetify servers.")
            } else {
                Line("Loading models…", 13).foregroundStyle(look.low).padding(.vertical, 20)
            }
        }
        .task { await providers.follow() }
    }
}

// MARK: A provider with a key

/// One of them (`models/provider-card.tsx`).
private struct ProviderCardView: View {
    let app: AppModel
    @Bindable var card: ProviderCard

    @Environment(\.look) private var look

    private var tile: ProviderTile { card.tile }

    var body: some View {
        ProviderCardFrame(isOpen: card.isOpen) {
            CardHeader(
                tool: tile.id,
                name: tile.name,
                about: "\(card.checklist.models.count) models · \(tile.baseUrl)",
                isDefault: tile.isDefault,
                standing: tile.standing,
                isOpen: card.isOpen,
                toggle: HeaderSwitch(isOn: tile.isOn) { card.enable($0) }
            ) { card.turn() }
        } content: {
            Group { if card.showsSaved { savedKey } else { newKey } }
                .padding(.top, 14)
                .padding(.bottom, 12)
            if tile.isOn {
                DefaultRow(isDefault: tile.isDefault, isAgent: false) { card.makeDefault() }
                    .padding(.top, 10)
                    .padding(.bottom, 2)
                    .partLine()
            }
            ChecklistView(list: card.checklist)
            if let variable = tile.keyVariable {
                MixedText(
                    size: 11,
                    color: look.dim,
                    parts: [.plain("Falls back to "), .code(variable), .plain(" env var when no key is saved.")]
                )
                .padding(.top, 10)
            }
            if let accounts = card.accounts { AccountRows(app: app, list: accounts) }
        }
    }

    private var savedKey: some View {
        HStack(spacing: 8) {
            HStack(spacing: 10) {
                Line(card.preview == .asked ? "loading…" : card.preview.text ?? "saved", 12.5, isCode: true)
                    .foregroundStyle(look.high)
                Line("✓ Saved", 11).foregroundStyle(look.dim).fixedSize()
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 6) {
                CardButton.ghost("Edit", look) { card.edit() }
                if tile.isOn { CardButton.disconnect { card.disconnect() } }
            }
        }
    }

    private var newKey: some View {
        VStack(alignment: .leading, spacing: 0) {
            PartTitle(card.isEditing ? "Replacing \(card.preview.text ?? "key")" : "API Key").padding(.bottom, 8)
            HStack(spacing: 6) {
                BoxedField(
                    name: "API key of \(tile.name)",
                    hint: card.isEditing ? "Replace key for \(tile.name)…" : "Paste your \(tile.name) key",
                    shape: BoxedField.Shape(radius: 8, beside: 11, isCode: false, isFlat: true),
                    isSecret: true,
                    hasEye: true,
                    text: $card.key
                )
                CardButton.ghost("Test", look, isBusy: card.isTrying) { card.tryKey() }
                    .disabled(!card.canTry)
                    .opacity(card.canTry ? 1 : 0.5)
                PrimaryCardButton(name: "Save", isBusy: card.isSaving, busy: "") { card.save() }
                    .disabled(!card.canSave)
                if card.canLeave { CardButton.ghost("Cancel", look) { card.leave() } }
            }
            .levelRow()
            if let tried = card.tried { StandingPill(standing: tried).padding(.top, 8) }
            if let error = card.error { WentWrong(error, 11.5).padding(.top, 8) }
            if tile.isOn, !card.isEditing { CardButton.disconnect { card.disconnect() }.padding(.top, 10) }
        }
    }
}

// MARK: Which models are offered

/// The models of a provider, which can be ticked (`models/model-checklist.tsx`).
private struct ChecklistView: View {
    @Bindable var list: Checklist

    @Environment(\.look) private var look

    var body: some View {
        let count = list.models.count
        if count > 0 {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 8) {
                    PartTitle("Available models in picker").frame(maxWidth: .infinity, alignment: .leading)
                    Line("\(list.count)/\(count) enabled", 11).foregroundStyle(look.dim).fixedSize()
                }
                .padding(.bottom, 8)
                if list.isLong {
                    BoxedField(
                        name: "Search models",
                        hint: "Search \(count) models…",
                        shape: BoxedField.Shape(isCode: false),
                        text: $list.query
                    )
                    .padding(.bottom, 8)
                }
                let groups = list.groups
                if groups.isEmpty {
                    Line("No models match “\(list.typed)”.", 12).foregroundStyle(look.dim).padding(.vertical, 6)
                }
                ForEach(Array(groups.enumerated()), id: \.offset) { _, group in
                    VStack(alignment: .leading, spacing: 0) {
                        if !group.name.isEmpty {
                            Line(group.name.uppercased(), 11, .semibold, spacing: 0.06)
                                .foregroundStyle(look.dim)
                                .padding(.vertical, 6)
                        }
                        grid(group.models)
                    }
                    .padding(.bottom, 12)
                }
            }
            .padding(.top, 12)
            .padding(.bottom, 4)
            .partLine()
        }
    }

    private func grid(_ models: [ProviderModel]) -> some View {
        TickGrid(models: models, name: \.label, isOn: list.isOn, turn: list.turn) { model in
            if let window = model.window { Line(window, 10).foregroundStyle(look.dim).fixedSize() }
            if let note = model.note {
                Line(note.uppercased(), 9.5, .semibold, spacing: 0.04).foregroundStyle(look.dim).fixedSize()
            }
        }
    }
}

// MARK: Cloudflare

/// Workers AI (`models/cloudflare-card.tsx`).
private struct CloudflareCardView: View {
    @Bindable var card: CloudflareCard

    private static let page = "https://dash.cloudflare.com/?to=/:account/ai/workers-ai"

    @Environment(\.look) private var look

    var body: some View {
        let tile = card.tile
        ProviderCardFrame(isOpen: card.isOpen) {
            CardHeader(
                tool: tile.id,
                name: tile.name,
                about: "\(card.checklist.models.count) models · serverless GPU inference",
                standing: tile.standing,
                isOpen: card.isOpen,
                beforeArrow: 4,
                toggle: HeaderSwitch(
                    isOn: tile.isOn,
                    dims: false,
                    on: "Enabled — toggle off to hide from the picker",
                    off: "Disabled — toggle on to use in Fleet"
                ) { card.enable($0) }
            ) { card.turn() }
        } content: {
            if card.showsSaved { saved } else { connecting }
        }
    }

    private var saved: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                HStack(spacing: 8) {
                    Line("✓", 12.5).foregroundStyle(providerGreen)
                    Paragraph("API token saved in your OS keychain.", 12.5).foregroundStyle(look.high)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                HStack(spacing: 6) {
                    CardButton.outlined("Replace token", look) { card.edit(true) }
                    CardButton.disconnect { card.disconnect() }
                }
            }
            Paragraph(
                """
                \(card.checklist.models.count) models available in the composer picker. Selecting one runs inference \
                straight on your Cloudflare account — no Worker is deployed.
                """, 11
            )
            .foregroundStyle(look.dim)
            .padding(.top, 8)
            ChecklistView(list: card.checklist)
        }
        .padding(.top, 14)
        .padding(.bottom, 4)
    }

    private var connecting: some View {
        VStack(alignment: .leading, spacing: 0) {
            MixedText(
                size: 12,
                color: look.low,
                leading: 1.55,
                parts: [
                    .plain("1. Open Workers AI, then "), .strong("Use REST API → Create a Workers AI API Token"),
                    .plain(" → Create → Copy. 2. On the same page, copy your "), .strong("Account ID"),
                    .plain(". 3. Paste both below."),
                ]
            )
            .padding(.top, 14)
            .padding(.bottom, 8)
            CardButton.outlined("Open Cloudflare Workers AI", look, icon: .externalLink) { openPage(Self.page) }
                .padding(.bottom, 12)
            VStack(alignment: .leading, spacing: 8) {
                BoxedField(
                    name: "Cloudflare API token",
                    hint: "Paste your Cloudflare API token",
                    isSecret: true,
                    hasEye: true,
                    text: $card.token
                )
                BoxedField(
                    name: "Cloudflare account ID",
                    hint: "Account ID (32-char hex, from the same page)",
                    text: $card.account
                )
                HStack(spacing: 6) {
                    PrimaryCardButton(
                        name: "Verify & Connect",
                        shape: PrimaryCardButton.Shape(radius: 7),
                        isBusy: card.isBusy
                    ) { card.connect() }
                    .disabled(!card.canConnect)
                    if card.canLeave { CardButton.outlined("Cancel", look) { card.edit(false) } }
                }
                .levelRow()
            }
            if let error = card.error {
                HStack(spacing: 6) {
                    Icon(.x, 12).foregroundStyle(settingsRed)
                    WentWrong(error, 11.5)
                }
                .padding(.top, 8)
            }
        }
    }
}
