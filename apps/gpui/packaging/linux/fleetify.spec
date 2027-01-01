# The .rpm of the GPUI app, from the folder that scripts/native/package.mjs lays
# out. That script gives `app_version` and `staged`.
Name: fleetify
Version: %{app_version}
Release: 1
Summary: A command center for AI agents.
License: FSL-1.1-ALv2
URL: https://fleetify.dev
Vendor: Fleetify
# rpmbuild finds the libraries that the program links to by itself. These are
# loaded as it runs.
Requires: libwayland-client.so.0()(64bit)
Requires: libEGL.so.1()(64bit)
# What the package's own libxkbcommon reads the keyboards from.
Requires: xkeyboard-config
Recommends: libvulkan.so.1()(64bit)

# The libraries in lib/ are for this program alone: no other package gets them,
# and it needs none of the system's.
%global __provides_exclude_from ^/usr/lib/fleetify/lib/
%global __requires_exclude ^lib(xkbcommon|xkbcommon-x11|xcb-xkb)[.]so

# The program is built and stripped already.
%global __os_install_post %{nil}
%global debug_package %{nil}
%global _build_id_links none

%description
Run Claude Code, Codex, OpenCode and other AI coding agents side by side from
one desktop app. Give each session its own git worktree, follow every session's
status and spend in the Fleet hub, and open pull requests without leaving
Fleetify.

%install
cp -a %{staged}/. %{buildroot}/

%files
/usr/bin/fleetify
/usr/bin/fleetify-app
/usr/lib/fleetify
/usr/share/applications/Fleetify.desktop
/usr/share/icons/hicolor/*/apps/fleetify.png
