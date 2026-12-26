import FleetifyCore
import SwiftUI

/// What there is to discover (`browse/BrowseTab.tsx`).
struct PluginDiscover: View {
    let app: AppModel
    let plugins: PluginsModel

    @Environment(\.look) private var look

    var body: some View {
        let known = plugins.look
        let error = known.sourcesError ?? known.catalogError
        if known.sources.isEmpty {
            if known.hasSources {
                PluginHint(
                    text: "No plugin sources yet.",
                    more: "Open Sources to add one — point it at any GitHub repo with a plugins.json."
                )
            } else if let error {
                PluginWrong(why: error, isWide: true).padding(.bottom, 18)
            } else {
                PluginHint(text: "Loading sources…", isLoading: true)
            }
        } else {
            let isLoading = plugins.catalog.isEmpty && known.isReadingCatalog
            PluginSearchField(plugins: plugins)
            kinds
            if let error { PluginWrong(why: error, isWide: true).padding(.bottom, 18) }
            if isLoading { PluginHint(text: "Loading catalog…", isLoading: true) }
            if let found = plugins.catalog.found {
                self.found(found, isLoading: isLoading)
            } else if let shelves = plugins.catalog.shelves {
                self.shelves(shelves)
            }
        }
    }

    /// The kinds that narrow the list.
    private var kinds: some View {
        Wrapped(gap: 6) {
            ForEach(plugins.catalog.kinds, id: \.kind) { kind in
                let isOn = plugins.kinds.contains(kind.kind)
                KindPill(kind: kind, isOn: isOn) { plugins.turn(kind.kind) }
                    // One that is on can be turned off, whatever became of the
                    // catalog.
                    .disabled(kind.count == 0 && !isOn)
            }
            if !plugins.kinds.isEmpty {
                Press("Clear", radius: 99, ring: .own) {
                    plugins.clearKinds()
                } content: { _ in
                    Line("Clear", 11)
                        .foregroundStyle(look.dim)
                        .padding(.vertical, 3)
                        .padding(.horizontal, 8)
                        .padding(1)
                        .overlay {
                            Capsule().strokeBorder(look.line, style: StrokeStyle(lineWidth: 1, dash: [3, 3]))
                        }
                }
                .padding(.leading, 4)
            }
        }
        .padding(.bottom, 22)
    }

    /// What the user looks for.
    @ViewBuilder
    private func found(_ cards: [PluginCard], isLoading: Bool) -> some View {
        let hasQuery = plugins.catalog.hasQuery
        let name = hasQuery ? "Results" : "Filtered"
        if !cards.isEmpty {
            part(name, count: cards.count) { list(cards) }
        } else if !isLoading {
            ShelfHead(name: name, count: 0)
            PluginHint(
                text: "No plugins match your filter.",
                more: hasQuery
                    ? "Try a different keyword or clear category filters."
                    : "Try a different category combination or clear the filter."
            )
        }
    }

    /// All there is, while the user looks for nothing.
    @ViewBuilder
    private func shelves(_ shelves: PluginShelves) -> some View {
        if !shelves.builtIn.isEmpty {
            part("Built-in", "Part of Fleetify: connect your account, nothing to add.") { list(shelves.builtIn) }
        }
        if !shelves.connectors.isEmpty {
            part("Connectors", "Services your agents use with your own account: add one, then connect.") {
                list(shelves.connectors)
            }
        }
        if let hero = shelves.hero {
            PluginHero(app: app, plugins: plugins, card: hero).padding(.bottom, 28)
        }
        if !shelves.picks.isEmpty {
            part("Editor's picks", "Hand-picked plugins worth trying.") {
                SidewaysScroll {
                    HStack(alignment: .top, spacing: 10) {
                        ForEach(shelves.picks, id: \.id) { card in
                            PluginCardView(app: app, plugins: plugins, card: card, shape: .narrow).frame(width: 230)
                        }
                    }
                    // All are as high as the highest.
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.bottom, 4)
                }
            }
        }
        if !shelves.code.isEmpty {
            part("Build with code", "Streamline your development workflow.") {
                CardColumns(count: 3, gap: 10) {
                    ForEach(shelves.code, id: \.id) { card in
                        PluginCardView(app: app, plugins: plugins, card: card, shape: .wide)
                    }
                }
            }
        }
        if !shelves.rest.isEmpty {
            part("Explore more", "Everything else in the catalog.") { list(shelves.rest) }
        }
    }

    private func list(_ cards: [PluginCard]) -> some View {
        CardColumns(count: 2, gap: 10) {
            ForEach(cards, id: \.id) { PluginCardView(app: app, plugins: plugins, card: $0, shape: .list) }
        }
    }

    /// Some of the cards under what they have in common.
    private func part(
        _ name: String, _ about: String? = nil, count: Int? = nil, @ViewBuilder cards: () -> some View
    ) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            ShelfHead(name: name, about: about, count: count)
            cards()
        }
        .padding(.bottom, 28)
    }
}

