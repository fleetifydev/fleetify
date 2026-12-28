import SwiftUI

/// The logo of an agent (`ui/provider-logo.tsx`), by the name of its tool, or
/// of a service that routes (`routers/router-logo.tsx`).
/// `apps/gpui/src/ui/logo.rs` has the same list.
struct Logo: View {
    let tool: String
    let size: CGFloat

    @Environment(\.look) private var look

    /// How a logo is drawn.
    private enum Art {
        /// In its own colours.
        case image(String)
        /// In its own colours, one file for each theme.
        case themed(dark: String, light: String)
        /// A shape in the colour of the text around it, and how wide it is for
        /// its height, at most 1.
        case mask(String, CGFloat = 1)
    }

    var body: some View {
        Group {
            switch art {
            case .image(let file):
                picture(file, size)
            case .themed(let dark, let light):
                picture(look.pick(dark: dark, light: light), size)
            case .mask(let file, let ratio):
                if let image = Drawings.logo(file, size: size * ratio) {
                    Image(nsImage: image).renderingMode(.template)
                }
            }
        }
        // One that is taller than wide reaches out of its square.
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }

    @ViewBuilder
    private func picture(_ file: String, _ size: CGFloat) -> some View {
        if let image = Drawings.logo(file, size: size) {
            Image(nsImage: image).renderingMode(.original)
        }
    }

    private var art: Art {
        switch tool {
        case "auto": .image("drawn/auto.svg")
        case "claude-code", "claude", "anthropic": .image("claude.svg")
        case "codex-cli": .themed(dark: "codex-dark.png", light: "codex-light.png")
        case "ollama", "ollama-cloud": .mask("ollama.svg", 1405.09 / 1857.06)
        case "cloudflare-workers-ai": .image("cloudflare.svg")
        case "kimi-code", "kimi-api": .image("kimi.svg")
        case "openai": .mask("drawn/openai.svg")
        case "groq": .image("drawn/groq.svg")
        // Without its tile, where it is drawn larger.
        case "groq-mark": .mask("drawn/groq-mark.svg")
        case "deepseek": .image("deepseek.svg")
        case "grok", "grok-build": .themed(dark: "grok-dark.png", light: "grok.svg")
        case "nvidia-nim": .image("nvidia.svg")
        case "perplexity": .image("perplexity.svg")
        case "gemini-api": .image("gemini.svg")
        case "openrouter": .mask("drawn/openrouter.svg")
        case "higgsfield": .image("higgsfield.svg")
        // The official mark's blurred colours turn blocky when it is small.
        case "antigravity-cli", "antigravity", "antigravity-sdk":
            .image(size >= 16 ? "antigravity.svg" : "drawn/antigravity-small.svg")
        case "github-copilot": .mask("drawn/copilot.svg")
        case "opencode": .themed(dark: "opencode.svg", light: "opencode-light.svg")
        case "hermes-agent": .image("drawn/hermes.svg")
        case "kilo-cli": .mask("kilocode.svg")
        case "cline-cli": .mask("cline.svg")
        case "qwen-code": .image("qwen-color.svg")
        case "goose": .mask("goose.svg")
        case "kiro-cli": .image("kiro-color.svg")
        case "oh-my-pi": .themed(dark: "oh-my-pi.svg", light: "oh-my-pi-light.svg")
        case "pi-agent": .image("pi.svg")
        case "openclaw": .image("openclaw-color.svg")
        case "aider": .image("drawn/aider.svg")
        case "router/builtin": .mask("drawn/fleetify.svg")
        case "router/notdiamond": .mask("routers/notdiamond.svg")
        case "router/openrouter": .mask("routers/openrouter.svg")
        case "router/vercel": .mask("routers/vercel.svg")
        case "router/requesty": .image("routers/requesty.png")
        case "router/portkey": .image("routers/portkey.png")
        case "router/weave": .image("routers/weave.png")
        case let brand where brand.hasPrefix("brand/"): .mask("brands/\(brand.dropFirst(6)).svg")
        default: .image("drawn/custom.svg")
        }
    }
}
