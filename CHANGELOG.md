# Changelog

## [0.4.0](https://github.com/fleetifydev/fleetify/compare/v0.3.2...v0.4.0) (2026-11-30)


### Features

* **models:** load Ollama suggestions from the catalog ([#96](https://github.com/fleetifydev/fleetify/issues/96)) ([a93368c](https://github.com/fleetifydev/fleetify/commit/a93368c97ae83c163d8d25dcd955e9b30724a4e0)), closes [#94](https://github.com/fleetifydev/fleetify/issues/94)
* **onboarding:** a calm blue brand backdrop and a new sign-in headline ([#98](https://github.com/fleetifydev/fleetify/issues/98)) ([560287e](https://github.com/fleetifydev/fleetify/commit/560287e389b909bda8621aadfa708df90de260dc))
* **pricing:** price models from the catalog; fix routing, meta costs and memory windows ([#113](https://github.com/fleetifydev/fleetify/issues/113)) ([00b7775](https://github.com/fleetifydev/fleetify/commit/00b7775740dd0ff15cd10f0bd7221a999066df6b))
* **sessions:** show Claude Code sessions running in your terminals in Fleet, live ([#111](https://github.com/fleetifydev/fleetify/issues/111)) ([4714034](https://github.com/fleetifydev/fleetify/commit/47140341a893435f9fd41835a5dece26459a536e))
* **window:** open centred with the native macOS zoom, and drag the launch screens ([#97](https://github.com/fleetifydev/fleetify/issues/97)) ([910e588](https://github.com/fleetifydev/fleetify/commit/910e588821c63a60ed39fb08de10e49e09723338))


### Bug Fixes

* accept owner/repo typed with a trailing slash and space ([#85](https://github.com/fleetifydev/fleetify/issues/85)) ([88b2b70](https://github.com/fleetifydev/fleetify/commit/88b2b70375126c82e6572ff4fa1947e737d335bf))
* **agentic:** honour Stop mid-turn and bound what the tools can do ([#103](https://github.com/fleetifydev/fleetify/issues/103)) ([05260e6](https://github.com/fleetifydev/fleetify/commit/05260e6d37d8450ee5b1e77ce27f72b5a4ae64d8))
* **backend:** MCP probes, Studio and background polling that hang, leak or mislead ([#112](https://github.com/fleetifydev/fleetify/issues/112)) ([24d623e](https://github.com/fleetifydev/fleetify/commit/24d623ed4a9befc5e891bdfe8ea0dec7bffcb42e))
* **bridges:** Claude prompts, errors and stderr; Codex approvals, lifecycle and usage ([#104](https://github.com/fleetifydev/fleetify/issues/104)) ([05d679d](https://github.com/fleetifydev/fleetify/commit/05d679dfc32898cb482f60f737259c9713598596))
* **bridges:** stop leaking ACP agents, keep file requests in the project, report HTTP stream errors ([#107](https://github.com/fleetifydev/fleetify/issues/107)) ([ad79a01](https://github.com/fleetifydev/fleetify/commit/ad79a0114ba787e533cccbfbaf2574f4678cf6d8))
* **composer:** New session opens at once and asks what we're working on ([#101](https://github.com/fleetifydev/fleetify/issues/101)) ([e8810dd](https://github.com/fleetifydev/fleetify/commit/e8810dd8e4e0bedff71c2504a3bdb72373b04f1f))
* **container:** pass agent settings to docker exec by name ([#110](https://github.com/fleetifydev/fleetify/issues/110)) ([40b0351](https://github.com/fleetifydev/fleetify/commit/40b0351976560d95fecac985a7651d38f508f7ab))
* keep working offline, and bound fetches, link opening and the resume picker ([#116](https://github.com/fleetifydev/fleetify/issues/116)) ([4f520d4](https://github.com/fleetifydev/fleetify/commit/4f520d413a4250e5df00ad7736a0c1d0079ed37f))
* make the Files, SSH and container browsers, provider scan and account delete safe ([#115](https://github.com/fleetifydev/fleetify/issues/115)) ([9744e91](https://github.com/fleetifydev/fleetify/commit/9744e91cb377b9d5b183672428a15f75a3977404))
* **marketplace:** show plugin icons again ([#100](https://github.com/fleetifydev/fleetify/issues/100)) ([c1347e9](https://github.com/fleetifydev/fleetify/commit/c1347e9daf981aeeeb4a7a31d0b51829ab1ee436))
* **models:** refresh the curated Ollama catalog ([#93](https://github.com/fleetifydev/fleetify/issues/93)) ([d308705](https://github.com/fleetifydev/fleetify/commit/d3087050ca73e088107066243433b2f914a1aee9)), closes [#72](https://github.com/fleetifydev/fleetify/issues/72)
* **plugins:** stop deleting and overwriting the user's own agent files ([#106](https://github.com/fleetifydev/fleetify/issues/106)) ([87c403c](https://github.com/fleetifydev/fleetify/commit/87c403c657c2e598f09f99a95a08aed6bc214768))
* **providers:** accurate sign-in status and a sign-in flow for every CLI agent ([#102](https://github.com/fleetifydev/fleetify/issues/102)) ([8f980c0](https://github.com/fleetifydev/fleetify/commit/8f980c07f8ca16df789ba1dbbfcf72c4a7d6c836))
* **providers:** credit OpenRouter chat turns to Fleetify ([#130](https://github.com/fleetifydev/fleetify/issues/130)) ([9a1ed46](https://github.com/fleetifydev/fleetify/commit/9a1ed467cba59f8c87d43d43bc148ff76d7c01b0))
* **sessions:** keep dispatched turns and credentials inside the container ([#109](https://github.com/fleetifydev/fleetify/issues/109)) ([710a14c](https://github.com/fleetifydev/fleetify/commit/710a14c6ccd7a73d065b5890509ee68097256bd4))
* **shell:** keep sign-in offline, keep GitHub tokens on GitHub, no nested repos from createPR ([#105](https://github.com/fleetifydev/fleetify/issues/105)) ([c1d9d94](https://github.com/fleetifydev/fleetify/commit/c1d9d9489a656549050a10c2e856ab0fd95d828d))
* **telemetry:** deliver turn events promptly, survive outages and dead sockets ([#114](https://github.com/fleetifydev/fleetify/issues/114)) ([242a5d8](https://github.com/fleetifydev/fleetify/commit/242a5d894c599c018fde43427ac804900c3f5a28))
* **telemetry:** stop re-sending events the dashboard already has ([#108](https://github.com/fleetifydev/fleetify/issues/108)) ([6d8a530](https://github.com/fleetifydev/fleetify/commit/6d8a530304ad7a750febb20abde64175f44b9331))
* **tls:** trust the operating system's certificate store ([#128](https://github.com/fleetifydev/fleetify/issues/128)) ([e9e4ebf](https://github.com/fleetifydev/fleetify/commit/e9e4ebf8a3e43ffed4ce2031235473c8755c7c04))


### Dependencies

* bump winreg to 0.55 and windows-sys to 0.59 ([#92](https://github.com/fleetifydev/fleetify/issues/92)) ([0ca5fd9](https://github.com/fleetifydev/fleetify/commit/0ca5fd9bb0044249969b0511d5d86066418c3cad))

## [0.3.2](https://github.com/fleetifydev/fleetify/compare/v0.3.1...v0.3.2) (2026-11-23)


### Bug Fixes

* **backend:** end git's options before a repository URL ([#81](https://github.com/fleetifydev/fleetify/issues/81)) ([7995590](https://github.com/fleetifydev/fleetify/commit/7995590aae661d48609a99ed741ab97c0743c55a))
* **memory:** let memory-mcp reach the backend in every build ([#82](https://github.com/fleetifydev/fleetify/issues/82)) ([3c218c7](https://github.com/fleetifydev/fleetify/commit/3c218c7fe0d4db0635bec139399a74231997c8b4))


### Dependencies

* bump arboard from 3.6.1 to 3.7.0 ([#65](https://github.com/fleetifydev/fleetify/issues/65)) ([f6ef78d](https://github.com/fleetifydev/fleetify/commit/f6ef78dc21b421eec45900330f8d41be8d2d0df3))
* bump react-markdown from 9.1.0 to 10.1.0 ([#61](https://github.com/fleetifydev/fleetify/issues/61)) ([75d713a](https://github.com/fleetifydev/fleetify/commit/75d713ae5402f22d3a954b196282230b0563d3c0))
* bump the npm-production group across 1 directory with 2 updates ([#70](https://github.com/fleetifydev/fleetify/issues/70)) ([0eaaaf1](https://github.com/fleetifydev/fleetify/commit/0eaaaf10acdd756b8ec5a91632a495c5c3cc9a7c))
* bump tokio from 1.53.3 to 1.54.1 ([#64](https://github.com/fleetifydev/fleetify/issues/64)) ([ff1f1ec](https://github.com/fleetifydev/fleetify/commit/ff1f1ecd59fd64945de789ff84eccacd06a903cb))

## [0.3.1](https://github.com/fleetifydev/fleetify/compare/v0.3.0...v0.3.1) (2026-11-23)


### Bug Fixes

* **shell:** keep running on the first close without asking ([#67](https://github.com/fleetifydev/fleetify/issues/67)) ([0a9dddb](https://github.com/fleetifydev/fleetify/commit/0a9dddb953af80ed1528800e09ea30c226eae99d))

## [0.3.0](https://github.com/fleetifydev/fleetify/compare/v0.2.1...v0.3.0) (2026-11-23)


### Features

* **shell:** keep running in the notification area when the window is closed ([#37](https://github.com/fleetifydev/fleetify/issues/37)) ([33308be](https://github.com/fleetifydev/fleetify/commit/33308be599d00a1aee663bece59e05b1c2e18e5a))


### Bug Fixes

* **auth:** require the sign-in token's audience and issuer ([#51](https://github.com/fleetifydev/fleetify/issues/51)) ([e6286f0](https://github.com/fleetifydev/fleetify/commit/e6286f080b246203a5ead979f0753aca0d173b03))
* **updater:** bind each update's signature to its version ([#48](https://github.com/fleetifydev/fleetify/issues/48)) ([1587464](https://github.com/fleetifydev/fleetify/commit/1587464445e34fb28f6551bea8b8249597332c53))


### Dependencies

* drop sonner, which nothing uses ([#45](https://github.com/fleetifydev/fleetify/issues/45)) ([56ea42a](https://github.com/fleetifydev/fleetify/commit/56ea42adb75d1001bde25c7cbeb80e8e5bd361d5))
* update react-router and fflate, and use one KaTeX everywhere ([#47](https://github.com/fleetifydev/fleetify/issues/47)) ([ee4d67c](https://github.com/fleetifydev/fleetify/commit/ee4d67c0aa0919a0408479928b62c29dbcc201f8))
* update serde_with to 3.21 ([#52](https://github.com/fleetifydev/fleetify/issues/52)) ([f4af81b](https://github.com/fleetifydev/fleetify/commit/f4af81bed2e995485692dc3bbc27f0c726979284))
* update the Rust and npm runtime dependencies ([#43](https://github.com/fleetifydev/fleetify/issues/43)) ([b0069f1](https://github.com/fleetifydev/fleetify/commit/b0069f1f0058399d27422677426272eb494b6f0b))
* update tokio-tungstenite to 0.29 ([#44](https://github.com/fleetifydev/fleetify/issues/44)) ([626d4ee](https://github.com/fleetifydev/fleetify/commit/626d4eee0a9a45a07f5db4b21bd2ba888b0a9c3c))

## [0.2.1](https://github.com/fleetifydev/fleetify/compare/v0.2.0...v0.2.1) (2026-11-22)


### Bug Fixes

* **branding:** make the app icon visible on dark and light backgrounds ([#35](https://github.com/fleetifydev/fleetify/issues/35)) ([d3d4d04](https://github.com/fleetifydev/fleetify/commit/d3d4d04ecdaf21fe4d8248885f89d35ce106b2a7))
* **windows:** stop opening a console window for each background command ([#34](https://github.com/fleetifydev/fleetify/issues/34)) ([a1a9f65](https://github.com/fleetifydev/fleetify/commit/a1a9f6590b15174d49c954461be916ac9522cf53))

## [0.2.0](https://github.com/fleetifydev/fleetify/releases/tag/v0.2.0) (2026-11-22)

The first public release of Fleetify, a command center for AI agents: run Claude Code, Codex, OpenCode and more side by side from one desktop app, follow every session from the Fleet hub, and keep parallel work apart with git worktrees. Fleetify is open source under the Apache License 2.0.

**Install.** Pick the file for your system below and follow [INSTALL.md](https://github.com/fleetifydev/fleetify/blob/main/docs/INSTALL.md). Fleetify asks you to sign in with a free Fleetify account the first time it starts.

**About the warnings.** The Windows installer isn't code-signed, so Microsoft Defender SmartScreen warns you before it runs. The macOS app is signed with Fleetify's own certificate and isn't notarized by Apple, so macOS asks you to allow it once. INSTALL.md walks through both. Every file is listed in `SHA256SUMS` and has a GitHub build provenance attestation; [Verify a download](https://github.com/fleetifydev/fleetify/blob/main/docs/INSTALL.md#verify-a-download) shows how to check them.

**Updates.** From this release on, Fleetify checks for updates when it starts and every six hours, downloads them in the background, and installs them when you choose **Restart to update**.

### Features

* **onboarding:** link the terms and the privacy policy from the sign-in screen ([#29](https://github.com/fleetifydev/fleetify/issues/29)) ([c160cfb](https://github.com/fleetifydev/fleetify/commit/c160cfb71f788b1ed410f789499d6ce724e45272))
* **release:** publish signed releases with release-please ([#27](https://github.com/fleetifydev/fleetify/issues/27)) ([37a8901](https://github.com/fleetifydev/fleetify/commit/37a8901b42e2e26cce16a07d4e25f163f5ebe123))
* **updater:** download updates in the background and restart to install ([#25](https://github.com/fleetifydev/fleetify/issues/25)) ([efa6686](https://github.com/fleetifydev/fleetify/commit/efa6686bcb6502d0af6a95f4ecfcf4ff2ab8752e))

### Bug Fixes

* **backend:** load the built-in config and keep fleet.db in ~/.fleetify ([#19](https://github.com/fleetifydev/fleetify/issues/19)) ([11e6eac](https://github.com/fleetifydev/fleetify/commit/11e6eac356589fbc076f7854ac35f12d3cc532f7))
* **fleet-wipe:** refuse unknown arguments and require --yes to delete ([#21](https://github.com/fleetifydev/fleetify/issues/21)) ([5ae76e3](https://github.com/fleetifydev/fleetify/commit/5ae76e3529829a0536304614bb0096aaabbd28de))
* **models:** ship an up-to-date offline model catalog ([#24](https://github.com/fleetifydev/fleetify/issues/24)) ([601dcc9](https://github.com/fleetifydev/fleetify/commit/601dcc943c1afa1c03e20c51fc210364c3345887))
* pre-release hardening ([#3](https://github.com/fleetifydev/fleetify/issues/3)) ([dd1a825](https://github.com/fleetifydev/fleetify/commit/dd1a825301a33ccef9ea70f7ee900943ee37d5ed))
* release readiness for the first public release ([#2](https://github.com/fleetifydev/fleetify/issues/2)) ([c3dc869](https://github.com/fleetifydev/fleetify/commit/c3dc8694f397adc3754b017aa453ed8329cf31cd))

### Dependencies

* move to zip 9 ([#22](https://github.com/fleetifydev/fleetify/issues/22)) ([bf4fa21](https://github.com/fleetifydev/fleetify/commit/bf4fa21a9954880d37303bffef34ff069cebfc6c))
* update url to 2.5.9 ([#33](https://github.com/fleetifydev/fleetify/issues/33)) ([da72f22](https://github.com/fleetifydev/fleetify/commit/da72f22256ec6390dcf761277a62c48dd62c5cfc))
