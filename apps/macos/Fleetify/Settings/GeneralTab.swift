import FleetifyCore
import SwiftUI

/// Settings → General (`settings/general/`).
struct GeneralTab: View {
    let app: AppModel
    let settings: SettingsModel
    let general: GeneralModel
    let place: ScrollViewProxy

    /// The switch for the modes that never ask is pointed at.
    @State private var isLit = false
    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private static let bypass = "bypass"

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            SettingHeading("Startup")
            read { startup }
            SettingHeading("Sessions in other apps")
            ElsewhereCard(general: general)
            SettingHeading("Window")
            read { window }
            SettingHeading("Notifications")
            read { notifications }
            SettingHeading("Updates")
            read { updates }
            SettingHeading("Permissions")
            read { permissions }
            SettingHeading("Privacy")
            privacy
            SettingHeading("Attribution")
            read { attribution }
        }
        .task {
            if settings.takesWayToBypass() { await point() }
        }
    }

    /// Scrolls to the switch for the modes that never ask once the page stands
    /// still, and lights it up for a while.
    private func point() async {
        var waited = 0.0
        while !general.standsStill, waited < 1.5 {
            guard await rest(0.05) else { return }
            waited += 0.05
        }
        guard await rest(0.1) else { return }
        withAnimation(reduceMotion ? nil : Motion.Easing.ease.animation(0.35)) {
            place.scrollTo(Self.bypass, anchor: .center)
        }
        isLit = true
        if await rest(3) { isLit = false }
    }

    @ViewBuilder
    private func read(@ViewBuilder _ card: () -> some View) -> some View {
        if general.isRead { card() } else { LoadingCard() }
    }

    /// The row of one of the switches in the app's own file.
    private func row(
        _ of: AppSwitch,
        _ title: String,
        _ about: String,
        isLast: Bool = false,
        isInUse: Bool = true
    ) -> some View {
        SwitchRow(
            title, about, isOn: general.isOn(of), error: general.errors[.turned(of)], isLast: isLast, isInUse: isInUse
        ) {
            general.turn(of)
        }
    }

    // MARK: The groups

    private var startup: some View {
        SettingCard {
            row(.launchOnStartup, "Launch on system startup", "Open Fleetify when you sign in.")
            row(.restoreLastSession, "Restore last session", "Reopen the agent and workspace you were on.")
            SettingRow(
                "Default workspace folder", "New agents start here unless overridden.",
                error: general.errors[.folder], isLast: true
            ) {
                FolderField(general: general)
            }
        }
    }

    private var window: some View {
        SettingCard {
            row(
                .keepRunning, "Keep Fleetify running when you close the window",
                """
                Fleetify stays in the Dock, and your agents keep working. To quit, press ⌘Q, or right-click its \
                Dock icon and choose Quit.
                """, isLast: true
            )
        }
    }

    private var notifications: some View {
        let isInUse = general.isOn(.notifications) && !general.isOn(.doNotDisturb)
        return SettingCard {
            row(.notifications, "Desktop notifications", "Show OS notifications for agent events.")
            SettingRow("Completion sound", "Play a short ding when an agent finishes a task.") {
                HStack(spacing: 8) {
                    SettingButton("Test sound", .still(look), radius: 6, beside: 6, above: 6, hint: "Test sound") {
                        general.playSound()
                    } content: {
                        Icon(.volume, 12)
                    }
                    SettingSwitch(name: "Completion sound", isOn: general.hasSound) { general.turnSound() }
                }
            }
            row(
                .notifyOnErrors, "Notify on errors", "Alert when an agent crashes or hits a fatal error.",
                isInUse: isInUse
            )
            row(
                .notifyOnBudget, "Notify on budget warnings", "Alert when an agent approaches its budget cap.",
                isInUse: isInUse
            )
            row(.doNotDisturb, "Do Not Disturb", "Mute all notifications until you toggle off.", isLast: true)
        }
    }

    private var updates: some View {
        SettingCard {
            row(
                .automaticUpdates, "Automatic updates",
                """
                Check for updates when Fleetify starts and every six hours, and download them in the background.
                """
            )
            if let launch = app.launch { checks(launch) }
        }
    }

    private func checks(_ launch: LaunchModel) -> some View {
        let now = launch.updates
        return SettingRow("Check for updates", now.says, error: now.error, isLast: true) {
            HStack(spacing: 8) {
                if now.isReady {
                    SettingButton("Restart to update", .primary(look), beside: 14) {
                        launch.restartToUpdate()
                    } content: {
                        Line("Restart to update", 12, .semibold)
                    }
                }
                SettingButton("Check now", now.isReady ? .plain(look) : .primary(look), beside: 14) {
                    launch.checkForUpdates()
                } content: {
                    Line("Check now", 12, .semibold)
                }
                .disabled(!now.canCheck)
                .opacity(now.canCheck ? 1 : 0.55)
            }
        }
    }

    private var permissions: some View {
        SettingCard(below: 0) {
            SwitchRow(
                "Allow Bypass permissions mode",
                """
                Lets you pick Bypass permissions (and each agent's mode that never asks) in the mode menu. In that \
                mode the agent runs commands and edits files without asking you first.
                """,
                isOn: general.isOn(.bypassPermissions), error: general.errors[.turned(.bypassPermissions)], isLast: true
            ) {
                turnBypass()
            }
        }
        .overlay {
            // Its line is 1.5 points wide and 3 away.
            box(14.5)
                .strokeBorder(.white.opacity(isLit ? 0.85 : 0), lineWidth: 1.5)
                .padding(-4.5)
                .moves(Motion.Easing.ease.animation(0.4), with: isLit)
                .allowsHitTesting(false)
        }
        .id(Self.bypass)
        .padding(.bottom, 22)
    }

    /// Asks before the modes that never ask can be picked.
    private func turnBypass() {
        guard !general.isOn(.bypassPermissions) else { return general.turn(.bypassPermissions) }
        app.ask(
            Dialog(
                title: "Bypass permissions mode",
                agree: "Yes, I accept",
                cancel: "No, keep it off",
                warnings: [
                    """
                    In Bypass permissions mode the agent does not ask before it runs commands, edits or deletes \
                    files, or reaches the network. Nothing stops a wrong or harmful command.
                    """,
                    """
                    Use it only in a sandbox: a container or VM with limited internet access that you can easily \
                    restore if something breaks.
                    """,
                    "By turning it on, you take responsibility for everything an agent does in this mode.",
                ]
            ) { [general] _ in
                if !general.isOn(.bypassPermissions) { general.turn(.bypassPermissions) }
            }
        )
    }

    private var privacy: some View {
        SettingCard {
            sending(
                .dashboard, "Dashboard sync",
                """
                Shows your sessions on your fleetify.dev dashboard. Sends session titles (the folder name, or a name \
                you typed), project folder names, which agent and model each session uses, the kind of each agent \
                action, token usage and cost, and a heartbeat every minute while Fleetify is open, linked to your \
                account. Never your code, file contents, commands or API keys. On by default.
                """
            )
            sending(
                .analytics, "Product analytics",
                """
                Usage data that helps us see which features matter (for example, whether onboarding is too long), \
                linked to your account after you sign in. Never message content, API keys or file paths. Off by \
                default.
                """, isLast: true
            )
        }
    }

    private func sending(_ what: Sending, _ title: String, _ about: String, isLast: Bool = false) -> some View {
        SwitchRow(title, about, isOn: general.isSending(what), error: general.sendErrors[what], isLast: isLast) {
            general.turnSending(what)
        }
    }

    private var attribution: some View {
        SettingCard {
            row(
                .attribution, "Credit Fleetify in commits and pull requests",
                """
                Adds a "Co-Authored-By: Fleetify" line to commits Fleetify makes and a short footer to pull requests \
                it opens.
                """, isLast: true
            )
        }
    }
}

