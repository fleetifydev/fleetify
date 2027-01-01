# ADR-0010: Packaging, signing and updates

- **Status:** Proposed
- **Date:** 2026-12-07
- **Amended:** [2026-12-29](#amendment-2026-12-29-one-updater-for-all-three): the Mac app updates
  without Sparkle, and the first releases have no paid certificates
- **Related:** [0003](0003-process-model.md), [0005](0005-swift-bridge.md), [0013](0013-minimum-os.md)

> **2027-01-01:** the Tauri app is removed, and 0.5.0, the first native release, comes right after
> 0.4.0. The Tauri release that was to come before it, with the home's lock, the package manager's
> update and the check of macOS's version, isn't made.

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
  and neither's own mechanism sees the other. On macOS the app also
  relies on LaunchServices' one-instance behaviour, which doesn't stop a second
  copy started from a terminal. How it works is [below](#one-app-per-home).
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

## One app per home

`fleetify_desktop::single_instance` has the lock and the hand-off, for both apps:

- **The lock** is one of the system on `app.lock` in the home. It goes with the process,
  however that ends, so a crash leaves nothing to clean up.
- **The door.** The app that has the lock listens on the loopback interface, and `app.door`
  in the home says at which port and with which key. Only the user can read that file. A
  second start hands over what it was started with, the first app shows its window, and the
  second one ends. It takes a few milliseconds. A named pipe or a Unix socket would need
  code of its own on each system, and a Unix socket's path may be no longer than about
  100 letters.
- **An app that ends** closes its door first, and keeps the lock until its process is gone. A
  start waits for that, for 20 seconds at most. So an app that restarts itself after an
  update gets its home, although the new process begins before the old one is gone.
- **An app that has the lock but doesn't answer** isn't worked around. The second start says
  that another Fleetify has its folder open, and ends.
- **A home that can't be locked**, as on a file system without locks, is used all the same, with
  a warning in the log. The door still lets a second start find the first app.
- **The legacy app** does the same in release builds, before it opens its log, and goes on
  without the lock where the home can't be locked at all, as it does today. A Tauri release
  with this has to be out before a native app ships.

## The updater for Windows and Linux

It is in `fleetify_desktop::updater`, and has the Tauri app's rules: a check 10 seconds after
the start and then every six hours, unless the settings say otherwise; a download in the
background; and nothing put in before the user picks Restart to update.

- **Where updates come from** is behind the trait `Source`. A build names its channel, the
  endpoints and the release key, as it starts the app (`fleetify_gpui::run`). A build from
  this repository names none, and has no updates.
- **What is taken:** a file that the release key signed, under the version that was
  announced, and that matches the one line for it in the `SHA256SUMS` beside it. Today's app
  doesn't look at the checksums. All three are checked before the update is offered.
- **How the app knows its package:** each package puts a file `package-format` beside the
  program, with `deb`, `rpm`, `appimage` or `nsis` in it. Without that file there are no
  updates, so nothing that was built on one's own computer replaces itself.
- **How an update gets in:** `pkexec` with the package manager that `install.sh` takes
  (`apt-get`, `dnf` or `zypper`); a new AppImage in the place of the old one, in one step; or
  the NSIS installer, which starts after the app has ended. Today's app runs `dpkg -i` or
  `rpm -U`, which bring no package that the new version needs besides.
  Where `pkexec` doesn't work, today's app asks for the password in a window of its own and
  hands it to `sudo`. This one doesn't: Fleetify is not to see that password. The update stays
  ready then, and the install scripts still work.
- **Then** the app ends as it does otherwise, and starts the new version as the last thing.
  That one waits for the home ([above](#one-app-per-home)).

The names in `latest.json` are today's (`linux-x86_64-deb` and so on), so whichever app a
release has under them is what users get. Pointing them at the native packages is the switch
of the release workflows, which is a later step.

On macOS it is the same updater
([amendment](#amendment-2026-12-29-one-updater-for-all-three)).

## The packages

`node scripts/native/package.mjs <deb|rpm|appimage|nsis|dmg>` makes one from a release build,
on the system it is for. The definitions are in `apps/gpui/packaging`. It signs nothing with a
key, installs nothing and downloads nothing, and says which tool is missing.

| Package | Made with |
|---|---|
| `.deb` | `dpkg-deb`, and `readelf` from binutils |
| `.rpm` | `rpmbuild` |
| AppImage | `appimagetool`, and the runtime that goes in front ([type2-runtime](https://github.com/AppImage/type2-runtime)) |
| NSIS installer | `makensis`, NSIS 3 |
| `.dmg` | Xcode and XcodeGen; `codesign` and `hdiutil` come with macOS |

- **They take the place of the Tauri app's packages**, with the same names, the same package
  name on Linux, and the same folder and registry keys on Windows. The menu entry keeps its
  name, and the window its class, so what a user pinned stays.
- **On Linux** all is in `/usr/lib/fleetify`, with a link in `/usr/bin`. The Tauri app has its
  MCP servers in `/usr/bin`. They have to be beside the program and are nobody else's to
  start.
- **What a `.deb` depends on** is read from its programs: the libraries and the oldest glibc.
  What is loaded only as the app runs, as EGL and Wayland are, is named in the script.
- **Three libraries come with each Linux package**, in `/usr/lib/fleetify/lib`: libxkbcommon,
  its part for X11 and libxcb-xkb
  ([amendment](#amendment-2027-01-01-no-tauri-release-before-the-switch)).
- **The AppImage takes the others from the system** and sets no `LD_LIBRARY_PATH`, which
  the agents would inherit. So it needs what the `.deb` depends on, where the Tauri app's
  brings WebKitGTK along. It is smaller by about that.
- **The Windows installer waits** until the app and its MCP servers have ended. If they don't,
  an update gives up after half a minute and starts the version that is there.
- **An installed app uses the system's folders**: the home, the settings and the log of the
  Tauri app, which it takes over from. As there, `FLEETIFY_HOME` moves only the home. Any
  other build still has to be given one, and has its settings and log in it, as before. The
  file `package-format` tells them apart.
- **CI** packs its debug build on each pull request that can change the app, and installs,
  starts and removes it there: the `.deb` on Ubuntu 22.04 and the installer on Windows, with
  an update in between. It also builds the `.rpm`. Nothing of it is kept.

**The step from the Tauri app** was to be made in two (the
[amendment](#amendment-2027-01-01-no-tauri-release-before-the-switch) has it in one) by that
app's updater. Up to 0.4.0 it runs `dpkg -i`
or `rpm -U`. Where a library is missing that only the native app needs
(`libxkbcommon-x11-0` is the likely one, though GNOME and KDE have it), `dpkg` would leave the
app half installed, and `rpm` would refuse. So a Tauri release has to come before the switch
whose updater takes the package manager, as the native one does: it then brings the library
together with the native app (`updater::package::install_with_manager`).

- **That release must not depend on those libraries itself,** as this decision had it before
  28 December 2026. It is put in by the updater before it, which would fail on them just the
  same, one release earlier.
- **Where there is no such package manager,** it can't do it, or `pkexec` can't ask for the
  password, that release installs as before. `apt-get` puts nothing in while any other
  package lacks something, which `dpkg` doesn't mind, so it is asked first (`--simulate`).
- **Whoever skips that release** and goes from 0.4.0 to a native one still depends on the
  library being there. The install script gets them out of it.
- **The Tauri app starts itself again** as `/usr/bin/fleetify-app`. The native packages have a
  link of that name, or the app would end after the update and not come back.

What a release still needs, which is the switch of the release workflows: building on Ubuntu
22.04, `THIRD-PARTY-NOTICES` for the crates of the native apps (`--notices`), the signatures
of the updates, and on macOS each kind of Mac's own files, signed with the certificate that
the releases have (`--kind`, `--sign`).

## Amendment 2027-01-01: no Tauri release before the switch

**Decision:** the first native release comes right after 0.4.0, and its Linux packages bring the
libraries that a system with 0.4.0 may lack.

- **The updater of 0.4.0 is the one that puts it in,** with `dpkg -i`, with `rpm -U`, or in the
  AppImage's place. So a native package may need nothing that 0.4.0 didn't. Of what the
  program links to, that leaves out `libxkbcommon-x11.so.0` and what it loads itself,
  `libxcb-xkb.so.1`.
- **libxkbcommon comes along,** since its part for X11 works with the version it was built
  with alone. The keyboards themselves are the system's (`xkb-data`, `xkeyboard-config`),
  which GTK had asked for.
- **The program finds them by an `RPATH`** of `$ORIGIN/lib`, which counts for it alone: nothing
  that it starts inherits it, and no other package gets them from this one.
- **They are the build system's,** with their licences beside Fleetify's own. An update of
  that system's libxkbcommon reaches users with the next release.

## Amendment 2026-12-29: one updater for all three

**Decision:** the Mac app is updated by `fleetify_desktop::updater`, as the others are, and not
by Sparkle.

- **The step from the Tauri app needs the same file anyway.** That app takes
  `Fleetify_<version>_<kind>.app.tar.gz`, signed with the release key, from `latest.json`. With
  Sparkle a release would have the app a second time, in a feed of its own.
- **There is no second key** to keep, to rotate and to lose.
- **Sparkle is a framework inside the app.** Under the hardened runtime an app loads only
  frameworks with its own team's signature. Without a Developer ID there is no team, and the app
  would have to turn that check off.

**How an update gets in:** the archive is unpacked in a hidden folder beside the app, `codesign`
has to find the new app whole, and then the two change places. If the second move fails, the old
app is put back. Where the user may not write, macOS asks for an administrator, and Fleetify sees
no password. An app that macOS runs from a place of its own (App Translocation) can't be
replaced, and says so in the log.

**An update that this macOS is too old for isn't offered.** Both apps read `LSMinimumSystemVersion`
from the downloaded and verified app. The native app needs macOS 14 and the Tauri app runs from 11
on, so a Tauri release that knows this has to be out before the first native one. Who skips it on
an older macOS gets an app that doesn't open.

**No paid certificates for now.** The first native releases are signed as the Tauri app's are: the
Mac app with Fleetify's own certificate, so macOS sees the same app and keeps its permissions and
its keychain items, and the Windows installer not at all. Both systems warn before the first start,
as today. `package.mjs dmg --sign` takes a Developer ID as well, once there is one.

**Not tried yet:** replacing an installed app on a real Mac, and the administrator's question.
