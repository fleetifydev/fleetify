import FleetifyCore
import Observation

/// What an MCP server is added or changed with (`settings/mcp-edit-dialog.tsx`).
@MainActor
@Observable
final class ToolFormModel: PageForm {
    /// A name with a value, in fields of their own.
    @MainActor
    @Observable
    final class Pair: Identifiable {
        var name: String
        var value: String

        init(_ pair: McpPair) {
            name = pair.name
            value = pair.value
        }
    }

    let isNew: Bool
    let kinds: [McpKindChoice]
    /// What the server is known to be able to do.
    let tools: [McpServerTool]

    var name: String
    var kind: McpKind
    var command: String
    /// One on each line.
    var args: String
    private(set) var env: [Pair]
    var url: String
    private(set) var headers: [Pair]
    var signIn: McpSignIn
    var clientId: String
    var clientSecret: String
    var metadataUrl: String
    /// A command that prints more headers.
    var helper: String
    /// The tools that run without asking.
    private(set) var unasked: [String]
    var isOn: Bool

    private(set) var error: String?
    private(set) var isSaving = false
    @ObservationIgnored private let edit: McpServerEdit
    @ObservationIgnored private let closed: () -> Void

    init(edit: McpServerEdit, kinds: [McpKindChoice], isNew: Bool, closed: @escaping () -> Void) {
        self.edit = edit
        self.kinds = kinds
        self.isNew = isNew
        self.closed = closed
        tools = edit.tools()
        let form = edit.form()
        name = form.name
        kind = form.kind
        command = form.command
        args = form.args
        env = form.env.map(Pair.init)
        url = form.url
        headers = form.headers.map(Pair.init)
        signIn = form.signIn
        clientId = form.clientId
        clientSecret = form.clientSecret
        metadataUrl = form.metadataUrl
        helper = form.helper
        unasked = form.unasked
        isOn = form.isOn
    }

    /// The arguments, for a field that can be closed.
    var openArgs: String? {
        get { args }
        set { args = newValue ?? "" }
    }

    /// The pairs that a server of this kind has.
    var pairs: [Pair] {
        get { kind == .stdio ? env : headers }
        set { if kind == .stdio { env = newValue } else { headers = newValue } }
    }

    func addPair() { pairs.append(Pair(McpPair(name: "", value: ""))) }

    func remove(_ pair: Pair) { pairs.removeAll { $0 === pair } }

    func turn(tool: String) {
        if unasked.contains(tool) { unasked.removeAll { $0 == tool } } else { unasked.append(tool) }
    }

    private var filled: McpForm {
        func read(_ pairs: [Pair]) -> [McpPair] { pairs.map { McpPair(name: $0.name, value: $0.value) } }
        return McpForm(
            name: name, kind: kind, command: command, args: args, env: read(env), url: url, headers: read(headers),
            signIn: signIn, clientId: clientId, clientSecret: clientSecret, metadataUrl: metadataUrl, helper: helper,
            unasked: unasked, isOn: isOn
        )
    }

    func save() {
        guard !isSaving else { return }
        error = nil
        isSaving = true
        Task {
            error = await edit.save(form: filled)
            isSaving = false
            if error == nil { close() }
        }
    }

    /// Not while it is being saved: how that goes is to be seen.
    func close() {
        if !isSaving { closed() }
    }
}

/// What an MCP bundle is, and the settings that it asks for before it is
/// installed (`settings/mcpb-install-dialog.tsx`).
@MainActor
@Observable
final class ToolBundleModel: PageForm {
    let name: String
    let version: String?
    let description: String?
    /// What installing it does.
    let about: String
    let settings: [McpBundleSetting]
    /// What is typed for each of them, and what is picked.
    var typed: [String]
    private(set) var turned: [Bool?]

    private(set) var error: String?
    private(set) var isInstalling = false
    @ObservationIgnored private let bundle: McpBundle
    @ObservationIgnored private let closed: () -> Void

    init(bundle: McpBundle, closed: @escaping () -> Void) {
        self.bundle = bundle
        self.closed = closed
        name = bundle.name()
        version = bundle.version()
        description = bundle.description()
        about = bundle.about()
        settings = bundle.settings()
        typed = settings.map { _ in "" }
        turned = settings.map { _ in nil }
    }

    /// Whether the yes or no at `nth` is a yes.
    func isOn(_ nth: Int) -> Bool { turned[nth] ?? settings[nth].isOn }

    func turn(_ nth: Int, on: Bool) { turned[nth] = on }

    func install() {
        guard !isInstalling else { return }
        error = nil
        isInstalling = true
        let answers = settings.indices.map { nth in
            settings[nth].isYesOrNo
                ? McpBundleAnswer.turned(isOn: turned[nth]) : McpBundleAnswer.typed(text: typed[nth])
        }
        Task {
            error = await bundle.install(answers: answers)
            isInstalling = false
            if error == nil { close() }
        }
    }

    /// Not while it is being installed: how that goes is to be seen.
    func close() {
        if !isInstalling { closed() }
    }
}