/// The switches for the sessions in other apps.
private struct ElsewhereCard: View {
    let general: GeneralModel

    var body: some View {
        let shows = general.showsElsewhere
        SettingCard {
            row(
                .all, "Show sessions from other apps",
                """
                Agent sessions you start in other apps, such as a terminal, appear in Fleet and stay in sync.
                """
            )
            if shows, general.rest == .failed {
                FailedRow(why: "Couldn't load the rest of these settings.") { general.readRest() }
                    .settingRow(isLast: false)
            }
            if case .read(let agents, _) = general.rest {
                ForEach(agents, id: \.id) { agent in
                    row(
                        .agent(id: agent.id), agent.name, "\(agent.name) sessions open outside Fleetify.",
                        isInUse: shows
                    )
                }
            }
            row(
                .seen, "Fleet can see them (read-only)",
                """
                Fleet knows which of them are open and what they are doing. It never sends them work or writes to them.
                """,
                isLast: true, isInUse: shows && general.isOn(.seen) != nil
            )
        }
    }

    private func row(
        _ of: ElsewhereSwitch,
        _ title: String,
        _ about: String,
        isLast: Bool = false,
        isInUse: Bool = true
    ) -> some View {
        let error = general.elsewhereErrors.contains(of) ? "Couldn't save this setting." : nil
        return SwitchRow(title, about, isOn: general.isOn(of) ?? true, error: error, isLast: isLast, isInUse: isInUse) {
            general.turn(of)
        }
    }
}

/// The folder new agents start in, and what forgets it while the pointer is on
/// it.
private struct FolderField: View {
    let general: GeneralModel

    @State private var isHovered = false
    @Environment(\.look) private var look

    var body: some View {
        let shown = general.folder ?? "Choose folder…"
        HStack(spacing: 0) {
            Press(shown, radius: 6) { general.askForFolder() } content: { _ in
                HStack(spacing: 6) {
                    Icon(.folder, 11)
                    Line(shown, 12)
                }
                .foregroundStyle(look.high)
                .padding(.vertical, 6)
                .padding(.horizontal, 10)
            }
            if isHovered, general.folder != nil {
                Rectangle().fill(look.line).frame(width: 1)
                Press("Clear default folder", radius: 0, hint: "Clear default folder") {
                    general.forgetFolder()
                } content: { isOver in
                    Icon(.x, 10)
                        .foregroundStyle(isOver ? look.high : look.dim)
                        .padding(.horizontal, 7)
                        .frame(maxHeight: .infinity)
                }
                .fixedSize(horizontal: true, vertical: false)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .hovers($isHovered)
        .onCard(radius: 6, look.srf, line: look.line)
        .modifier(AsWideAs(most: 260))
    }
}
