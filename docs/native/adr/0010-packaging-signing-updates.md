# ADR-0010: Packaging, signing and updates

- **Status:** Proposed
- **Date:** 2026-12-07
- **Related:** [0003](0003-process-model.md), [0005](0005-swift-bridge.md), [0013](0013-minimum-os.md)

## Context

Today's releases are Tauri bundles (`src-tauri/tauri.conf.json`): `app` and
`dmg` on macOS (minimum 11.0, hardened runtime), `nsis` on Windows (per-user
install), `deb`, `rpm` and `appimage` on Linux. Each ships the four
`fleet-*-mcp` sidecars beside the main executable (`bundle.externalBin`).

Updates go through `tauri-plugin-updater` (`src-tauri/src/shell/updater.rs`): it
reads `latest.json` from the latest GitHub release, downloads in the background,
checks the minisign signature, requires the signature to name the version the
endpoint announced, and installs on restart. Every release also carries a
`SHA256SUMS` file and build provenance attestations, releases are immutable,
and the install scripts refuse a file whose checksum doesn't match
([INSTALL.md](../../INSTALL.md)). One running instance per user is enforced by
`tauri-plugin-single-instance`. There are no OS-registered deep links today;
sign-in returns through an RFC 8252 loopback redirect
([ADR-0011](0011-identity-and-secrets.md)).

Phase 1 doesn't move releases to the native apps; this ADR fixes the direction
so the skeletons are shaped for it.

## Options

- **macOS updates:** Sparkle 2; our own updater; or the Mac App Store, whose
  sandbox doesn't fit an app that starts CLI agents and their tools, so it is
  not considered.
- **Windows and Linux updates:** our own updater, as today; or only the system
  package managers (winget, apt and rpm repositories), which can come later as
  additional channels.
- **Single instance:** the Tauri plugin isn't available to native apps; a lock
  of our own, or each platform's mechanism.

## Decision

- **macOS:** a signed `.app` in a `.dmg`, **Developer ID** signing with the
  hardened runtime, **notarization** and stapling. Updates through **Sparkle 2**
  (EdDSA-signed appcast; recommended because it is the standard for apps
  distributed outside the App Store and handles the replace-and-relaunch dance
  for a running app). The appcast entry names the version, as the current
  updater requires of its signature. The sidecars are signed as nested code
  ([ADR-0005](0005-swift-bridge.md)).
- **Windows and Linux:** today's package formats (NSIS; deb, rpm, AppImage).
  The updater is ours, in `fleetify-desktop`: it keeps today's guarantees, a
  signature over the update that names the announced version, and adds a
  check of the downloaded file against the release's `SHA256SUMS`, as the
  install scripts already do. The update channel and keys stay where they are.
- **Single instance:** a per-user, per-`FLEETIFY_HOME` lock in
  `fleetify-desktop` (a lock file or local socket), so development slots with
  their own home can run side by side, as `dev:tauri:wt` instances can today.
  A second launch hands its arguments to the running instance and exits,
  before the host starts the backend: `serve` opens the database and marks the
  turns in flight as interrupted before it binds the port, so a second app that
  got that far would cut off the first one's turns. The legacy app takes the
  same lock, in release builds, besides its Tauri plugin; the two share a home,
  and neither's own mechanism sees the other. M2 made the lock
  (`fleetify_desktop::single_instance`) and the host takes it. Two parts are
  open: the hand-off of the arguments, and the legacy app, whose restart after an
  update starts the new process before the old one has let go of the lock. The
  legacy app has to take it before a native app ships. On macOS the app also
  relies on LaunchServices' one-instance behaviour, which doesn't stop a second
  copy started from a terminal.
- **Deep links:** none are needed for sign-in. If a later feature needs one
  (for example opening a session from fleetify.dev), it is registered per
  platform (`CFBundleURLTypes`, a registry entry from the installer, a
  `.desktop` `MimeType`) and routed through the single-instance hand-off.

## Consequences

- macOS needs an Apple Developer ID certificate, a notarization identity and
  Sparkle's EdDSA key in the release environment (later phase).
- Two update mechanisms (Sparkle on macOS, ours elsewhere) behind one view
  model surface: "update available, downloading, ready on restart".
- Release tooling changes are a later phase; nothing in Phase 1 publishes a
  native build.
