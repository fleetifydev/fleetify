import FleetifyCore
import SwiftUI

/// The conversations of Claude's command line that the session can go on with.
struct HistoryMenu: View {
    @Bindable var draft: DraftModel
    /// How high the menu can be.
    let highest: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        // Asked for again whenever the core tells of something.
        let _ = draft.changes
        let list = draft.core.conversations(typed: draft.search)
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 0) {
                SetupHeading(text: "Resume from Claude CLI", size: 10.5, weight: .semibold, spacing: 0.3)
                Spacer(minLength: 8)
                if list.isLoading { Line("Loading…", 10.5, .medium).foregroundStyle(look.dim) }
            }
            .padding(.top, 8)
            .padding(.bottom, 6)
            .padding(.horizontal, 12)
            Group {
                scopes(hereOnly: list.hereOnly)
                accounts(of: list)
                BareField(hint: "Search conversations…", size: SetupText.size, text: $draft.search)
                    .padding(.horizontal, 9)
                    .frame(height: 24)
                    .onCard(radius: 5, look.ink(0.04), line: look.line)
            }
            .padding(.horizontal, 10)
            .padding(.bottom, 6)
            if let says = list.says {
                Line(says, 12)
                    .foregroundStyle(look.low)
                    .padding(.top, 12)
                    .padding(.bottom, 16)
                    .padding(.horizontal, 14)
                    .frame(maxWidth: .infinity)
            }
            if !list.rows.isEmpty {
                AtMost(height: SetupText.list(most: 360, in: highest, rest: 134)) {
                    // There can be hundreds.
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(list.rows, id: \.key) { row($0) }
                    }
                    .padding(.top, 2)
                    .padding(.bottom, 6)
                    .padding(.horizontal, 6)
                }
            }
        }
        .padding(4)
    }

    private func scopes(hereOnly: Bool) -> some View {
        HStack(spacing: 0) {
            scope("All projects", isOn: !hereOnly) { draft.act { $0.listHereOnly(yes: false) } }
            Rectangle().fill(look.line).frame(width: 1)
            scope("This folder", isOn: hereOnly) { draft.act { $0.listHereOnly(yes: true) } }
        }
        .frame(height: 24)
        .onCard(radius: 6, .clear, line: look.line)
    }

    private func scope(_ name: String, isOn: Bool, _ action: @escaping @MainActor () -> Void) -> some View {
        Press(name, radius: 6, action: action) { _ in
            Words(name, SetupText.size, .medium)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .lit(isOn, rest: 0.03, look)
        }
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }

    private func accounts(of list: ConversationList) -> some View {
        Wrapped(gap: 4) {
            account("All", count: list.count, isOn: !list.accounts.contains(where: \.isOn)) {
                draft.act { $0.listAccount(name: nil) }
            }
            ForEach(list.accounts, id: \.name) { one in
                account(one.name, tone: one.tone, count: one.count, isOn: one.isOn) {
                    draft.act { $0.listAccount(name: one.name) }
                }
            }
        }
    }

    private func account(
        _ name: String, tone: UInt8? = nil, count: Int, isOn: Bool, _ action: @escaping @MainActor () -> Void
    ) -> some View {
        Press(name, radius: 5, action: action) { _ in
            HStack(spacing: 5) {
                if let tone { dot(5, tone) }
                Words(name, 11, .medium)
                Text(verbatim: String(count)).font(.code(10, .medium)).foregroundStyle(look.dim)
            }
            .padding(.horizontal, 8)
            .frame(height: 20)
            .lit(isOn, rest: 0.04, look)
            .onCard(radius: 5, .clear, line: look.line)
        }
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }

    /// The dot that stands for an account.
    private func dot(_ size: CGFloat, _ tone: UInt8) -> some View {
        Circle().fill(look.ink(Double(tone) / 100)).frame(width: size, height: size)
    }

    private func row(_ one: ConversationRow) -> some View {
        SetupItem(
            name: one.summary, radius: 6, fill: look.ink(0.04), rest: look.ink(one.isOn ? 0.07 : 0)
        ) {
            draft.resume(one)
        } content: {
            HStack(spacing: 9) {
                VStack(alignment: .leading, spacing: 3) {
                    Line(one.summary, 12.5, .medium).foregroundStyle(look.high)
                    about(one)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if one.isOn { Icon(.check, 12, stroke: 2.4).foregroundStyle(look.high) }
            }
            .padding(.vertical, 8)
            .padding(.leading, 14)
            .padding(.trailing, 10)
            .overlay(alignment: .leading) {
                box(1)
                    .fill(look.ink(Double(one.tone) / 100))
                    .frame(width: 2)
                    .padding(.vertical, 8)
                    .padding(.leading, 5)
            }
        }
        .accessibilityAddTraits(one.isOn ? .isSelected : [])
    }

    private func about(_ one: ConversationRow) -> some View {
        HStack(spacing: 6) {
            code(one.age).fixedSize()
            code("·").opacity(0.4)
            HStack(spacing: 4) {
                dot(4, one.tone)
                code(one.account)
            }
            .foregroundStyle(look.low)
            .fixedSize()
            if let folder = one.folder {
                code("·").opacity(0.4)
                code(folder.name)
                    .foregroundStyle(look.low)
                    .modifier(AsWideAs(most: 180))
                    .help(folder.path)
            }
        }
        .foregroundStyle(look.dim)
    }

    private func code(_ text: String) -> Line { Line(text, 10.5, isCode: true) }
}

extension ConversationRow {
    /// Two accounts can have the same conversation.
    fileprivate var key: String { "\(id) \(account)" }
}

extension View {
    /// The colours of one of several values, which is picked or not.
    fileprivate func lit(_ isOn: Bool, rest: Double, _ look: Look) -> some View {
        foregroundStyle(isOn ? look.high : look.low)
            .background(look.ink(isOn ? 0.1 : rest))
            .moves(Motion.Easing.ease.animation(0.1), with: isOn)
    }
}
