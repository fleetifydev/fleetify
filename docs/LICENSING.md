# Licensing

Fleetify is source-available under the
[Functional Source License, Version 1.1, ALv2 Future License](../LICENSE)
(FSL-1.1-ALv2). Its licensors are Doruk Özgen, Hakan Karapınar and Ömer
Arslan, Fleetify's founders. This page explains what that means in plain
language. It is not legal advice, and where it and the [LICENSE](../LICENSE)
file differ, the LICENSE file is what counts.

## The short version

- Anyone can read the code, build it, change it and share it.
- You can use it for any purpose except a Competing Use. A Competing Use is
  making Fleetify, or a modified version of it, available as a commercial
  product or service that substitutes for Fleetify, or that offers
  substantially similar functionality. Using it for your own work, inside
  your company, for education or for research is not a Competing Use.
- Each version becomes available under the Apache License 2.0 on the second
  anniversary of the date it was made available, with no further conditions.
- Fleetify's intelligence is closed source. The Fleet orchestration and the
  Auto routing that the official Fleetify app adds to this code are not part
  of this repository and are not under this licence: see
  [What is not in this repository](#what-is-not-in-this-repository).
- Individuals and small businesses can use the official Fleetify app free
  for their own internal work. The
  [Terms of Service](https://fleetify.dev/legal/terms) grant this, separately
  from the licence: see [Free use of the official app](#free-use-of-the-official-app).
- Use of the official app beyond that, and any use the licence doesn't
  permit, needs a commercial licence from the licensors: write to
  [sales@fleetify.dev](mailto:sales@fleetify.dev).
- Company features, such as Cloud Agents, are paid in any case.
- Earlier versions keep the licence they were published under: see
  [Earlier versions](#earlier-versions).

## Is Fleetify open source?

No. An open source licence lets anyone use the code for any purpose, and the
FSL doesn't: it keeps one thing back, building a competing product from the
code. Fleetify is source-available instead: the code is public, and you can
read, change and share it within the licence's terms. The Apache License 2.0
that each version converts to after two years is an open source licence.

## What the licence allows

The licence lets you use, copy, change, create derivative works from, publicly
perform, publicly display and redistribute the code for any Permitted Purpose,
which is any purpose other than a Competing Use. It names these as permitted:

- **Internal use.** Run Fleetify, or a version you built, for your own work,
  at any size of company.
- **Non-commercial education and research.**
- **Professional services** that you provide to others who are licensed under
  the same terms, such as helping a team set Fleetify up.

Within those purposes you can:

- **Change it.** Build Fleetify from source, modify it, and run your modified
  version.
- **Share it.** Give copies, with or without your changes, to others. Anyone
  who gets a copy from you must also get the licence, or a link to it, and the
  copyright notices in it. A modified version you distribute needs its own
  name and logo: see [TRADEMARKS.md](../TRADEMARKS.md).
- **Contribute.** Fork the repository, change it and send pull requests: see
  [CONTRIBUTING.md](../CONTRIBUTING.md).

The licence also gives a patent licence for what your permitted use needs; it
ends if you sue anyone claiming the code infringes a patent.

## What is not in this repository

Fleetify's intelligence is closed source. That is the Fleet orchestration
and the Auto routing that the official Fleetify app adds to the code in this
repository. They are not published and not under this licence; the official
app is under the [Terms of Service](https://fleetify.dev/legal/terms).

A build made from this repository runs every agent, provider and tool:
sessions, worktrees, terminals, Library and Routines. Fleet and Auto routing
come with the official app, and the Fleet panel points to it.

## Free use of the official app

The licence alone doesn't cover the official app's closed parts. The
[Terms of Service](https://fleetify.dev/legal/terms) add a separate grant for
the official Fleetify app: individuals, and businesses with fewer than 100
people (employees and contractors) and less than 1,000,000 USD in revenue in
the prior year, may use official Fleetify builds free for their own internal
work.

The grant covers the official builds that Fleetify publishes, as the Terms
define them. It doesn't cover a build you make from source or a modified
version: those are under the licence alone. Where this page and the Terms
differ, the Terms are what count.

## What needs a commercial licence

Without a commercial licence from the licensors, you can't:

- use the official app beyond the Terms' free-use grant: a business with 100
  or more people, or 1,000,000 USD or more in revenue in the prior year,
  needs a licence for its use of the official app too;
- sell or host Fleetify, or a modified version of it, as a commercial product
  or service that substitutes for Fleetify or offers substantially similar
  functionality;
- build Fleetify, or part of its code, into a competing product or service.

Company features, such as Cloud Agents, are paid in any case, whatever the
size of the company.

If you're unsure whether something you have in mind is allowed, ask before
you start: see [Commercial licences](#commercial-licences).

## What the licence doesn't cover

- **What you make with Fleetify.** The licence covers Fleetify's own code, not
  the software you build with it or what your agents produce.
- **Your plugins and integrations.** Plugins, MCP servers, agent templates
  and integrations that work with Fleetify, and don't copy its code, are your
  own work, under the licence you choose.
- **Third-party components.** The libraries Fleetify uses keep their own
  licences. Each release lists them in THIRD-PARTY-NOTICES, and the modified
  copies in `vendor/` keep theirs: tauri-runtime-wry Apache-2.0 OR MIT, and
  tinyasr Apache-2.0.
- **The Fleetify name and logo.** See [TRADEMARKS.md](../TRADEMARKS.md).

## Earlier versions

Everything Fleetify published before the change to FSL-1.1-ALv2 in its
current form keeps the licence it was published under:

- **From 1 December 2026 until the change to the PolyForm Noncommercial
  License 1.0.0,** the repository carried the
  [Functional Source License, Version 1.1, ALv2 Future License](../LICENSES/FSL-1.1-ALv2.txt)
  (FSL-1.1-ALv2), with the notice "Copyright 2026 The Fleetify Authors". The
  code published in that time remains available under it, and each such
  version becomes available under the Apache License 2.0 on the second
  anniversary of the date it was made available.
- **For a short time after that,** the repository carried the PolyForm
  Noncommercial License 1.0.0, which allows noncommercial purposes only. The
  code published under it remains available under it. Its text is at
  [polyformproject.org](https://polyformproject.org/licenses/noncommercial/1.0.0)
  and in the repository's git history.
- **Up to and including 0.4.0:** releases v0.2.0 to v0.4.0, and the repository
  from 18 November 2026 until 1 December 2026, came under the Apache License
  2.0 and remain available under it, forever. So does the code contributed
  under it before 1 December 2026.
  [LICENSES/Apache-2.0.txt](../LICENSES/Apache-2.0.txt) holds its text.
- **From 21 June to 18 November 2026,** the repository carried the MIT License.
  [LICENSES/MIT.txt](../LICENSES/MIT.txt) holds it, with its notice.

Every bundle carries the Apache, MIT and FSL texts in its `legal` folder, with
the LICENSE and NOTICE files.

## Contributions

Contributions come under the project's licence, and their authors also give
the maintainers the right to offer them under other terms, such as commercial
licences. [CONTRIBUTING.md](../CONTRIBUTING.md#licensing-your-contributions)
has the exact terms that your sign-off accepts. Because the licensors sell
commercial licences, outside code contributions will also need a contributor
licence agreement (CLA) before they are merged. The CLA is being prepared.

## Who offers the licence

Fleetify's licensors are Doruk Özgen, Hakan Karapınar and Ömer Arslan, its
three founders and maintainers (see
[CONTRIBUTING.md](../CONTRIBUTING.md#maintainers)). The copyright notice at the
top of the LICENSE file names them.

## Commercial licences

For a use the licence and the Terms don't cover, such as using the official
app at a larger company, or to ask whether a use is allowed, write to
[sales@fleetify.dev](mailto:sales@fleetify.dev).

## The account and the cloud service

The licence covers the code and the app. The Fleetify account the app signs in
with, and the fleetify.dev services behind it, are governed by the
[Terms of Service](https://fleetify.dev/legal/terms) and the
[Privacy Policy](https://fleetify.dev/legal/privacy).

## More about the FSL

The Functional Source License is a standard licence, published at
[fsl.software](https://fsl.software). Its SPDX identifier is `FSL-1.1-ALv2`.
