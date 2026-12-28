import FleetifyCore
import SwiftUI

/// How those stand that the user picked, and what is left to do about them
/// (`ScanWidget`).
struct SetUpCheck: View {
    let setUp: SetUpModel

    var body: some View {
        SetUpPanel {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(setUp.rows) { CheckRow(model: $0) }
                if !setUp.chat.isChecked {
                    SetUpButton(
                        name: "Continue", shape: SetUpButton.Shape(height: 28, beside: 14, radius: 6, gap: 6, size: 12),
                        arrow: 12
                    ) { setUp.core.goOn() }
                    .frame(maxWidth: .infinity, alignment: .trailing)
                    .padding(EdgeInsets(top: 10, leading: 8, bottom: 4, trailing: 8))
                }
            }
            .padding(4)
        }
    }
}

private struct CheckRow: View {
    private static let python = "https://www.python.org/downloads/"

    @Bindable var model: SetUpRowModel

    @Environment(\.look) private var look

    private var row: SetUpRow { model.row }

    var body: some View {
        if row.isVerifying {
            line(isProgram: true) { pill }
        } else {
            switch row.does {
            case .key(let hasKey): key(hasKey)
            case .address(let isRunning): address(isRunning)
            case _ where row.isProgram: program
            default: package
            }
        }
    }

    private var pill: SetUpPill { SetUpPill(mark: row.mark, says: row.says) }

    /// The row itself: what it is of, and what is at its end.
    private func line(isProgram: Bool, gap: CGFloat = 6, @ViewBuilder end: () -> some View) -> some View {
        HStack(spacing: isProgram ? 9 : 10) {
            Logo(tool: row.logo, size: isProgram ? 16 : 13)
            Words(row.name, isProgram ? 12 : 12.5, isProgram ? .semibold : .medium)
                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            HStack(spacing: gap) { end() }.fixedSize()
        }
        .foregroundStyle(look.high)
        .padding(.horizontal, isProgram ? 9 : 10)
        .frame(height: isProgram ? 30 : 34)
    }

    // MARK: A program

    private var program: some View {
        let isRunning = isRunning(row.signIn)
        return VStack(alignment: .leading, spacing: 0) {
            line(isProgram: true) {
                if !model.isPast, !isRunning {
                    if row.does == .install {
                        SetUpButton(name: "Install") { model.core.install(id: model.id) }
                    } else if case .signIn(let login) = row.does {
                        SetUpButton(name: "Sign in") { model.signIn(by: login) }
                    }
                }
                if isRunning { SetUpPill(mark: .running, says: "Signing in…") } else { pill }
            }
            Group {
                // One that went through shows as the row's check.
                if !model.isPast, let signIn = row.signIn, signIn.phase != .done, signIn.phase != .cancelled {
                    SignInPanel(
                        signIn: signIn, name: row.name, start: { model.core.signIn(id: model.id) },
                        cancel: { model.app.core.cancelAgentSignIn(agent: model.id, account: nil) },
                        send: { model.app.core.sendSignInCode(agent: model.id, account: nil, code: $0) }, isQuiet: true
                    )
                }
                if let form = model.keyForm { KeyFormView(app: model.app, form: form, name: row.name) }
                if model.isInTerminal {
                    CommandSignIn(
                        name: row.name, command: row.loginCommand, typed: row.typedToSignIn,
                        isChecking: model.isChecking, isStillOut: model.isStillOut
                    ) { model.check() }
                }
            }
            .padding(EdgeInsets(top: 2, leading: 34, bottom: 10, trailing: 9))
        }
    }

    // MARK: A package of Python's

    private var package: some View {
        line(isProgram: false) {
            if !model.isPast {
                if row.does == .getPython {
                    SetUpButton(name: "Get Python") { openPage(Self.python) }.accessibilityAddTraits(.isLink)
                } else if row.does == .setUp {
                    SetUpButton(name: "Setup") { model.core.install(id: model.id) }
                }
            }
            if row.does == .getPython { SetUpPill(mark: .bad, says: "Python required") } else { pill }
        }
    }

    // MARK: A key

