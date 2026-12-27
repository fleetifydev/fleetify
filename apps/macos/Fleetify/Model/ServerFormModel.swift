import FleetifyCore
import Observation

/// What a server is added or changed with (`remote/connection-dialog.tsx`).
@MainActor
@Observable
final class ServerFormModel: PageForm {
    /// What became of trying the server out.
    enum Tested: Equatable {
        case reached(String)
        case failed(String, output: String?)
    }

    /// The fields of `ServerForm`, to be changed.
    struct Filled: Equatable {
        var name: String
        var source: ServerSource
        var alias: String
        var host: String
        var user: String
        var port: String
        var keyFile: String
        var folder: String
        var mode: ServerMode
        var policy: ServerPolicy
        var sendsKeys: Bool

        init(_ form: ServerForm) {
            name = form.name
            source = form.source
            alias = form.alias
            host = form.host
            user = form.user
            port = form.port
            keyFile = form.keyFile
            folder = form.folder
            mode = form.mode
            policy = form.policy
            sendsKeys = form.sendsKeys
        }

        var form: ServerForm {
            ServerForm(
                name: name, source: source, alias: alias, host: host, user: user, port: port, keyFile: keyFile,
                folder: folder, mode: mode, policy: policy, sendsKeys: sendsKeys
            )
        }
    }

    /// The server to change.
    let id: String?
    let choices: ServerChoices
    /// What is filled in. Once it is another, it hasn't been tried out.
    var filled: Filled {
        didSet {
            guard filled != oldValue else { return }
            tested = nil
            tried = nil
        }
    }
    /// The hosts to pick from.
    let host: Choices
    private(set) var error: String?
    private(set) var isSaving = false
    private(set) var tested: Tested?
    var showsOutput = false
    /// The host it was opened with, which the config may not have any more.
    private let given: String?
    private var hosts: [SshHost] = []
    /// The name is the picked host's until the user types one.
    private var isNameTyped: Bool
    /// It is being tried out.
    private var testing: ServerTrial?
    /// How it was tried out as it is filled in now.
    @ObservationIgnored private var tried: ServerTrial?
    @ObservationIgnored private let closed: () -> Void
    @ObservationIgnored private let core: Core

    init(core: Core, id: String?, form: ServerForm, closed: @escaping () -> Void) {
        self.core = core
        self.id = id
        filled = Filled(form)
        self.closed = closed
        choices = core.serverChoices()
        isNameTyped = id != nil
        given = form.alias.isEmpty ? nil : form.alias
        host = Choices("Host", Self.options(given, []), picked: form.alias, hasHint: true)
        host.changed = { [weak self] in self?.pick(host: $0) }
        Task {
            hosts = await core.sshHosts()
            host.offer(Self.options(given, hosts))
        }
    }

    /// What says so comes before the hosts.
    private static func options(_ given: String?, _ hosts: [SshHost]) -> [Choices.Option] {
        var options = [Choices.Option(id: "", name: "Pick a host")]
        for alias in (given.map { [$0] } ?? []) + hosts.map(\.alias) {
            let option = Choices.Option(id: alias, name: alias)
            if !options.contains(option) { options.append(option) }
        }
        return options
    }

    var title: String { id == nil ? "Add server" : "Edit server" }

    var name: String {
        get { filled.name }
        set {
            guard newValue != filled.name else { return }
            isNameTyped = true
            filled.name = newValue
        }
    }

    private func pick(host alias: String) {
        guard alias != filled.alias else { return }
        filled.alias = alias
        if !isNameTyped { filled.name = alias }
    }

    /// What is said under the hosts.
    var aboutHost: String? {
        if given == nil, hosts.isEmpty { return "No unsaved hosts in ~/.ssh/config." }
        let place = hosts.first { $0.alias == filled.alias }?.place
        return place?.isEmpty == false ? place : nil
    }

    // MARK: Trying it out

    var isTesting: Bool { testing != nil }

    func test() {
        guard testing == nil else { return }
        error = core.serverFormError(form: filled.form)
        guard error == nil, let trial = core.tryServer(form: filled.form) else { return }
        tested = nil
        tried = nil
        showsOutput = false
        testing = trial
        let asked = filled
        Task {
            let outcome = await trial.outcome()
            guard testing === trial else { return }
            testing = nil
            switch outcome {
            case .refused(let why): error = why
            case .stopped: break
            // It says nothing of what was filled in since.
            case _ where filled != asked: break
            case .reached(let says): (tested, tried) = (.reached(says), trial)
            case .failed(let why, let output): (tested, tried) = (.failed(why, output: output), trial)
            }
        }
    }

    /// Nobody is asked anything for it any more.
    func stopTest() {
        testing?.stop()
        testing = nil
    }

    // MARK: The end of it

    func save() {
        guard !isSaving else { return }
        error = core.serverFormError(form: filled.form)
        guard error == nil else { return }
        isSaving = true
        Task {
            error = await core.saveServer(id: id, form: filled.form, trial: tried)
            isSaving = false
            if error == nil { close() }
        }
    }

    /// Not while it is being saved: how that goes is to be seen.
    func close() {
        guard !isSaving else { return }
        stopTest()
        closed()
    }
}