private struct ShelfHead: View {
    let name: String
    var about: String?
    var count: Int?

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Line(name.uppercased(), 10.5, .semibold, spacing: 0.1).accessibilityAddTraits(.isHeader)
                if let count { Line(String(count), 10.5, .medium, isCode: true) }
            }
            .foregroundStyle(look.ghost)
            if let about { Line(about, 11.5, leading: 1.4).foregroundStyle(look.low) }
        }
        .padding(.bottom, 12)
    }
}

/// The field to look for plugins with.
private struct PluginSearchField: View {
    @Bindable var plugins: PluginsModel

    @FocusState private var isFocused: Bool
    @Environment(\.look) private var look

    var body: some View {
        let hint = "Search plugins, skills, MCPs…"
        HStack(spacing: 7) {
            Icon(.search, 12).foregroundStyle(look.dim)
            TextField("", text: $plugins.query, prompt: Text(verbatim: hint).foregroundStyle(look.high.opacity(0.5)))
                .textFieldStyle(.plain)
                .font(.geist(12))
                .foregroundStyle(look.high)
                .tint(look.high)
                .focused($isFocused)
                .accessibilityLabel("Search plugins")
                .frame(height: 18)
            Line("⌘K", 10, isCode: true)
                .foregroundStyle(look.ghost)
                .padding(.vertical, 1)
                .padding(.horizontal, 5)
                .padding(1)
                .overlay(box(3).strokeBorder(look.theme.color.border.sidebar, lineWidth: 1))
        }
        .padding(.vertical, 8)
        .padding(.horizontal, 12)
        .onCard(radius: 8, look.srf, line: look.line)
        .contentShape(Rectangle())
        .onTapGesture { isFocused = true }
        .onChange(of: plugins.searches) { isFocused = true }
        .padding(.bottom, 22)
    }
}

/// A kind of what plugins bring, which narrows the list to it.
private struct KindPill: View {
    let kind: PluginKindCount
    let isOn: Bool
    let turn: @MainActor () -> Void

    @Environment(\.look) private var look
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        let ground = look.theme.color.surface.card
        Press(kind.name, radius: 99, ring: .own, action: turn) { isHovered in
            let fill = !isEnabled ? .clear : isOn ? look.high : isHovered ? look.srf : look.theme.color.surface.sidebar
            let edge = !isEnabled ? look.theme.color.border.sidebar : isOn ? look.high : look.line
            HStack(spacing: 6) {
                Line(kind.name, 11.5, isOn ? .semibold : .medium)
                    .foregroundStyle(!isEnabled ? look.ghost : isOn ? ground : look.high)
                Line(String(kind.count), 10, .medium, isCode: true)
                    .foregroundStyle(isOn && isEnabled ? ground.opacity(0.75) : look.ghost)
            }
            .padding(.vertical, 4)
            .padding(.horizontal, 10)
            .padding(1)
            .background(Capsule().fill(fill))
            .overlay(Capsule().strokeBorder(edge, lineWidth: 1))
            .moves(Motion.Easing.ease.animation(0.1), with: isHovered)
        }
        .fixedSize()
        .opacity(isEnabled ? 1 : 0.45)
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }
}

// MARK: The cards

extension AppModel {
    /// Goes to the page of one plugin.
    func openPlugin(_: PluginAddress) { notHereYet("A plugin's own page") }

