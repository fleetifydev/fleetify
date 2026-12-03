# Trademarks

Fleetify's code is source-available under the
[PolyForm Noncommercial License 1.0.0](LICENSE)
(PolyForm-Noncommercial-1.0.0); earlier code came under the
[Functional Source License](LICENSES/FSL-1.1-ALv2.txt) (FSL-1.1-ALv2) and,
up to and including 0.4.0, the [Apache License 2.0](LICENSES/Apache-2.0.txt).
The Fleetify name and logo are not licensed under any of them. The PolyForm
licence grants copyright and patent licences only, and says it implies no
other licences. The FSL's Trademarks clause gives no right to use the
licensor's trademarks, trade names, service marks or product names, beyond
displaying the licence details and naming the licensor as the origin of the
software. Section 6 of the Apache License 2.0 likewise grants none, beyond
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
- **Logo.** Replace the Fleetify logo and icons in `public/`,
  `src-tauri/icons/` and `src/components/brand/` (the in-app mark is inline SVG
  in `logo-mark.tsx`).
- **App identifier.** Change `com.fleetify.app` (`identifier` in
  `src-tauri/tauri.conf.json`). It identifies official builds.
- **Update endpoint.** If your build enables the updater, point it at your own
  endpoint, never at Fleetify's update server.

## Questions

For anything this page doesn't cover, or to ask for permission, write to
[hello@fleetify.dev](mailto:hello@fleetify.dev).
