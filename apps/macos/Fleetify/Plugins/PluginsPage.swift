import FleetifyCore
import SwiftUI

/// The page of the plugins. Its dialogs lie over it alone: the sidebar stays in
/// use beside it.
struct PluginsPage: View {
    let app: AppModel
    let plugins: PluginsModel

    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            Group {
                if let page = plugins.page {
                    PluginPageView(app: app, plugins: plugins, page: page).id(ObjectIdentifier(page))
                } else {
                    lists
                }
            }
            // The keyboard stays in the dialog.
            .disabled(plugins.form != nil || plugins.review != nil)
            PluginDialogs(plugins: plugins)
        }
        .task { await plugins.follow() }
    }

    private var lists: some View {
        PluginColumn(widest: 1080, beside: 32, below: 56, comesFrom: 8) {
            head
            switch plugins.view {
            case .discover: PluginDiscover(plugins: plugins)
            case .installed: PluginInstalledList(app: app, plugins: plugins)
            case .sources: PluginSources(app: app, plugins: plugins)
            }
        }
        // Each view starts at its top.
        .id(plugins.view)
    }

    private var head: some View {
        HStack(alignment: .top, spacing: 16) {
            VStack(alignment: .leading, spacing: 4) {
                Line(plugins.view.rawValue, 22, .semibold, spacing: -0.01, leading: 1.1)
                    .foregroundStyle(look.high)
                    .accessibilityAddTraits(.isHeader)
                Line(plugins.view.about, 12, leading: 1.45).foregroundStyle(look.dim)
            }
            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 6) {
                let count = plugins.look.installs.count
                pill(.installed, .check, count > 0 ? "Installed \(count)" : "Installed")
                pill(.sources, .settings, "Sources")
            }
        }
        .padding(.bottom, 18)
    }

    private func pill(_ view: PluginsView, _ icon: Glyph, _ says: String) -> some View {
        let isOn = plugins.view == view
        return PluginButton(name: says, skin: .quiet(look.med, look, isOn: isOn), above: 5, beside: 10) {
            plugins.show(view)
        } content: {
            Icon(icon, 11)
            Line(says, 11.5, .medium)
        }
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }
}

/// The column in the middle of the page, which scrolls and comes up from a little
/// below.
struct PluginColumn<Content: View>: View {
    let widest: CGFloat
    let beside: CGFloat
    let below: CGFloat
    let comesFrom: CGFloat
    /// It starts at its top again when this changes.
    var place = 0
    @ViewBuilder let content: Content

    var body: some View {
        VStack(spacing: 0) {
            // The window is moved by it.
            Color.clear.frame(height: 44)
            ThinScroll {
                VStack(alignment: .leading, spacing: 0) { content }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.top, 4)
                    .padding(.horizontal, beside)
                    .padding(.bottom, below)
                    .frame(maxWidth: widest)
                    .frame(maxWidth: .infinity)
            }
            .id(place)
        }
        .comesIn(Motion.Easing.arrive.animation(0.26), from: CGSize(width: 0, height: comesFrom))
    }
}

// MARK: What is installed

private struct PluginInstalledList: View {
    let app: AppModel
    let plugins: PluginsModel

    @Environment(\.look) private var look

    var body: some View {
        let known = plugins.look
        if !known.hasInstalls, known.installsError == nil {
            PluginHint(text: "Loading installed plugins…", isLoading: true)
        } else {
            PluginNotices(plugins: plugins).padding(.bottom, 10)
            backups
            if let error = known.installsError { PluginWrong(why: error).padding(.bottom, 10) }
            if !known.installs.isEmpty {
                PluginList {
                    updates
                    ForEach(known.installs, id: \.id) { row in
                        PluginRowView(app: app, plugins: plugins, row: row, isLast: row.id == known.installs.last?.id)
                    }
                }
                // What is filled ends at the card's corners.
                .clipShape(box(10))
            } else if known.hasInstalls {
                PluginHint(
                    text: "Nothing installed yet",
                    more: "Go to Discover and pick something useful — an MCP, a skill, a workflow.", icon: .package
                )
            }
        }
    }

    /// How many can be updated, and the button that does it.
    @ViewBuilder private var updates: some View {
        let count = plugins.look.installs.count { $0.update != nil }
        if count > 0 {
            HStack(spacing: 0) {
                Line("\(count) \(count == 1 ? "update" : "updates") available", 12.5).foregroundStyle(look.med)
                Spacer(minLength: 0)
                PluginButton(name: "Update all", skin: .solid(6, look), above: 4, beside: 12) {
                    plugins.updateAll()
                } content: {
                    Line("Update all", 11.5, .semibold)
                }
            }
            .padding(.vertical, 10)
            .padding(.horizontal, 14)
            look.theme.color.border.sidebar.frame(height: 1)
        }
    }

