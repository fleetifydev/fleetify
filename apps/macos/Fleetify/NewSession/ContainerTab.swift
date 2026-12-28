import AppKit
import FleetifyCore
import SwiftUI

private let containerRed = rgb(0xf87171)

/// The part of the source's menu for containers
/// (`chat/docker-container-panel.tsx`): the session runs in one of the user's, or
/// Fleetify starts one that has the session's folder.
struct ContainerTab: View {
    let composer: ComposerModel
    let draft: DraftModel
    let highest: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        // Asked for again whenever the core tells of something.
        let _ = draft.changes
        switch draft.core.containerPlaces() {
        case .not(let title, let why):
            if let title {
                hint(title, why)
            } else {
                Paragraph(why, 12).foregroundStyle(look.dim).padding(12)
            }
        case .checking: ContainerBusy(says: "Checking Docker…", size: SetupText.size).padding(9)
        case .down(let why):
            VStack(alignment: .leading, spacing: 0) {
                hint("Docker daemon isn't running", why).padding(.bottom, -2)
                Press("Retry", radius: 4) {
                    draft.act { $0.checkDocker() }
                } content: { _ in
                    Line("Retry", 10.5, .semibold)
                        .foregroundStyle(look.high)
                        .padding(.vertical, 3)
                        .padding(.horizontal, 9)
                        .onCard(radius: 4, .clear, line: look.line)
                }
                .fixedSize()
                .padding(.leading, 11)
                .padding(.bottom, 10)
            }
        case .ready(let menu):
            VStack(alignment: .leading, spacing: 0) {
                modes(menu)
                SetupLine()
                if menu.starts {
                    ContainerFormView(composer: composer, draft: draft, form: menu.form, program: menu.program)
                } else {
                    containers(menu)
                }
            }
        }
    }

    private func hint(_ title: String, _ why: String) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Line(title, 12.5, .medium).foregroundStyle(look.high)
            Paragraph(why, 11, leading: 1.45).foregroundStyle(look.dim)
        }
        .padding(.vertical, 10)
        .padding(.horizontal, 11)
    }

    // MARK: One of the user's, or a new one

    private func modes(_ menu: ContainerMenu) -> some View {
        Wrapped(gap: 4) {
            mode("Attach to a container", starts: false, isOn: !menu.starts)
            mode("Start one from an image", starts: true, isOn: menu.starts)
            if let leave = menu.leave {
                Press(leave.name, radius: 5, hint: leave.title) {
                    composer.close()
                    draft.act { $0.leaveContainer() }
                } content: { _ in
                    Line(leave.name, 11).foregroundStyle(look.dim)
                }
                .fixedSize()
                .frame(maxWidth: .infinity, alignment: .trailing)
            }
        }
        .padding(.vertical, 6)
        .padding(.horizontal, 8)
    }

    private func mode(_ name: String, starts: Bool, isOn: Bool) -> some View {
        Press(name, radius: 5) {
            draft.act { $0.startsContainer(yes: starts) }
        } content: { _ in
            Line(name, SetupText.size, isOn ? .semibold : .medium)
                .foregroundStyle(isOn ? look.high : look.dim)
                .padding(.vertical, 4)
                .padding(.horizontal, 8)
                .background(box(5).fill(isOn ? look.srf : .clear))
        }
        .fixedSize()
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }

    // MARK: The user's containers

    @ViewBuilder
    private func containers(_ menu: ContainerMenu) -> some View {
        AtMost(height: SetupText.list(most: 280, in: highest, rest: 118)) {
            VStack(alignment: .leading, spacing: 2) {
                if let why = menu.failed {
                    says(.circleAlert, why, containerRed)
                } else if menu.all.isEmpty, !menu.isReading {
                    says(.box, "No containers running.", look.dim)
                }
                ForEach(menu.all, id: \.id) { row in
                    ContainerRowView(composer: composer, draft: draft, row: row, program: menu.program)
                }
            }
            .padding(4)
        }
        if !menu.all.isEmpty { SetupLine() }
        let name = menu.isReading ? "Refreshing…" : "Refresh containers"
        SetupItem(name: name, radius: 5, fill: look.srf) {
            draft.act { $0.refreshContainers() }
        } content: {
            HStack(spacing: 9) {
                if menu.isReading {
                    Loader(size: 11, stroke: 2, color: look.dim)
                } else {
                    Icon(.refresh, 11).foregroundStyle(look.dim)
                }
                Line(name, 12.5, .medium).foregroundStyle(look.high)
            }
            .padding(.vertical, 6)
            .padding(.horizontal, 9)
        }
        .disabled(menu.isReading)
        .opacity(menu.isReading ? 0.6 : 1)
        .padding(4)
    }

    private func says(_ icon: Glyph, _ text: String, _ color: Color) -> some View {
        HStack(spacing: 8) {
            Icon(icon, 12)
            Paragraph(text, SetupText.size)
        }
        .foregroundStyle(color)
        .padding(.vertical, 10)
        .padding(.horizontal, 9)
    }
}

