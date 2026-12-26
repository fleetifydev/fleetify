import FleetifyCore
import SwiftUI

/// A service of the list (`routers/router-card.tsx`): what it is for and how it
/// stands, and the form that connects it.
struct RouterCardView: View {
    @Bindable var card: RouterCard

    @State private var isHovered = false
    @Environment(\.look) private var look

    private var service: RouterService { card.service }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if card.canOpen {
                Press(service.name, radius: 0, ring: .accent, pointer: card.isOpen ? .arrow : .hand) {
                    card.turn()
                } content: { _ in header }
                    .accessibilityValue(card.isOpen ? "Open" : "Closed")
            } else {
                header.accessibilityElement(children: .combine)
            }
            if card.isOpen {
                form
                    // What is pressed in here doesn't close it.
                    .contentShape(Rectangle())
                    .onTapGesture {}
            }
        }
        .padding(.vertical, 11)
        .padding(.horizontal, 14)
        .background { fill }
        .contentShape(Rectangle())
        .onTapGesture { card.turn() }
        .pointer(card.canOpen && !card.isOpen ? .hand : nil)
        .hovers($isHovered)
    }

    /// It fades alone: the form is there at once.
    private var fill: some View {
        let animation = Motion.Easing.ease.animation(0.12)
        return ZStack {
            Rectangle().fill(look.srf2).fadesAlone(animation, isShown: isHovered && card.canOpen && !card.isOpen)
            Rectangle().fill(look.srf).fadesAlone(animation, isShown: card.isOpen)
        }
    }

    // MARK: What always shows

    private var header: some View {
        HStack(spacing: 12) {
            RouterMark(id: service.id, name: service.name, size: 22)
            VStack(alignment: .leading, spacing: 2) {
                Wrapped(gap: 7) {
                    Line(service.name, 13.5, .semibold).fixedSize()
                    ForEach(service.roles, id: \.name) { chip($0) }
                }
                if !service.summary.isEmpty { Paragraph(service.summary, 12).foregroundStyle(look.low) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 10) {
                switch service.standing {
                case .builtIn: Line("Built in", 11).foregroundStyle(look.dim).fixedSize()
                case .connected: pill(.good, "Connected")
                case .needsSetup: pill(.idle, "Needs setup")
                case nil: EmptyView()
                }
                if card.canOpen {
                    Icon(.chevronRight, 15)
                        .foregroundStyle(look.dim)
                        .rotationEffect(.degrees(card.isOpen ? 90 : 0))
                        .moves(Motion.Easing.ease.animation(0.12), with: card.isOpen)
                }
            }
        }
        .foregroundStyle(look.high)
    }

    private func pill(_ tone: ProviderTone, _ text: String) -> some View {
        StandingPill(standing: ProviderStanding(tone: tone, text: text, isBusy: false))
    }

    /// What the service can do, with a check on what it does now.
    private func chip(_ role: RouterServiceRole) -> some View {
        HStack(spacing: 3) {
            if role.isOn { Icon(.check, 10, stroke: 3) }
            Line(role.name, 10.5, .semibold, spacing: 0.2 / 10.5, leading: 1.6)
        }
        .foregroundStyle(role.isOn ? look.high : look.low)
        .padding(.vertical, 1)
        .padding(.horizontal, 7)
        .onCard(radius: 10.4, .clear, line: role.isOn ? look.high : look.line)
        .fixedSize()
        .help(role.isOn ? "In use" : "")
    }

    // MARK: The form

    private var form: some View {
        VStack(alignment: .leading, spacing: 12) {
            if !service.about.isEmpty { Paragraph(service.about, 12).foregroundStyle(look.low) }
            if let page = service.keysPage {
                PageLink("Where to find your API key", 11.5, to: page, mark: 11, color: rgb(0x60a5fa))
            }
            if service.modes.count > 1 { modes }
            if let model = service.model { modelField(model) }
            if card.mode == .selfHosted {
                part("Base URL") {
                    field("Base URL", hint: service.exampleUrl, text: $card.address)
                }
            }
            keyField
            if let error = card.error { Paragraph(error, 11.5).foregroundStyle(routerPink) }
            buttons
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.top, 12)
        .partLine()
        .padding(.top, 6)
    }

    private var modes: some View {
        part("Connection mode") {
            PickRow(
                name: "Connection mode",
                choices: service.modes.map { RowChoice(id: $0.name, name: $0.name, isPicked: $0.mode == card.mode) }
            ) { name in
                if let picked = service.modes.first(where: { $0.name == name }) { card.set(mode: picked.mode) }
            }
            if let picked = service.modes.first(where: { $0.mode == card.mode }) { hint(picked.about) }
        }
    }

    @ViewBuilder
    private func modelField(_ model: RoutingModelSetting) -> some View {
        if model.isPicked {
            part(model.name) {
                PickRow(
                    name: model.name,
                    choices: card.offered.map { RowChoice(id: $0.id, name: $0.name, isPicked: $0.id == card.model) }
                ) { card.model = $0 }
                if let picked = card.offered.first(where: { $0.id == card.model }) { hint(picked.about) }
            }
        } else {
            part(model.name) {
                field(model.name, hint: model.example, text: $card.model)
                Paragraph(model.about, 11, leading: 1.4).foregroundStyle(look.dim).padding(.top, 4)
            }
        }
    }

    private var keyField: some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 0) {
                partName("API key").frame(maxWidth: .infinity, alignment: .leading)
                if let shown = card.shownKey, !shown.isEmpty {
                    UnderlinedPress(name: "edit", size: 11) { card.replaceKey() }
                }
            }
            if let shown = card.shownKey {
                Line(shown, 12.5, spacing: 0.5 / 12.5, isCode: true)
                    .foregroundStyle(look.low)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.vertical, 8)
                    .padding(.horizontal, 10)
                    .onCard(radius: 7, look.srf2, line: look.line)
            } else {
                field(
                    "API key of \(service.name)",
                    hint: card.isConnected
                        ? "Enter a new key to rotate (or leave blank to keep)" : "••••••••••••••••••••",
                    isSecret: true,
                    text: $card.key
                )
            }
        }
    }

    private var buttons: some View {
        let says = card.isBusy ? "Connecting…" : card.isConnected ? "Save" : "Connect"
        let white = Tones(Tones.Tone(text: inkOnWhite, fill: .white, edge: rgb(0xe5e5e5)))
        let plain = Tones(Tones.Tone(text: look.high, fill: .clear, edge: look.line))
        return HStack(spacing: 8) {
            if card.isConnected { UnderlinedPress(name: "Disconnect", size: 11.5) { card.disconnect() } }
            Spacer(minLength: 0)
            SettingButton("Cancel", plain) { card.close() } content: { Line("Cancel", 12.5) }
            SettingButton(says, white, beside: 14, above: 7) {
                card.save()
            } content: {
                Line(says, 12.5, .semibold)
            }
                .shadows([TokenShadow(.black.opacity(0.18), y: 1, blur: 2)], radius: 7)
                .opacity(card.isBusy ? 0.55 : 1)
        }
        .disabled(card.isBusy)
    }

    // MARK: What it is made of

    private func part(_ name: String, @ViewBuilder content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            partName(name).padding(.bottom, 5)
            content()
        }
    }

    private func partName(_ name: String) -> some View {
        Line(name.uppercased(), 10.5, .semibold, spacing: 0.4 / 10.5).foregroundStyle(look.low)
    }

    private func hint(_ text: String) -> some View {
        Paragraph(text, 11).foregroundStyle(look.dim).padding(.top, 6)
    }

    /// The key's gets the keyboard as soon as it is there.
    private func field(_ name: String, hint: String, isSecret: Bool = false, text: Binding<String>) -> some View {
        BoxedField(
            name: name,
            hint: hint,
            shape: BoxedField.Shape(above: 8, isCode: false, isDeep: true),
            isSecret: isSecret,
            startsFocused: isSecret,
            text: text
        )
    }
}

/// Words to press, with a line under them.
private struct UnderlinedPress: View {
    let name: String
    let size: CGFloat
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(name, radius: 2, ring: .accent, action: action) { _ in
            Line(name, size).underline().foregroundStyle(look.low)
        }
        .fixedSize()
    }
}