    /// The folders with them that are still kept.
    @ViewBuilder private var backups: some View {
        if !plugins.look.backups.isEmpty {
            VStack(alignment: .leading, spacing: 0) {
                PluginCaption("Backups of your changes (kept 30 days)").padding(.bottom, 4)
                ForEach(plugins.look.backups, id: \.path) { backup in
                    Paragraph("\(backup.plugin) · \(when(backup)) · \(backup.path)", 12, leading: 1.6)
                        .foregroundStyle(look.med)
                        .padding(.leading, 18)
                }
            }
            .padding(.bottom, 10)
        }
    }

    private func when(_ backup: PluginBackupRow) -> String {
        guard let at = backup.movedAt else { return "" }
        let writes = DateFormatter()
        writes.locale = Locale(identifier: "en_US_POSIX")
        writes.dateFormat = "M/d/yyyy, h:mm:ss a"
        return writes.string(from: Date(timeIntervalSince1970: Double(at) / 1000))
    }
}

/// Where the user's changes to a plugin's files were moved just now.
struct PluginNotices: View {
    let plugins: PluginsModel

    @Environment(\.look) private var look

    var body: some View {
        if !plugins.look.notices.isEmpty {
            VStack(spacing: 6) {
                ForEach(plugins.look.notices, id: \.plugin) { notice in
                    HStack(spacing: 8) {
                        Paragraph("Your changes to \(notice.plugin) were moved to \(notice.path)", 12)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        Press("Dismiss", radius: 2, ring: .own) {
                            plugins.dismiss(notice)
                        } content: { _ in
                            Line("×", 12).foregroundStyle(look.dim)
                        }
                    }
                    .foregroundStyle(look.high)
                    .modifier(PluginCautionBox(above: 8))
                }
            }
        }
    }
}

/// An installed plugin, and what can be done without going to its page.
private struct PluginRowView: View {
    let app: AppModel
    let plugins: PluginsModel
    let row: PluginRow
    let isLast: Bool

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 14) {
            PluginTile(address: row.icon, size: 30, radius: 7, across: 18, mark: 14).allowsHitTesting(false)
            words.allowsHitTesting(false)
            controls
        }
        .padding(.vertical, 14)
        .padding(.horizontal, 16)
        .background {
            Press(row.title, radius: 9, ring: .own) {
                plugins.open(row.address)
            } content: { _ in
                Color.clear.frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .modifier(PluginRowFill())
        if !isLast { look.theme.color.border.sidebar.frame(height: 1) }
    }

    private var words: some View {
        VStack(alignment: .leading, spacing: 4) {
            Line(row.title, 13, .medium, leading: 1.35).foregroundStyle(look.high)
            places
                .opacity(row.isOn ? 1 : 0.45)
                .moves(Motion.Easing.ease.animation(0.15), with: row.isOn)
            HStack(spacing: 8) {
                Line(row.about, 11).foregroundStyle(look.ghost)
                if let update = row.update { Line(update, 11).foregroundStyle(pluginFresh) }
            }
            if let held = row.held { note(held, pluginCaution) }
            if let failure = row.failure { note(failure, settingsRed) }
        }
        .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
    }

    private func note(_ text: String, _ color: Color) -> some View {
        Paragraph(text, 11).foregroundStyle(color).padding(.top, -1)
    }

    /// Where it is active.
    @ViewBuilder private var places: some View {
        if row.places.isEmpty {
            Line("No active scopes", 11.5).foregroundStyle(look.dim)
        } else {
            Wrapped(gap: 5) {
                ForEach(Array(row.places.enumerated()), id: \.offset) { _, place in
                    Line(place.name, 10, isCode: true)
                        .foregroundStyle(look.high)
                        .padding(.leading, 7)
                        .padding(.trailing, 5)
                        .frame(height: 16)
                        .onCard(radius: 9, look.srf2, line: look.line)
                }
            }
        }
    }

    private var controls: some View {
        HStack(spacing: 14) {
            PluginSwitch(
                name: row.isOn ? "Disable plugin" : "Enable plugin",
                hint: row.isOn
                    ? "Plugin enabled — click to unmaterialise everywhere"
                    : "Plugin disabled — click to re-materialise",
                isOn: row.isOn, isBusy: row.isSwitching
            ) { plugins.turn(row) }
            if let signIn = row.signIn { SignInMark(app: app, plugins: plugins, signIn: signIn) }
            if row.update != nil {
                PluginButton(
                    name: "Update", skin: .outline(pluginFresh, pluginFresh.opacity(0.45), radius: 5), above: 3,
                    beside: 9, hint: row.wantsALook ? "Review & update" : "Update"
                ) {
                    plugins.update(row.id)
                } content: {
                    Line("Update", 11, .semibold)
                }
            }
            PluginMark(title: "Open detail", icon: .settings, color: look.dim) { plugins.open(row.address) }
            if !row.isKept {
                PluginMark(title: "Uninstall…", icon: .trash, color: settingsRed) {
                    plugins.askToUninstall(row.id, row.title)
                }
            }
        }
    }
}

/// What connects a plugin's servers, in its row: only where one needs it.
private struct SignInMark: View {
    let app: AppModel
    let plugins: PluginsModel
    let signIn: PluginRowSignIn