/// Something that is waited for.
private struct ContainerBusy: View {
    let says: String
    let size: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 6) {
            Loader(size: 11, stroke: 2, color: look.dim)
            Line(says, size).foregroundStyle(look.dim)
        }
    }
}

/// A container of the user's, with its folders while they show.
private struct ContainerRowView: View {
    let composer: ComposerModel
    let draft: DraftModel
    let row: ContainerRow
    let program: String

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            let isOpen = row.opened != nil
            SetupItem(name: row.name, radius: 5, fill: isOpen ? .clear : look.srf) {
                draft.act { $0.openContainer(id: isOpen ? nil : row.id) }
            } content: {
                HStack(spacing: 9) {
                    Circle()
                        .fill(row.runs ? rgb(0x4ade80) : look.dim)
                        .frame(width: 6, height: 6)
                        .background(Circle().fill(row.runs ? rgb(0x4ade80, 0.18) : .clear).padding(-2))
                    VStack(alignment: .leading, spacing: 1) {
                        HStack(spacing: 6) {
                            Line(row.name, 12.5, .medium).foregroundStyle(look.high)
                            if row.isAttached { attached }
                        }
                        Line(row.image, 10.5).foregroundStyle(look.dim)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    Icon(isOpen ? .chevronDown : .chevronRight, 11).foregroundStyle(look.ghost)
                }
                .padding(.vertical, 6)
                .padding(.horizontal, 9)
            }
            if let opened = row.opened { folders(opened) }
        }
        .background(box(5).fill(row.opened == nil ? .clear : look.srf))
        .onCard(radius: 5, .clear, line: row.isAttached ? look.low.opacity(0.55) : .clear)
    }

    private var attached: some View {
        Line("ATTACHED", 9.5, .semibold, spacing: 0.04)
            .foregroundStyle(look.low)
            .padding(.vertical, 1)
            .padding(.horizontal, 5)
            .background(box(4).fill(look.low.opacity(0.14)))
            .fixedSize()
    }

    private func folders(_ opened: ContainerBrowser) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            path(opened)
            SetupLine()
            if opened.lacksAgent {
                HStack(alignment: .top, spacing: 6) {
                    Icon(.circleAlert, 11).padding(.top, 1)
                    MixedText(
                        size: 10.5, color: rgb(0xfbbf24),
                        parts: [
                            .code(program),
                            .plain(
                                " isn’t installed in this container. You can still pick a folder — install it "
                                    + "there and the next turn will find it."
                            ),
                        ]
                    )
                }
                .foregroundStyle(rgb(0xfbbf24))
                .padding(.vertical, 6)
                .padding(.horizontal, 8)
                SetupLine()
            }
            AtMost(height: 220) {
                VStack(alignment: .leading, spacing: 0) { entries(of: opened) }
            }
            .id(opened.path)
        }
        .onCard(radius: 5, look.srf2, line: look.line)
        .padding(.horizontal, 9)
        .padding(.bottom, 9)
    }

    private func path(_ opened: ContainerBrowser) -> some View {
        let canUse = !opened.isReading && opened.failed == nil
        return HStack(spacing: 6) {
            Press("Up", radius: 3, hint: "Up") {
                draft.act { $0.goInContainer(name: nil) }
            } content: { _ in
                Icon(.arrowLeft, 11).foregroundStyle(opened.hasAbove ? look.dim : look.ghost).padding(2)
            }
            .disabled(opened.isReading || !opened.hasAbove)
            Line(opened.path, 11, isCode: true)
                .foregroundStyle(look.high)
                .frame(maxWidth: .infinity, alignment: .leading)
            Press("Use folder", radius: 4, hint: "Use this folder") {
                guard draft.core.useContainer() else { return }
                composer.close()
                draft.act { _ in }
            } content: { _ in
                Line("Use folder", 10.5, .semibold)
                    .foregroundStyle(look.theme.color.surface.card)
                    .padding(.vertical, 2)
                    .padding(.horizontal, 8)
                    .background(box(4).fill(look.high))
            }
            .fixedSize()
            .disabled(!canUse)
            .opacity(canUse ? 1 : 0.5)
        }
        .padding(.vertical, 5)
        .padding(.horizontal, 8)
        .background(UnevenRoundedRectangle(topLeadingRadius: 4, topTrailingRadius: 4).fill(look.srf))
    }

    @ViewBuilder
    private func entries(of opened: ContainerBrowser) -> some View {
        if opened.isReading {
            ContainerBusy(says: "Loading…", size: 11).padding(.vertical, 10).padding(.horizontal, 12)
        } else if let why = opened.failed {
            Paragraph(why, 11).foregroundStyle(containerRed).padding(.vertical, 10).padding(.horizontal, 12)
        } else if opened.entries.isEmpty {
            Line("Empty", 11).foregroundStyle(look.dim).padding(.vertical, 10).padding(.horizontal, 12)
        } else {
            ForEach(opened.entries, id: \.name) { entry in
                SetupItem(name: entry.name, radius: 0, fill: look.srf) {
                    draft.act { $0.goInContainer(name: entry.name) }
                } content: {
                    HStack(spacing: 8) {
                        Icon(.folderOpen, 11).opacity(entry.isFolder ? 1 : 0.4)
                        Line(entry.name, SetupText.size)
                    }
                    .foregroundStyle(entry.isFolder ? look.high : look.dim)
                    .padding(.vertical, 5)
                    .padding(.horizontal, 9)
                }
                .disabled(!entry.isFolder)
            }
        }
    }
}

