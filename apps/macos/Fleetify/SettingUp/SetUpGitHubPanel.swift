import FleetifyCore
import SwiftUI

/// Signing in to GitHub (`GithubWidget`).
struct SetUpGitHubPanel: View {
    let setUp: SetUpModel

    @Environment(\.look) private var look

    private var gitHub: GitHubLook { setUp.chat.gitHub }
    private var waitsFor: GitHubMethod? { gitHub.attempt?.by }

    var body: some View {
        let text = look.theme.color.text
        SetUpPanel {
            HStack(spacing: 10) {
                Icon(.github, 14).foregroundStyle(text.page)
                Line("GitHub", 12.5, .medium).foregroundStyle(look.high)
                Spacer(minLength: 0)
                Line("Pick one", 11).foregroundStyle(text.pageTertiary)
            }
            .padding(.vertical, 11)
            .padding(.horizontal, 12)
            VStack(spacing: 7) {
                oauth
                cli
            }
            .padding(EdgeInsets(top: 0, leading: 12, bottom: 11, trailing: 12))
            if let attempt = gitHub.attempt {
                Group {
                    if attempt.by == .oauth { waiting } else { code(attempt) }
                }
                .padding(.vertical, 11)
                .padding(.horizontal, 12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .onCard(radius: 8, .white.opacity(0.03), line: .white.opacity(0.08))
                .padding(EdgeInsets(top: 0, leading: 12, bottom: 11, trailing: 12))
            } else if let error = gitHub.error ?? (setUp.isStopped ? "Stopped waiting for gh auth." : nil) {
                Paragraph(error, 11)
                    .foregroundStyle(SetUpLook.red.opacity(0.92))
                    .padding(EdgeInsets(top: 0, leading: 12, bottom: 10, trailing: 12))
            }
            SetUpFoot(above: 8, gap: 8) {
                SetUpWordsPress(says: "Skip — pick later", size: 11.5) { setUp.core.skipGitHub() }
                    .disabled(waitsFor != nil)
                    .opacity(waitsFor == nil ? 1 : 0.5)
                    .padding(.horizontal, 11)
                    .frame(height: 26)
                Spacer(minLength: 0)
                if waitsFor == .cli {
                    SetUpQuiet(name: "Stop waiting", height: 26, beside: 11, size: 11.5, edge: 0.1) {
                        setUp.stopWaiting()
                    }
                }
            }
        }
    }

    // MARK: The two ways

    private var oauth: some View {
        let tones = SetUpTones.lit(look)
        return way("Connect with GitHub", isEnabled: waitsFor == nil, isOff: waitsFor == .cli) {
            setUp.connect(by: .oauth)
        } mark: {
            if waitsFor == .oauth { Loader(size: 14, stroke: 2, color: tones.text) } else { Icon(.github, 14) }
        } ground: { _ in
            (tones.fill, .clear, tones.text)
        }
    }

    private var cli: some View {
        let isThere: Bool
        var says = "Use GitHub CLI"
        switch gitHub.cli {
        case .signedIn(let login): (isThere, says) = (true, "Use GitHub CLI · @\(login)")
        case .signedOut: isThere = true
        case .unknown, .missing: isThere = false
        }
        let surface = look.theme.color.surface
        return way(says, isEnabled: isThere && waitsFor == nil, isOff: !isThere || waitsFor == .oauth) {
            setUp.connect(by: .cli)
        } mark: {
            if waitsFor == .cli || gitHub.cli == .unknown {
                Loader(size: 14, stroke: 2, color: look.high)
            } else {
                Icon(.terminal, 14)
            }
        } ground: { isHovered in
            (isHovered ? surface.secondary : surface.page, look.theme.color.border.strong, look.high)
        }
        .overlay(alignment: .trailing) {
            if gitHub.cli == .missing {
                Line("NOT INSTALLED", 10, spacing: 0.04)
                    .foregroundStyle(.white.opacity(0.75))
                    .padding(.vertical, 3)
                    .padding(.horizontal, 7)
                    .background(box(4).fill(.white.opacity(0.1)))
                    .fixedSize()
                    .opacity(0.55)
                    .padding(.trailing, 11)
                    .allowsHitTesting(false)
            }
        }
    }

    /// A way to sign in, with its fill, its edge and its words' colour.
    private func way(
        _ says: String, isEnabled: Bool, isOff: Bool, action: @escaping @MainActor () -> Void,
        @ViewBuilder mark: () -> some View,
        ground: @escaping (Bool) -> (fill: Color, edge: Color, text: Color)
    ) -> some View {
        let mark = mark()
        return Press(says, radius: 8, ring: .own, action: action) { isHovered in
            let tones = ground(isHovered)
            Line(says, 13, .semibold)
                .frame(maxWidth: .infinity)
                .frame(height: 38)
                .overlay(alignment: .leading) { mark.padding(.leading, 13) }
                .foregroundStyle(tones.text)
                .onCard(radius: 8, tones.fill, line: tones.edge)
                .opacity(isOff ? 0.55 : 1)
                .moves(SetUpLook.quick, with: isHovered)
        }
        .disabled(!isEnabled)
    }

    // MARK: While it waits

    private var waiting: some View {
        let text = look.theme.color.text
        return HStack(spacing: 10) {
            Loader(size: 13, stroke: 2, color: text.pageSecondary)
            VStack(alignment: .leading, spacing: 2) {
                Line("Waiting for GitHub authorization…", 12.5, leading: 1.3).foregroundStyle(look.high)
                Paragraph("Complete the flow in your browser, or cancel to try again.", 11)
                    .foregroundStyle(text.pageTertiary)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            SetUpQuiet(name: "Cancel") { setUp.core.stopConnectingGitHub() }
        }
    }

    @ViewBuilder private func code(_ attempt: GitHubAttempt) -> some View {
        let text = look.theme.color.text
        VStack(alignment: .leading, spacing: 0) {
            Line(attempt.code == nil ? "STARTING GH AUTH…" : "ONE-TIME CODE", 11, spacing: 0.06)
                .foregroundStyle(text.pageTertiary)
                .padding(.bottom, 6)
            if let code = attempt.code {
                HStack(spacing: 10) {
                    Line(code, 18, .bold, spacing: 0.18, isCode: true)
                        .foregroundStyle(look.high)
                        .padding(.vertical, 4)
                        .padding(.horizontal, 10)
                        .background(box(6).fill(.white.opacity(0.06)))
                    Copies(text: code) { isCopied, copy in
                        SetUpQuiet(name: isCopied ? "Copied" : "Copy", action: copy)
                    }
                    if let page = attempt.page {
                        SetUpQuiet(name: "Open browser", icon: .externalLink) { openPage(page) }
                            .accessibilityAddTraits(.isLink)
                    }
                }
                Paragraph(
                    "Paste this code into the GitHub tab that just opened, then come back here — we'll continue "
                        + "automatically once you authorize.", 11.5, leading: 1.45
                )
                .foregroundStyle(text.pageTertiary)
                .padding(.top, 8)
            } else {
                HStack(spacing: 8) {
                    Loader(size: 13, stroke: 2, color: text.pageSecondary)
                    Line("Waiting for the device code…", 12)
                }
                .foregroundStyle(text.pageSecondary)
            }
        }
    }
}

/// What the user answered to GitHub.
struct SetUpGitHubAnswer: View {
    let answer: SetUpGitHub

    @Environment(\.look) private var look

    var body: some View {
        let text = look.theme.color.text
        HStack(spacing: 10) {
            Icon(.github, 13).foregroundStyle(text.pageSecondary)
            Line("GitHub", 12, .medium).foregroundStyle(look.high)
            Spacer(minLength: 0)
            switch answer {
            case .connected(let login?):
                HStack(spacing: 6) {
                    Icon(.check, 11, stroke: 2.6).foregroundStyle(rgb(0x4ade80, 0.92))
                    Line("@\(login)", 11).foregroundStyle(text.pageSecondary)
                }
            case .connected: Line("—", 11).foregroundStyle(text.pageTertiary)
            case .skipped, .open: Line("Skipped", 11).foregroundStyle(text.pageTertiary)
            }
        }
        .padding(.vertical, 10)
        .padding(.horizontal, 12)
        .onCard(radius: 10, .white.opacity(0.02), line: .white.opacity(0.08))
        .padding(.top, 12)
    }
}