    @Environment(\.look) private var look

    var body: some View {
        switch signIn {
        case .waiting: StandingPill(standing: .waits("Waiting…"))
        case .unknown(let why):
            button("Retry", hint: "Couldn't check its connections: \(why)") { plugins.core.retryServers() }
        case .connect(let server, let isGithub, let error):
            button("Connect", hint: error ?? "Connect \(server)") {
                if isGithub { app.connectGitHub(for: server) } else { plugins.connect(server) }
            }
        }
    }

    private func button(_ name: String, hint: String, _ press: @escaping @MainActor () -> Void) -> some View {
        PluginButton(
            name: name, skin: .outline(look.high, look.line, radius: 5), above: 3, beside: 9, hint: hint, action: press
        ) {
            Line(name, 11, .semibold)
        }
    }
}

/// Fills a row under the pointer.
private struct PluginRowFill: ViewModifier {
    @State private var isHovered = false
    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        content
            .background(
                look.srf.opacity(isHovered ? 1 : 0).moves(Motion.Easing.ease.animation(0.08), with: isHovered)
            )
            .hovers($isHovered)
    }
}

// MARK: Where plugins come from

private struct PluginSources: View {
    let app: AppModel
    let plugins: PluginsModel

    @Environment(\.look) private var look

    var body: some View {
        let known = plugins.look
        HStack(spacing: 0) {
            Spacer(minLength: 0)
            PluginButton(name: "Add source", skin: .solid(7, look), above: 6, beside: 12) {
                plugins.addSource()
            } content: {
                Icon(.plus, 12)
                Line("Add source", 12.5, .semibold)
            }
        }
        .padding(.bottom, 14)
        if let error = known.sourcesError { PluginWrong(why: error).padding(.bottom, 14) }
        if known.hasSources {
            PluginList {
                if known.sources.isEmpty { none }
                ForEach(known.sources, id: \.id) { source in
                    row(source)
                    if source.id != known.sources.last?.id { look.theme.color.border.sidebar.frame(height: 1) }
                }
            }
        } else if known.sourcesError == nil {
            PluginHint(text: "Loading sources…", isLoading: true)
        }
    }

    private var none: some View {
        VStack(spacing: 4) {
            Line("No sources configured.", 12.5).foregroundStyle(look.low)
            HStack(spacing: 0) {
                Line("Click ", 11.5)
                Line("Add source", 11.5, .bold)
                Line(" to point Fleet at a GitHub repo containing a ", 11.5)
                Line("plugins.json", 11.5 * 0.92, isCode: true)
                    .foregroundStyle(look.med)
                    .padding(.horizontal, 5)
                    .background(box(3).fill(look.srf))
                Line(".", 11.5)
            }
            .foregroundStyle(look.ghost)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 24)
        .padding(.horizontal, 16)
    }

    private func row(_ source: PluginSourceRow) -> some View {
        HStack(spacing: 14) {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 8) {
                    Line(source.name, 13, .medium, leading: 1.35).foregroundStyle(look.high)
                    if source.isOfficial {
                        Icon(.shieldCheck, 13, stroke: 2.2)
                            .foregroundStyle(pluginGreen)
                            .help("Fleet Official — verified source")
                    }
                }
                if let about = source.about { Line(about, 12).foregroundStyle(look.low).padding(.top, 3) }
                Group {
                    if let link = source.link {
                        PluginLink(name: source.repository, to: link) {
                            Line(source.repository, 11, isCode: true)
                            Icon(.externalLink, 9)
                        }
                    } else {
                        Line(source.repository, 11, isCode: true)
                    }
                }
                .foregroundStyle(look.ghost)
                .padding(.top, 4)
            }
            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            controls(source)
        }
        .padding(.vertical, 14)
        .padding(.horizontal, 16)
    }

    private func controls(_ source: PluginSourceRow) -> some View {
        HStack(spacing: 14) {
            let state = source.isOn ? "Enabled" : "Disabled"
            PluginSwitch(name: state, hint: state, isOn: source.isOn) { plugins.turn(source) }
            Press("Refresh catalog", radius: 5, ring: .own, hint: "Refresh catalog") {
                plugins.refresh(source)
            } content: { _ in
                Group {
                    if source.isRefreshing {
                        GoingRound(icon: .refresh, size: 12, takes: 0.9)
                    } else {
                        Icon(.refresh, 12)
                    }
                }
                .foregroundStyle(look.dim)
                .frame(width: 24, height: 24)
            }
            .disabled(source.isRefreshing)
            if !source.isOfficial {
                PluginMark(title: "Delete source", icon: .trash, color: settingsRed) { askToRemove(source) }
            }
        }
    }

    private func askToRemove(_ source: PluginSourceRow) {
        app.ask(
            Dialog(
                title: "Remove the source “\(source.name)”?",
                message: "Plugins from this source will remain installed but updates will stop.", agree: "Remove",
                isDestructive: true
            ) { [plugins] _ in plugins.remove(source) }
        )
    }
}