    /// What the button on a plugin's card does.
    fileprivate func follow(_ card: PluginCard, in plugins: PluginsModel) {
        if card.lead == .get { plugins.offer(card.address) } else { openPlugin(card.address) }
    }
}

/// What makes a card: its surface, which opens the plugin's page.
private struct CardFrame: ViewModifier {
    let app: AppModel
    let card: PluginCard
    let radius: CGFloat
    /// It also fills in under the pointer, and not only at its edge.
    var fills = true

    @State private var isHovered = false
    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        let moving = Motion.Easing.ease.animation(fills ? 0.1 : 0.12)
        content
            .padding(1)
            .background {
                Press(card.title, radius: radius, ring: .own) {
                    app.openPlugin(card.address)
                } content: { _ in
                    ZStack {
                        if fills {
                            box(radius).fill(isHovered ? look.srf : look.theme.color.surface.sidebar)
                        } else {
                            HeroGround(radius: radius)
                        }
                        box(radius)
                            .strokeBorder(isHovered ? look.line : look.theme.color.border.sidebar, lineWidth: 1)
                    }
                    .moves(moving, with: isHovered)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
            .hovers($isHovered)
    }
}

/// The button of a card.
private struct CardLead: View {
    let app: AppModel
    let plugins: PluginsModel
    let card: PluginCard
    let beside: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        let says =
            switch card.lead {
            case .connect: "Connect"
            case .installed: "Installed"
            case .get: "Get"
            }
        PluginButton(
            name: "\(says): \(card.title)", skin: .solid(5, look), above: 3, beside: card.isInstalled ? 9 : beside
        ) {
            app.follow(card, in: plugins)
        } content: {
            Line(says, 11, .semibold)
        }
    }
}

/// What the cards of a part look like.
private enum CardShape {
    /// Its words are beside its icon.
    case list
    /// One of many beside each other.
    case narrow
    /// With more room, three in a row.
    case wide
}

private struct PluginCardView: View {
    let app: AppModel
    let plugins: PluginsModel
    let card: PluginCard
    let shape: CardShape

    @Environment(\.look) private var look

    var body: some View {
        switch shape {
        case .list: list
        case .narrow: narrow
        case .wide: wide
        }
    }

    private func tile(_ size: CGFloat, _ radius: CGFloat, _ across: CGFloat, _ mark: CGFloat) -> some View {
        PluginTile(address: card.icon, size: size, radius: radius, across: across, mark: mark)
            .allowsHitTesting(false)
    }

    private func lead(_ beside: CGFloat) -> some View {
        CardLead(app: app, plugins: plugins, card: card, beside: beside)
    }

    private var list: some View {
        HStack(spacing: 10) {
            tile(28, 6, 17, 13)
            VStack(alignment: .leading, spacing: 2) {
                Line(card.title, 12.5, .medium, leading: 1.3).foregroundStyle(look.high)
                Line(card.about, 11.5, leading: 1.4).foregroundStyle(look.dim)
            }
            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            .allowsHitTesting(false)
            lead(12)
        }
        .padding(.vertical, 10)
        .padding(.horizontal, 12)
        .modifier(CardFrame(app: app, card: card, radius: 9))
    }

