# Trademarks

Fleetify's code is source-available under the
[Functional Source License, Version 1.1, ALv2 Future License](LICENSE)
(FSL-1.1-ALv2); earlier code came under the
[Apache License 2.0](LICENSES/Apache-2.0.txt) (up to and including 0.4.0),
the MIT License, and for a short time the PolyForm Noncommercial License
1.0.0. The Fleetify name and logo are not licensed under any of them. The
FSL's Trademarks clause gives no right to use the licensor's trademarks,
trade names, service marks or product names, beyond displaying the licence
details and naming the licensor as the origin of the software. Section 6 of the Apache License 2.0 likewise grants none, beyond
describing where the code comes from and reproducing the [NOTICE](NOTICE)
file.

This page explains what you can do with them.

## What you can do without asking

You can use the name "Fleetify" to refer to the project, as long as nothing
suggests that the Fleetify project made, endorses or supports your work. For
example, you can:

- say that your tool, plugin or service "works with Fleetify";
- write, speak or teach about Fleetify;
- say that your fork is "based on Fleetify".

You don't need to rebrand a modified copy that you only run yourself.

## Forks must rebrand

If you distribute a modified version of Fleetify, give it its own identity, so
that nobody takes it for Fleetify or for an official build:

- **Name.** Don't call it Fleetify, or anything easily confused with it.
- **Logo.** Replace the Fleetify logo and icons in `assets/icons/`, the logo
  `apps/gpui/assets/logos/drawn/fleetify.svg`, and the mark that the apps draw
  themselves (`apps/gpui/src/ui/mark.rs`, `apps/macos/Fleetify/UI/Marks.swift`).
- **App identifier.** Change `com.fleetify.app` (`PRODUCT_BUNDLE_IDENTIFIER` in
  `apps/macos/project.yml`, and `IDENTIFIER` in
  `crates/fleetify-host/src/paths.rs`). It identifies official builds.
- **Update endpoint.** If your build enables the updater, point it at your own
  endpoint, never at Fleetify's update server.

## Questions

For anything this page doesn't cover, or to ask for permission, write to
[hello@fleetify.dev](mailto:hello@fleetify.dev).