/// What a container is started from, and what of the user's goes into it.
private struct ContainerFormView: View {
    let composer: ComposerModel
    @Bindable var draft: DraftModel
    let form: ContainerForm
    let program: String

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 4) {
                source(.image, "Image")
                source(.dockerfile, "Dockerfile")
                source(.compose, "Compose")
            }
            if form.source != .compose {
                pick(
                    .folderOpen, form.folder ?? "Browse local folder",
                    form.folder == nil
                        ? "Pick the folder the container will work on."
                        : "Mounted into the container — branches and worktrees keep working.",
                    hint: form.folder == nil
                        ? "Pick the folder the container works on" : "Change the project folder"
                ) { draft.askForMount() }
            }
            switch form.source {
            case .image: image
            case .dockerfile:
                pick(
                    .box, form.file.isEmpty ? "Choose Dockerfile…" : form.file,
                    form.file.isEmpty
                        ? "Nothing picked — ./Dockerfile in the project folder is used."
                        : "Built with your project folder as the context.",
                    hint: "Choose the Dockerfile to build", canClear: !form.file.isEmpty
                ) { draft.askForContainerFile(isCompose: false) }
            case .compose: compose
            }
            if form.source == .compose {
                note(
                    "Compose starts this service itself, so Fleetify can’t copy your sign-in into it — set the agent’s "
                        + "API key in Fleetify, or sign in inside the service.",
                    leading: 1.45
                )
            } else {
                VStack(alignment: .leading, spacing: 4) {
                    over("Credentials")
                    signIn(
                        copies: false, "Sign in inside the container",
                        "Nothing leaves this machine. You log the agent in once, in the container."
                    )
                    signIn(
                        copies: true, "Use a copy of my \(form.agent) login",
                        "Copies only this agent's sign-in file in, never your home or SSH keys. The container can't "
                            + "change the original."
                    )
                }
            }
            foot
        }
        .padding(10)
    }

    private func source(_ source: ContainerSource, _ name: String) -> some View {
        let isOn = form.source == source
        return Press(name, radius: 5) {
            draft.act { $0.pickContainerSource(source: source) }
        } content: { _ in
            Line(name, SetupText.size, isOn ? .semibold : .medium)
                .foregroundStyle(isOn ? look.high : look.dim)
                .padding(.vertical, 5)
                .frame(maxWidth: .infinity)
                .onCard(radius: 5, isOn ? look.srf : .clear, line: look.line)
        }
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }

    private var image: some View {
        VStack(alignment: .leading, spacing: 4) {
            over("Image")
            field("node:22", text: $draft.image)
            if form.offersCompose {
                let says =
                    form.writesCompose
                    ? "Generating compose file…"
                    : "Service image? Generate a compose file with a dev container beside it"
                VStack(alignment: .leading, spacing: 3) {
                    Press(says, radius: 3) {
                        draft.writeComposeFile()
                    } content: { _ in
                        Text(verbatim: says)
                            .font(.geist(11))
                            .underline()
                            .multilineTextAlignment(.leading)
                            .foregroundStyle(look.dim)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .disabled(form.writesCompose)
                    .opacity(form.writesCompose ? 0.6 : 1)
                    if let why = form.notWritten {
                        Paragraph(why, 11, leading: 1.4).foregroundStyle(look.theme.color.error.text)
                    }
                }
            }
            if !form.images.isEmpty { images }
        }
    }

    private var images: some View {
        AtMost(height: 132) {
            VStack(alignment: .leading, spacing: 1) {
                Line("On this machine", 10)
                    .foregroundStyle(look.ghost)
                    .padding(.vertical, 2)
                    .padding(.horizontal, 6)
                ForEach(form.images, id: \.name) { image in
                    SetupItem(name: image.name, radius: 4, fill: look.srf) {
                        draft.image = image.name
                    } content: {
                        HStack(spacing: 8) {
                            Line(image.name, SetupText.size, isCode: true)
                                .foregroundStyle(look.high)
                                .frame(maxWidth: .infinity, alignment: .leading)
                            Line(image.size, 10).foregroundStyle(look.dim).fixedSize()
                        }
                        .padding(.vertical, 4)
                        .padding(.horizontal, 6)
                    }
                }
            }
            .padding(2)
        }
        .onCard(radius: 5, .clear, line: look.line)
    }

    private var compose: some View {
        let project = form.folder.map { "Project: \($0)\(form.file.isEmpty ? " — ./docker-compose.yml is used" : "")" }
        return VStack(alignment: .leading, spacing: 8) {
            pick(
                .box, form.file.isEmpty ? "Choose compose file…" : form.file,
                project ?? "Its folder becomes the project folder.",
                hint: "Choose the docker-compose file", canClear: !form.file.isEmpty
            ) { draft.askForContainerFile(isCompose: true) }
            VStack(alignment: .leading, spacing: 4) {
                over("Service")
                field("left empty, a single-service file picks itself", text: $draft.service)
                note(
                    "\(program) runs inside this service. Fleetify starts the stack and never tears it down — deleting "
                        + "the session leaves it running.",
                    leading: 1.4
                )
            }
        }
    }

    private var foot: some View {
        let canRun = form.blocker == nil
        return HStack(spacing: 8) {
            Press(form.takes, radius: 5) {
                guard draft.core.startContainer() else { return }
                composer.close()
                draft.act { _ in }
            } content: { _ in
                Line(form.takes, 12, .medium)
                    .foregroundStyle(canRun ? look.high : look.dim)
                    .padding(.vertical, 5)
                    .padding(.horizontal, 12)
                    .onCard(radius: 5, canRun ? look.srf : .clear, line: look.line)
            }
            .fixedSize()
            .disabled(!canRun)
            .opacity(canRun ? 1 : 0.6)
            if let blocker = form.blocker { Line(blocker, 11).foregroundStyle(look.dim) }
        }
    }

    // MARK: Its parts

    private func over(_ name: String) -> some View {
        Line(name, SetupText.size, .medium).foregroundStyle(look.high)
    }

    private func note(_ text: String, leading: CGFloat) -> some View {
        Paragraph(text, 11, leading: leading).foregroundStyle(look.dim)
    }

    private func field(_ hint: String, text: Binding<String>) -> some View {
        BareField(hint: hint, size: 12, isCode: true, text: text)
            .padding(.vertical, 6)
            .padding(.horizontal, 8)
            .onCard(radius: 5, look.srf, line: look.line)
    }

    /// A row that asks for a folder or a file.
    private func pick(
        _ icon: Glyph, _ name: String, _ about: String, hint: String, canClear: Bool = false,
        ask: @escaping @MainActor () -> Void
    ) -> some View {
        HStack(spacing: 4) {
            SetupItem(name: name, radius: 6, fill: look.srf, hint: hint, action: ask) {
                HStack(spacing: 8) {
                    Icon(icon, 13).foregroundStyle(look.dim)
                    VStack(alignment: .leading, spacing: 1) {
                        Line(name, 12, .medium, isCode: true).foregroundStyle(look.high)
                        Line(about, 11).foregroundStyle(look.dim)
                    }
                }
                .padding(.vertical, 7)
                .padding(.horizontal, 9)
            }
            .onCard(radius: 6, .clear, line: look.line)
            if canClear {
                Press("Reset to default", radius: 6) {
                    draft.act { $0.clearContainerFile() }
                } content: { _ in
                    Line("×", 12)
                        .foregroundStyle(look.dim)
                        .frame(width: 24)
                        .frame(maxHeight: .infinity)
                        .onCard(radius: 6, .clear, line: look.line)
                }
                .fixedSize(horizontal: true, vertical: false)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    /// One way for the agent to be signed in there.
    private func signIn(copies: Bool, _ name: String, _ about: String) -> some View {
        let isOn = form.copiesSignIn == copies
        // One that takes a sign-in along says so with its colour.
        let (color, strength): (Color, Double) = copies ? (rgb(0xd9a441), 1) : (look.ink(1), 0.55)
        return SetupItem(
            name: name, radius: 6, fill: isOn ? .clear : look.srf, rest: isOn ? color.opacity(strength * 0.1) : .clear
        ) {
            draft.act { $0.copySignIn(yes: copies) }
        } content: {
            HStack(alignment: .top, spacing: 8) {
                Circle()
                    .strokeBorder(isOn ? color.opacity(strength) : look.ink(0.32), lineWidth: 1)
                    .overlay { if isOn { Circle().fill(color.opacity(strength)).frame(width: 6, height: 6) } }
                    .frame(width: 12, height: 12)
                    .padding(.top, 2)
                VStack(alignment: .leading, spacing: 1) {
                    Line(name, 12, .medium).foregroundStyle(look.high)
                    Paragraph(about, 11, leading: 1.4).foregroundStyle(look.dim)
                }
            }
            .padding(.vertical, 7)
            .padding(.horizontal, 9)
        }
        .onCard(radius: 6, .clear, line: isOn ? color.opacity(strength * 0.55) : look.line)
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }
}

/// Whether the session's container runs, beside its folder.
struct ContainerChipView: View {
    let composer: ComposerModel
    let draft: DraftModel
    let chip: ContainerChip

    @Environment(\.look) private var look

    var body: some View {
        let color: Color =
            switch chip.runs {
            case true?: look.low
            case false?: look.theme.color.error.text
            case nil: look.ink(0.35)
            }
        Chip(chip.name, hint: chip.title) {
            draft.act { $0.lookAt(tab: .container) }
            draft.show(.source)
        } content: {
            HStack(spacing: 6) {
                Icon(.box, 13, stroke: 1.75).opacity(0.9)
                Circle()
                    .fill(color)
                    .frame(width: 6, height: 6)
                    .background(Circle().fill(chip.runs == false ? color.opacity(0.22) : .clear).padding(-3))
                Words(chip.name, SetupText.size, .medium).modifier(AsWideAs(most: 130))
            }
        }
    }
}