    private func key(_ hasKey: Bool) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            line(isProgram: false, gap: 8) {
                if let entry = model.entry {
                    if entry.isSaving {
                        SetUpPill(mark: .running, says: "Testing key…")
                    } else if !entry.text.isEmpty {
                        SetUpPill(mark: .running, says: "Awaiting save")
                    } else {
                        SetUpPill(mark: .open, says: row.keyAction)
                    }
                } else if hasKey {
                    Line(model.preview ?? "•••••••", 11, spacing: 0.02, isCode: true)
                        .foregroundStyle(look.theme.color.text.pageTertiary)
                    if !model.isPast { SetUpWordsPress(says: "Edit Key") { model.open() } }
                    pill
                } else if model.isPast {
                    SetUpPill(mark: .open, says: row.keyAction)
                } else {
                    SetUpButton(name: row.keyAction) { model.open() }
                }
            }
            if let entry = model.entry, !entry.isSaving {
                EntryFields(model: model, entry: entry, gap: 7) {
                    if let page = row.keyPage {
                        SetUpWordsPress(says: row.keyPageSays, icon: .externalLink) { openPage(page) }
                            .accessibilityAddTraits(.isLink)
                    }
                }
                .padding(.bottom, 10)
            }
        }
    }

    // MARK: Ollama's address

    private func address(_ isRunning: Bool) -> some View {
        let entry = isRunning ? nil : model.entry
        return VStack(alignment: .leading, spacing: 0) {
            line(isProgram: false) {
                if !isRunning, !model.isPast {
                    if entry == nil, row.mark == .bad {
                        SetUpButton(name: "Download") { model.core.install(id: model.id) }
                    }
                    SetUpButton(name: entry == nil ? "Set URL" : "Cancel") {
                        if entry == nil { model.open() } else { model.close() }
                    }
                }
                if isRunning {
                    SetUpPill(mark: .good, says: "Ready")
                } else if entry != nil {
                    SetUpPill(mark: .running, says: "Awaiting URL…")
                } else {
                    pill
                }
            }
            if let entry {
                EntryFields(model: model, entry: entry, gap: 6) {}.padding(.bottom, 8)
            }
        }
    }
}

/// The field for a key or an address, and what goes with it.
private struct EntryFields<Before: View>: View {
    let model: SetUpRowModel
    @Bindable var entry: SetUpRowModel.Entry
    let gap: CGFloat
    @ViewBuilder let before: Before

    private enum Part { case account, text }

    @FocusState private var focus: Part?
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: gap) {
            before
            if entry.wantsAccount {
                boxed(TextField("", text: $entry.account, prompt: hint("Account ID")), .account, "Account ID")
            }
            HStack(spacing: 6) {
                if model.takesAddress {
                    boxed(TextField("", text: $entry.text, prompt: hint("http://localhost:11434")), .text, "URL")
                } else {
                    boxed(SecureField("", text: $entry.text, prompt: hint(model.row.keyHint)), .text, "API key")
                }
                SetUpButton(
                    name: "Save", shape: SetUpButton.Shape(height: 26, beside: 10),
                    says: entry.isSaving ? "Saving…" : "Save"
                ) { model.save() }
                .disabled(entry.isSaving || !entry.isWhole)
                // The address's row has its own.
                if !model.takesAddress {
                    SetUpQuiet(name: "Cancel", height: 26, beside: 10, edge: 0.1) { model.close() }
                }
            }
            if let error = entry.error { Paragraph(error, 11).foregroundStyle(SetUpLook.red) }
        }
        .padding(EdgeInsets(top: 4, leading: 33, bottom: 0, trailing: 10))
        .onAppear { if !entry.wantsAccount { focus = .text } }
        .onChange(of: focus) { _, focus in entry.hasKeyboard = focus != nil }
        .onChange(of: entry.takesKeyboard) { focus = .text }
    }

    private func hint(_ says: String) -> Text {
        Text(verbatim: says).foregroundStyle(look.high.opacity(0.5))
    }

    private func boxed(_ field: some View, _ part: Part, _ name: String) -> some View {
        field
            .textFieldStyle(.plain)
            .font(.geist(12))
            .foregroundStyle(look.high)
            .tint(look.high)
            .focused($focus, equals: part)
            .onSubmit { model.save() }
            .accessibilityLabel(name)
            .padding(.horizontal, 8)
            .frame(maxWidth: .infinity)
            .frame(height: 24)
            .onCard(radius: 5, .black.opacity(0.25), line: .white.opacity(0.1))
            // The room around the words is the field's too.
            .contentShape(Rectangle())
            .onTapGesture { focus = part }
    }
}
