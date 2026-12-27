import FleetifyCore
import SwiftUI

/// Of what ends or went wrong on this page.
let voiceRed = rgb(0xef4444)

/// Settings → Voice (`settings/voice/voice-section.tsx`).
struct VoicePage: View {
    let app: AppModel
    @Bindable var voice: VoiceModel

    private static let field = ChoiceShape(
        above: 8, before: 10, after: 30, radius: 7, size: 12.5, arrow: 10, mark: 14, isWide: true
    )

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            VoicePart("Engine") { engines }
            VoicePart("Language") { ChoiceField(app: app, choices: voice.language, shape: Self.field) }
            switch voice.settings.engine {
            case .ownKey:
                VoicePart("Provider") { providers }
                if let provider = voice.provider { VoicePart("Model") { models(of: provider) } }
                if let key = voice.key {
                    VoicePart("\(key.name) API key") { VoiceKeyView(key: key).id(key.provider) }
                }
            case .local: VoicePart("On-device model") { WhisperModelsView(voice: voice) }
            case .auto, .cloud: EmptyView()
            }
            VoicePart("Vocabulary hint") { vocabulary }
            VoiceNote(voice.settings.note)
        }
        .frame(maxWidth: 580, alignment: .leading)
        .task { await voice.follow() }
    }

    // MARK: What writes it down

    private var engines: some View {
        VStack(spacing: 5) {
            ForEach(voice.choices.engines, id: \.engine) { choice in
                let isPicked = choice.engine == voice.settings.engine
                VoiceTile(choice.name, isPicked: isPicked, TileShape(above: 9, beside: 11, radius: 8)) {
                    voice.pick(choice.engine)
                } content: {
                    Icon(icon(of: choice.engine), 14).foregroundStyle(isPicked ? look.high : look.dim)
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Line(choice.name, 13, isPicked ? .semibold : .regular).foregroundStyle(look.high).fixedSize()
                        Line(choice.about, 12).foregroundStyle(look.dim)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .frame(height: 19.5)
                    if isPicked { Icon(.check, 13).foregroundStyle(look.high) }
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Engine")
    }

    private func icon(of engine: VoiceEngine) -> Glyph {
        switch engine {
        case .auto: .zap
        case .cloud: .cloud
        case .ownKey: .keyRound
        case .local: .hardDrive
        }
    }

    // MARK: A provider

    private var providers: some View {
        HStack(spacing: 8) {
            ForEach(voice.choices.providers, id: \.provider) { choice in
                let isPicked = choice.provider == voice.settings.provider
                VoiceTile(choice.name, isPicked: isPicked, TileShape(above: 11, beside: 14, radius: 9)) {
                    voice.pick(choice.provider)
                } content: {
                    Logo(tool: choice.provider == .groq ? "groq-mark" : "openai", size: 22)
                    Line(choice.name, 13, .medium).frame(maxWidth: .infinity, alignment: .leading)
                    if isPicked { Icon(.check, 12) }
                }
            }
        }
        .foregroundStyle(look.high)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Provider")
    }

    private func models(of provider: VoiceProviderChoice) -> some View {
        VStack(spacing: 4) {
            ForEach(provider.models, id: \.id) { model in
                let isPicked = model.id == voice.settings.model
                VoiceTile(
                    model.id, isPicked: isPicked, TileShape(above: 8, beside: 11, radius: 7, isQuiet: true)
                ) {
                    voice.pick(model: model.id)
                } content: {
                    VoiceMark(isPicked: isPicked)
                    Line(model.id, 12.5).foregroundStyle(look.high).frame(maxWidth: .infinity, alignment: .leading)
                    Line(model.about, 11.5).foregroundStyle(look.dim).fixedSize()
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Model")
    }

    // MARK: Words to listen for

    private var vocabulary: some View {
        CodeArea(
            text: $voice.vocabulary, name: "Vocabulary hint", size: 12.5, line: 18.75, isCode: false,
            startsFocused: false, color: look.high, wash: look.ink(0.2)
        )
        .background(alignment: .topLeading) {
            if voice.vocabulary?.isEmpty != false {
                Paragraph("Names or jargon to bias recognition — e.g. Fleetify, Tauri, Kubernetes…", 12.5)
                    .foregroundStyle(look.high.opacity(0.5))
            }
        }
        .stretches(from: 37.5, line: 18.75, EdgeInsets(top: 8, leading: 10, bottom: 8, trailing: 10))
        .onCard(radius: 7, look.srf, line: look.line)
    }
}

// MARK: What the page is made of

/// A part of the page under its name.
struct VoicePart<Content: View>: View {
    let name: String
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    init(_ name: String, @ViewBuilder content: () -> Content) {
        self.name = name
        self.content = content()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Line(name.uppercased(), 11, .semibold, spacing: 0.7 / 11)
                .foregroundStyle(look.dim)
                .accessibilityAddTraits(.isHeader)
            content
        }
    }
}

struct VoiceNote: View {
    let text: String

    @Environment(\.look) private var look

    init(_ text: String) { self.text = text }

    var body: some View { Paragraph(text, 11.5, leading: 1.6).foregroundStyle(look.dim) }
}

/// The room in one of several choices, and its corners.
struct TileShape {
    var above: CGFloat
    var beside: CGFloat
    var radius: CGFloat
    /// It has a line around it only while it is picked, and a faint one.
    var isQuiet = false
}

/// One of several to pick from.
struct VoiceTile<Content: View>: View {
    let name: String
    let isPicked: Bool
    let shape: TileShape
    let pick: @MainActor () -> Void
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    init(
        _ name: String,
        isPicked: Bool,
        _ shape: TileShape,
        pick: @escaping @MainActor () -> Void,
        @ViewBuilder content: () -> Content
    ) {
        self.name = name
        self.isPicked = isPicked
        self.shape = shape
        self.pick = pick
        self.content = content()
    }

    var body: some View {
        Press(name, radius: shape.radius, ring: .accent, action: pick) { _ in
            HStack(spacing: 10) { content }
                .padding(.vertical, shape.above + 1)
                .padding(.horizontal, shape.beside + 1)
                .background { ground }
                .overlay { edge }
        }
        .accessibilityAddTraits(isPicked ? .isSelected : [])
    }

    // Each fades alone: what is in the tile changes at once.

    private var ground: some View {
        box(shape.radius)
            .fill(look.srf)
            .fadesAlone(shape.isQuiet ? Motion.Easing.ease.animation(0.1) : nil, isShown: isPicked)
    }

    private var edge: some View {
        let animation = shape.isQuiet ? nil : Motion.Easing.ease.animation(0.12)
        return ZStack {
            if !shape.isQuiet { line(look.line).fadesAlone(animation, isShown: !isPicked) }
            line(shape.isQuiet ? look.line : look.high).fadesAlone(animation, isShown: isPicked)
        }
        .allowsHitTesting(false)
    }

    private func line(_ color: Color) -> some View { box(shape.radius).strokeBorder(color, lineWidth: 1) }
}

/// The mark before one of several, filled where it is the one.
struct VoiceMark: View {
    let isPicked: Bool

    @Environment(\.look) private var look

    var body: some View {
        Group {
            if isPicked {
                Circle().fill(look.high)
            } else {
                Circle().strokeBorder(look.line, lineWidth: 1.5)
            }
        }
        .frame(width: 14, height: 14)
    }
}

/// A small button with a line around it, or red words for what ends something.
struct VoiceButton<Content: View>: View {
    let name: String
    let endsIt: Bool
    let gap: CGFloat
    let action: @MainActor () -> Void
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    init(
        _ name: String,
        endsIt: Bool = false,
        gap: CGFloat = 4,
        action: @escaping @MainActor () -> Void,
        @ViewBuilder content: () -> Content
    ) {
        self.name = name
        self.endsIt = endsIt
        self.gap = gap
        self.action = action
        self.content = content()
    }

    var body: some View {
        // Today the red ones have no line, which would take a point here.
        SettingButton(
            name, endsIt ? Self.red : quiet, radius: 5, beside: endsIt ? 8 : 9, above: 2.375, gap: gap, action: action
        ) { content }
    }

    private static var red: Tones { Tones(Tones.Tone(text: voiceRed, fill: .clear, edge: .clear)) }

    private var quiet: Tones { Tones(Tones.Tone(text: look.low, fill: .clear, edge: look.line)) }
}