    private var narrow: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                tile(28, 6, 17, 13)
                VStack(alignment: .leading, spacing: 1) {
                    Line(card.title, 12.5, .medium, leading: 1.2).foregroundStyle(look.high)
                    Line("by \(card.source)", 10.5, leading: 1.3).foregroundStyle(look.ghost)
                }
                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                .allowsHitTesting(false)
                lead(11)
            }
            .padding(.bottom, 8)
            about
            foot(10)
        }
        .padding(12)
        .frame(maxWidth: .infinity, minHeight: 130, maxHeight: .infinity, alignment: .topLeading)
        .modifier(CardFrame(app: app, card: card, radius: 10))
    }

    private var wide: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top, spacing: 0) {
                tile(36, 8, 22, 17)
                Spacer(minLength: 0)
                lead(12)
            }
            .padding(.bottom, 12)
            Line(card.title, 13, .medium, leading: 1.3)
                .foregroundStyle(look.high)
                .padding(.bottom, 4)
                .allowsHitTesting(false)
            about
            foot(8)
        }
        .padding(14)
        .frame(maxWidth: .infinity, minHeight: 138, maxHeight: .infinity, alignment: .topLeading)
        .modifier(CardFrame(app: app, card: card, radius: 10))
    }

    private var about: some View {
        Paragraph(card.about, 11.5, leading: 1.45)
            .lineLimit(2)
            .foregroundStyle(look.dim)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .allowsHitTesting(false)
    }

    /// The version and the first tag.
    private func foot(_ gap: CGFloat) -> some View {
        HStack(spacing: gap) {
            Line(card.version, 10.5).monospacedDigit()
            if let tag = card.tag {
                Line("·", 10.5).opacity(0.5)
                Line(tag, 10.5)
            }
        }
        .foregroundStyle(look.ghost)
        .padding(.top, 10)
        .allowsHitTesting(false)
    }
}

/// The one card over the others.
private struct PluginHero: View {
    let app: AppModel
    let plugins: PluginsModel
    let card: PluginCard

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 24) {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 8) {
                    Line("SPOTLIGHT", 10, .semibold, spacing: 0.12)
                    if let tag = card.tag {
                        Line("·", 10, .semibold).opacity(0.4)
                        Line(tag.uppercased(), 10, .semibold, spacing: 0.12).foregroundStyle(rgb(0xa78bfa))
                    }
                }
                .foregroundStyle(look.ghost)
                .padding(.bottom, 10)
                Paragraph(card.title, 26, .semibold, spacing: -0.015, leading: 1.15)
                    .foregroundStyle(look.high)
                    .padding(.bottom, 10)
                Paragraph(card.about, 13, leading: 1.55)
                    .lineLimit(3)
                    .foregroundStyle(look.dim)
                    .frame(maxWidth: 540, alignment: .leading)
                    .padding(.bottom, 18)
                Color.clear.frame(height: 32)
            }
            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            .allowsHitTesting(false)
            .overlay(alignment: .bottomLeading) { buttons }
            PluginTile(address: card.icon, size: 104, radius: 22, across: 60, mark: 44)
                .shadows([TokenShadow(.black.opacity(0.25), y: 10, blur: 30)], radius: 22)
                .allowsHitTesting(false)
        }
        .padding(.vertical, 28)
        .padding(.horizontal, 30)
        .modifier(CardFrame(app: app, card: card, radius: 14, fills: false))
    }

    private var buttons: some View {
        let says =
            switch card.lead {
            case .connect: "Connect"
            case .installed: "Installed"
            case .get: "Install"
            }
        return HStack(spacing: 8) {
            PluginButton(name: says, skin: .glassy(look.high, look.theme.color.surface.card), above: 8, beside: 16) {
                app.follow(card, in: plugins)
            } content: {
                Line(says, 12, .semibold, leading: 16 / 12)
            }
            PluginButton(name: "View details", skin: .quiet(look.med, look), above: 7, beside: 14) {
                app.openPlugin(card.address)
            } content: {
                Line("View details →", 12, .medium, leading: 16 / 12)
            }
        }
    }
}

/// The colours that run across the first card, and the light in its corner.
private struct HeroGround: View {
    let radius: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        let ground = look.theme.color.surface.sidebar
        let light = rgb(0x7c5dff)
        box(radius)
            .fill(ground)
            .overlay {
                LinearGradient(
                    stops: [.init(color: look.srf.opacity(0), location: 0), .init(color: look.srf, location: 1)],
                    startPoint: .topLeading, endPoint: .bottomTrailing
                )
            }
            .overlay(alignment: .topTrailing) {
                // To the corners of its square, and gone at 70 % of that.
                RadialGradient(
                    stops: [
                        .init(color: light.opacity(0.18), location: 0), .init(color: light.opacity(0), location: 1),
                    ],
                    center: .center, startRadius: 0, endRadius: 140 * 2.0.squareRoot() * 0.7
                )
                .frame(width: 280, height: 280)
                .offset(x: 40, y: -40)
            }
            .clipShape(box(radius))
    }
}
