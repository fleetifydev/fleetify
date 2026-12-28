import FleetifyCore
import Observation

/// The card that signs an agent in, whose turn stopped because it isn't signed
/// in (`components/chat/cli-login-card.tsx`).
@MainActor
@Observable
final class AgentSignInModel {
    private(set) var card: SignInCard
    private(set) var look: SignInLook
    /// The agent was asked whether it is signed in, and isn't yet.
    private(set) var isStillOut = false
    private(set) var isChecking = false
    /// It folds away, or did.
    private(set) var isGone: Bool
    /// For the key of a provider.
    let keys: KeyForm

    var geminiKey = ""
    private(set) var isSaving = false
    private(set) var geminiError: String?

    @ObservationIgnored private let core: Core
    @ObservationIgnored private var goes: Task<Void, Never>?

    init(core: Core, card: SignInCard) {
        self.core = core
        self.card = card
        look = core.signInLook(card: card)
        // One that is done as it comes into sight doesn't show.
        isGone = card.goesOn
        keys = KeyForm(core: core, agent: card.agent, account: card.account, providers: [], taken: {})
        keys.offer(look.keyProviders)
    }

    /// Follows the sign-in until the task that calls this is cancelled.
    func follow() async {
        core.signInCardShows(card: card)
        let updates = core.signInCard(card: card)
        await withTaskCancellationHandler {
            while let next = await updates.next() {
                keys.offer(next.keyProviders)
                look = next
            }
        } onCancel: {
            updates.close()
        }
    }

    /// Takes the card as it is now.
    func take(_ next: SignInCard) {
        guard next != card else { return }
        card = next
        look = core.signInLook(card: next)
        goes?.cancel()
        guard next.goesOn, !isGone else { return }
        goes = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(Int(signInTimes().holdsMs)))
            guard !Task.isCancelled else { return }
            self?.isGone = true
        }
    }

    func start() { core.signInAgent(agent: card.agent, account: card.account) }

    func cancel() { core.cancelAgentSignIn(agent: card.agent, account: card.account) }

    func send(_ code: String) { core.sendSignInCode(agent: card.agent, account: card.account, code: code) }

    /// Looks whether the user signed the agent in in a terminal.
    func check() {
        guard !isChecking else { return }
        isChecking = true
        Task {
            let isIn = await core.checkSignInCard(card: card)
            (isChecking, isStillOut) = (false, !isIn)
        }
    }

    var canSave: Bool { !isSaving && !trimmed(geminiKey).isEmpty }

    func saveGeminiKey() {
        guard canSave else { return }
        (isSaving, geminiError) = (true, nil)
        let key = trimmed(geminiKey)
        Task {
            geminiError = await core.savePackageKey(key: key)
            isSaving = false
            if geminiError == nil { geminiKey = "" }
        }
    }
}
