# Changelog

## [0.5.0](https://github.com/fleetifydev/fleetify/compare/v0.4.0...v0.5.0) (2027-01-02)


### ⚠ BREAKING CHANGES

* **app:** macOS 14 is the oldest macOS that Fleetify runs on, in place of macOS 11. On an older one 0.4.0 is the last version: turn off automatic updates there.
* **providers:** the Cursor CLI agent is removed. Existing Cursor sessions move to Grok Build and start a fresh conversation on Grok's default model; Cursor accounts are removed.
* builds from this repository no longer include Fleet's orchestration, Auto routing, the prompt enhancer or the built-in personas, and they have no automatic updates. The renderer now lives in ui/.
* **license:** new versions are no longer available under FSL-1.1-ALv2. Commercial use beyond the Terms' free-use grant requires a commercial licence.
* **license:** versions after 0.4.0 are licensed under the Functional Source License, Version 1.1, ALv2 Future License (FSL-1.1-ALv2) instead of the Apache License 2.0. Versions up to and including 0.4.0 were released under the Apache License 2.0 and remain available under it, as does the code contributed under it before this change.

### Features

* **agentic:** API agents use the user's remote MCP servers ([#199](https://github.com/fleetifydev/fleetify/issues/199)) ([750983b](https://github.com/fleetifydev/fleetify/commit/750983bccddd18406c7afd34f6d6129e6676f9b1))
* **agents:** let agents find and message each other ([#192](https://github.com/fleetifydev/fleetify/issues/192)) ([d791f5d](https://github.com/fleetifydev/fleetify/commit/d791f5d00edc3c7537c6056d77717e7340842b12))
* **agents:** tell each agent what the other agents in its project are doing ([#213](https://github.com/fleetifydev/fleetify/issues/213)) ([498d94b](https://github.com/fleetifydev/fleetify/commit/498d94b3e28434767bb41e357318a47333062b82))
* **analytics:** measure how Fleet and sessions are used ([#174](https://github.com/fleetifydev/fleetify/issues/174)) ([73cee49](https://github.com/fleetifydev/fleetify/commit/73cee4917691bfdc93b7d3712592f3937d2497c5))
* **app:** make the native apps the app ([#451](https://github.com/fleetifydev/fleetify/issues/451)) ([c0a9a89](https://github.com/fleetifydev/fleetify/commit/c0a9a89beb581f8f77fdc80e9f5dcda431240c30))
* **chat:** a composer the agent lives in, and its own memory in the memories pane ([#255](https://github.com/fleetifydev/fleetify/issues/255)) ([e6027bd](https://github.com/fleetifydev/fleetify/commit/e6027bd6aaf0e4042fbbc1a98299e04fbc16d9ff))
* **chat:** agents and Fleet ask you with a card, with room for your own answer ([#180](https://github.com/fleetifydev/fleetify/issues/180)) ([5ae9085](https://github.com/fleetifydev/fleetify/commit/5ae908558bb6f3af08141a80d90a9dd88d907ad0))
* **chat:** show the agent's icon beside what it does in Fleet's chat ([#206](https://github.com/fleetifydev/fleetify/issues/206)) ([9790702](https://github.com/fleetifydev/fleetify/commit/979070201c7f6565839d081aa1d3a00b6373a9ea))
* **chat:** show what Auto runs, gate Bypass permissions, and fix composer bugs ([#176](https://github.com/fleetifydev/fleetify/issues/176)) ([a89a439](https://github.com/fleetifydev/fleetify/commit/a89a4396507cc0e6deca87b7d1b0520e63758171))
* **cli-sessions:** find the sessions open in Codex, OpenCode, Grok Build and Antigravity ([#254](https://github.com/fleetifydev/fleetify/issues/254)) ([115784e](https://github.com/fleetifydev/fleetify/commit/115784ed2173734c87d2fd1914c9cf67e610405c))
* **cli-sessions:** find the sessions open in GitHub Copilot CLI, Kilo and oh-my-pi ([#257](https://github.com/fleetifydev/fleetify/issues/257)) ([176e967](https://github.com/fleetifydev/fleetify/commit/176e967dd3cfe70d6b7d0471cdca655e06c3d492))
* **cli-sessions:** find the sessions open in Kimi Code, Qwen Code, Cline, Hermes Agent and OpenClaw ([#256](https://github.com/fleetifydev/fleetify/issues/256)) ([0d71eb4](https://github.com/fleetifydev/fleetify/commit/0d71eb45d2972bed72ecff2cb799603dda7904da))
* **fleet:** a control center on a map of every session, with live usage ([#158](https://github.com/fleetifydev/fleetify/issues/158)) ([c5b9bd9](https://github.com/fleetifydev/fleetify/commit/c5b9bd9534f638456ec4627e600c82cef3dac387))
* **fleet:** ask for approval on tasks the Fleet dispatches ([#160](https://github.com/fleetifydev/fleetify/issues/160)) ([66618ee](https://github.com/fleetifydev/fleetify/commit/66618ee4984fa9cf47410ed237e7d585430d5cfa))
* **fleet:** cards that show how each agent is doing, and performance monitoring for every turn ([#162](https://github.com/fleetifydev/fleetify/issues/162)) ([0202df8](https://github.com/fleetifydev/fleetify/commit/0202df8abb25085172fde20dc5f222b25351e1a0))
* **fleet:** coordinate the agents on each request and bring their reports back to Fleet ([#168](https://github.com/fleetifydev/fleetify/issues/168)) ([00bc58f](https://github.com/fleetifydev/fleetify/commit/00bc58f36be1dd72167e4ae964749d655580eb2b))
* **fleet:** pick whether the agents Fleet starts ask first or run with full access ([#169](https://github.com/fleetifydev/fleetify/issues/169)) ([c822acd](https://github.com/fleetifydev/fleetify/commit/c822acd3d80478ab42e258435efb047814fd21c2))
* **fleet:** see the sessions open in other apps, read-only, with switches in Settings ([#252](https://github.com/fleetifydev/fleetify/issues/252)) ([c406d7c](https://github.com/fleetifydev/fleetify/commit/c406d7c098c4f5418a6e6f561847a61d32c90036))
* **fleet:** show Fleet's early access beside it ([#187](https://github.com/fleetifydev/fleetify/issues/187)) ([9b0f97c](https://github.com/fleetifydev/fleetify/commit/9b0f97c7e1fff8dc9c9bd5ae4e74ab8aafb52d6c))
* **fleet:** spawn agents in each provider's own permission mode ([#153](https://github.com/fleetifydev/fleetify/issues/153)) ([72c583c](https://github.com/fleetifydev/fleetify/commit/72c583c05ca980ea4820939b992de221a9233e21))
* **git:** Create PR in a session whose folder has no git repo yet ([#212](https://github.com/fleetifydev/fleetify/issues/212)) ([58ac5af](https://github.com/fleetifydev/fleetify/commit/58ac5af656fca54e70d971b5dae2e1929110a8c5))
* **gpui:** keep running in the notification area on Windows ([#453](https://github.com/fleetifydev/fleetify/issues/453)) ([1cf54f5](https://github.com/fleetifydev/fleetify/commit/1cf54f51b8295c714a00bba59b7c6e26d877d51c))
* **marketplace:** install Claude Code plugins and list Claude plugin catalogs ([#202](https://github.com/fleetifydev/fleetify/issues/202)) ([ad78ca7](https://github.com/fleetifydev/fleetify/commit/ad78ca7496035d93c573d0ef5088194b6c2a9616))
* **marketplace:** install plugins a catalog keeps in other repositories, pinned to a commit ([#203](https://github.com/fleetifydev/fleetify/issues/203)) ([deb8e73](https://github.com/fleetifydev/fleetify/commit/deb8e73f09b75f6e7bfb06b4c335434f3e3cbdd7))
* **marketplace:** read the v2 catalog and refuse plugins that need a newer Fleetify ([#198](https://github.com/fleetifydev/fleetify/issues/198)) ([4acefea](https://github.com/fleetifydev/fleetify/commit/4acefea524efc764ed59519dc0264f7599e3944a))
* **mcp:** connect Gmail, Google Calendar and Google Drive with one Google sign-in ([#196](https://github.com/fleetifydev/fleetify/issues/196)) ([047bf80](https://github.com/fleetifydev/fleetify/commit/047bf8090bfda3d098477b50e3fc3c0af5d26ecd))
* **mcp:** connect Slack and Asana from Settings → Integrations ([#197](https://github.com/fleetifydev/fleetify/issues/197)) ([3fbeee8](https://github.com/fleetifydev/fleetify/commit/3fbeee85b29556b1570cb879622bbc2706b8fc25))
* **mcp:** install MCP bundles (.mcpb) as local servers for every agent ([#205](https://github.com/fleetifydev/fleetify/issues/205)) ([66ebc7c](https://github.com/fleetifydev/fleetify/commit/66ebc7ce26879b9e62e1d0945eb88016c4c93cdc))
* **mcp:** reach SSE and WebSocket MCP servers through the gateway ([#204](https://github.com/fleetifydev/fleetify/issues/204)) ([8f106a9](https://github.com/fleetifydev/fleetify/commit/8f106a9c229dd284cccc160d878090d6327bd42b))
* **mcp:** route remote MCP servers through a local gateway ([#194](https://github.com/fleetifydev/fleetify/issues/194)) ([65773c7](https://github.com/fleetifydev/fleetify/commit/65773c7882acb499260326a6e5bb050ac481ab8f))
* **mcp:** show remote MCP servers' questions as Fleet cards ([#195](https://github.com/fleetifydev/fleetify/issues/195)) ([fbf18ae](https://github.com/fleetifydev/fleetify/commit/fbf18ae6c7f403e95b8b402fc6d2d0e34914bee2))
* **mcp:** turn servers off, auto-approve tools, env vars, headers helpers and your own OAuth client ([#200](https://github.com/fleetifydev/fleetify/issues/200)) ([2b99337](https://github.com/fleetifydev/fleetify/commit/2b993376199c070b956b401ed7fb7cce96dd2d55))
* **native:** take over the settings of 0.4.0 at the first start ([#450](https://github.com/fleetifydev/fleetify/issues/450)) ([ec631e7](https://github.com/fleetifydev/fleetify/commit/ec631e7ea0adf387258a770e67344de6e4ed19a3))
* **onboarding:** open with a launch that moves like the system, in the desktop's colour ([#190](https://github.com/fleetifydev/fleetify/issues/190)) ([4dadc1d](https://github.com/fleetifydev/fleetify/commit/4dadc1d882f73a644484ef50dcd82aba9168ba4d))
* **plugins:** connect Gmail, Calendar, Drive, Asana and GitHub from their plugin pages ([#208](https://github.com/fleetifydev/fleetify/issues/208)) ([85eed3f](https://github.com/fleetifydev/fleetify/commit/85eed3f53d4f985b40cea955aecaad3e1d7d5197))
* **plugins:** GitHub built in, a Connectors section, and Plugins instead of Marketplace ([#215](https://github.com/fleetifydev/fleetify/issues/215)) ([2aa0595](https://github.com/fleetifydev/fleetify/commit/2aa0595477b27b9566f70c75ef14579069f29e06))
* **providers:** add Kilo, Cline, Qwen Code, Goose, Kiro, oh-my-pi, Pi and OpenClaw agents ([#132](https://github.com/fleetifydev/fleetify/issues/132)) ([92c0ef2](https://github.com/fleetifydev/fleetify/commit/92c0ef2823cf3bdbe6904c051ec95a2b29974fd3))
* **providers:** run Antigravity CLI over ACP, with approvals and model choice ([#151](https://github.com/fleetifydev/fleetify/issues/151)) ([14eac04](https://github.com/fleetifydev/fleetify/commit/14eac048f8939874d759cb554dd949885ee77f91))
* **remote:** connect to your servers from Fleetify ([#140](https://github.com/fleetifydev/fleetify/issues/140)) ([dc81d8e](https://github.com/fleetifydev/fleetify/commit/dc81d8eb0e9cc02d567bd51de7c57d3b1619f9e6))
* **routing:** learn from the user's own turns, and route OpenRouter with Auto Code ([#177](https://github.com/fleetifydev/fleetify/issues/177)) ([00930ab](https://github.com/fleetifydev/fleetify/commit/00930ab7a96db93a4a537bb816c261618b4fed91))
* **routing:** let the user's router pick Fleet's agents and models, and add OpenRouter, Requesty, LiteLLM, Portkey, Vercel and Cloudflare ([#172](https://github.com/fleetifydev/fleetify/issues/172)) ([84a9a9e](https://github.com/fleetifydev/fleetify/commit/84a9a9e3fa4e2bc283bb82b28fe9df9873b72df1))
* **routing:** list the routers the backend actually registered ([#227](https://github.com/fleetifydev/fleetify/issues/227)) ([5684b18](https://github.com/fleetifydev/fleetify/commit/5684b18b0b702e1c6d0f6af112d6406bbfd04051))
* **settings:** a simpler Routers page, with each router's icon ([#178](https://github.com/fleetifydev/fleetify/issues/178)) ([e8aef06](https://github.com/fleetifydev/fleetify/commit/e8aef06569f79cc52e57f757ca6fe2224ff44821))
* **settings:** see every device and browser signed in to your account, and sign any of them out ([#191](https://github.com/fleetifydev/fleetify/issues/191)) ([903e867](https://github.com/fleetifydev/fleetify/commit/903e867dc63e3542a22e9462d658ed4d150f697b))
* **sidebar:** list the sessions open on your other devices ([#201](https://github.com/fleetifydev/fleetify/issues/201)) ([4b149b8](https://github.com/fleetifydev/fleetify/commit/4b149b89573e2529b3fe1c5c4ebfa3ce2f558a26))
* **telemetry:** send the app version and OS in dashboard-sync heartbeats ([#171](https://github.com/fleetifydev/fleetify/issues/171)) ([48cefcf](https://github.com/fleetifydev/fleetify/commit/48cefcf80d72fc5c53e9916e5ac9969eb2bf2e0c))
* **tray:** offer "Restart to update" when an update is ready ([#229](https://github.com/fleetifydev/fleetify/issues/229)) ([d3c3a50](https://github.com/fleetifydev/fleetify/commit/d3c3a50c4ab7c8d2b0cb8c2bb652a0983e8f697f))
* **voice:** offer TinyASR beside Whisper for dictation on this computer ([#446](https://github.com/fleetifydev/fleetify/issues/446)) ([c34bf97](https://github.com/fleetifydev/fleetify/commit/c34bf970757bf51d8a526ddc327bcffdf93b31f7))
* **workspace:** a tabbed side panel with an IDE-like Files, a calmer terminal, background tasks and side chat ([#224](https://github.com/fleetifydev/fleetify/issues/224)) ([948a33d](https://github.com/fleetifydev/fleetify/commit/948a33d2d43d4182e57d8e21cde85301ce0816db))


### Bug Fixes

* **agents:** give a prompt that starts with a path the peer note ([#228](https://github.com/fleetifydev/fleetify/issues/228)) ([d87c916](https://github.com/fleetifydev/fleetify/commit/d87c916cddfb1c83db24213d079f8eda4165ea0a))
* **backend:** return real token counts from the bulk session stats ([#166](https://github.com/fleetifydev/fleetify/issues/166)) ([fc92b7c](https://github.com/fleetifydev/fleetify/commit/fc92b7cf2c61ea8e00aa55a3c106cad352a4d46d))
* **browser:** check certificates, confine the agent browser and its permissions ([#138](https://github.com/fleetifydev/fleetify/issues/138)) ([1329e9f](https://github.com/fleetifydev/fleetify/commit/1329e9fca8c3b88fdf3bd69bbce9a4fa0f47d165))
* **changes:** show new files, and reload when a turn ends ([#259](https://github.com/fleetifydev/fleetify/issues/259)) ([e4a04c0](https://github.com/fleetifydev/fleetify/commit/e4a04c0a6434081c8a97f00b1baf513c60829b4e))
* **chat:** allow once with Mod+Shift+Enter, and never with a held key ([#434](https://github.com/fleetifydev/fleetify/issues/434)) ([bbd0c09](https://github.com/fleetifydev/fleetify/commit/bbd0c0911c8ad67d031fb69624bcbf0e32d44e6d))
* **chat:** keep a stopped turn out of the next, and number lists ([#282](https://github.com/fleetifydev/fleetify/issues/282)) ([6cb8800](https://github.com/fleetifydev/fleetify/commit/6cb880068012aa780a497048fd6f44a48df7829b))
* **chat:** render toolbar menus beside their chip, not inside its button ([#170](https://github.com/fleetifydev/fleetify/issues/170)) ([d751163](https://github.com/fleetifydev/fleetify/commit/d7511638ff3c80fbc060ca5eb1421b62c87d05bb))
* **chat:** stop the auto-intro from renaming sessions that already have messages ([#193](https://github.com/fleetifydev/fleetify/issues/193)) ([f0c1b98](https://github.com/fleetifydev/fleetify/commit/f0c1b984796c685e8b7c1bca38b91a3f00bfeee7))
* **container:** keep git config files read-only when the project is named by a short path ([#242](https://github.com/fleetifydev/fleetify/issues/242)) ([eb27e90](https://github.com/fleetifydev/fleetify/commit/eb27e907c8ff2c2ae114168e504341d824543ff9))
* **fleet:** answer READ_AGENT history reads in the same exchange ([#167](https://github.com/fleetifydev/fleetify/issues/167)) ([12ca65d](https://github.com/fleetifydev/fleetify/commit/12ca65d090bdf9c49e1c190a9f4ef1da458dc901))
* **fleet:** give Fleet its orchestrator prompt when it runs on OpenCode ([#163](https://github.com/fleetifydev/fleetify/issues/163)) ([0da9481](https://github.com/fleetifydev/fleetify/commit/0da94817f71e85e01a5d0596d3aba06f87f2bb00))
* **git:** give a project inside another repo the signed-in name ([#430](https://github.com/fleetifydev/fleetify/issues/430)) ([27ce03d](https://github.com/fleetifydev/fleetify/commit/27ce03dcde023c110d30fb13d77f9f2162ee8b9b))
* **gpui:** open the menu on selected text without ending the app ([#442](https://github.com/fleetifydev/fleetify/issues/442)) ([f96b4ec](https://github.com/fleetifydev/fleetify/commit/f96b4ecd0e07a92dd2ac92b4b22b5be9fd0608db))
* harden git calls, the GitHub token, helper CLIs, containers and file writes ([#144](https://github.com/fleetifydev/fleetify/issues/144)) ([022cb6f](https://github.com/fleetifydev/fleetify/commit/022cb6f208f07bd22a3b895b4258ccfb935aefcd))
* harden sign-in, account scoping, outbound requests and process spawning ([83d603d](https://github.com/fleetifydev/fleetify/commit/83d603dd6bb4d465c647f498df7f0534ce8e2277))
* keep internal credentials off command lines and child environments ([#135](https://github.com/fleetifydev/fleetify/issues/135)) ([569984b](https://github.com/fleetifydev/fleetify/commit/569984be838a8e1c3c7335adc1138ebb6f337a66))
* **models:** don't pin a session to Hermes' last-known model after a failed probe ([#235](https://github.com/fleetifydev/fleetify/issues/235)) ([d39e4e2](https://github.com/fleetifydev/fleetify/commit/d39e4e225813cfebef98c05e5aded134b08d1733))
* **models:** load every provider's model list before the app opens ([#211](https://github.com/fleetifydev/fleetify/issues/211)) ([512a7ca](https://github.com/fleetifydev/fleetify/commit/512a7ca2237eb888305c5ce2ea16d60f1ca6008d))
* **native:** bring the keyboard libraries that a Linux system may lack ([#449](https://github.com/fleetifydev/fleetify/issues/449)) ([fc83650](https://github.com/fleetifydev/fleetify/commit/fc83650791881f93d4d8956e1ea9e1a29e1880c5))
* **native:** open only web and email links, and say why the app didn't start ([#454](https://github.com/fleetifydev/fleetify/issues/454)) ([3dec6ec](https://github.com/fleetifydev/fleetify/commit/3dec6ec1a49c3c6b76b23d1bcdca49779a9a7dc2))
* **ollama:** send chat to the saved address or OLLAMA_HOST ([7809df5](https://github.com/fleetifydev/fleetify/commit/7809df599f0635309fb7f2a83419e8523c399247))
* **onboarding:** keep the splash up until sign-in state is known ([#232](https://github.com/fleetifydev/fleetify/issues/232)) ([42b0a76](https://github.com/fleetifydev/fleetify/commit/42b0a7637eefd3108469bdb5948c7a81040903f7))
* **onboarding:** test the Grok key just entered, not the startup cache ([#234](https://github.com/fleetifydev/fleetify/issues/234)) ([e03c51d](https://github.com/fleetifydev/fleetify/commit/e03c51dacf4b54b41e86970bb19b3b36fa11b055))
* **permissions:** clamp agent-to-agent actions and key approvals on what runs ([#139](https://github.com/fleetifydev/fleetify/issues/139)) ([72b4266](https://github.com/fleetifydev/fleetify/commit/72b426613f78417d1dc62ea2f569ced8bc1e2f32))
* **permissions:** rank the Antigravity CLI's modes for the spawn clamps ([#157](https://github.com/fleetifydev/fleetify/issues/157)) ([4814373](https://github.com/fleetifydev/fleetify/commit/4814373cc64051afd57e607176a9376a2fdd512d))
* **plugins:** check plugin contents, gate unattended updates and back up user files ([#137](https://github.com/fleetifydev/fleetify/issues/137)) ([69504db](https://github.com/fleetifydev/fleetify/commit/69504db048bc0a56f7adb0a6c2204c41ebb624c1))
* **plugins:** development builds install plugins made for the next version ([#214](https://github.com/fleetifydev/fleetify/issues/214)) ([1c22952](https://github.com/fleetifydev/fleetify/commit/1c2295207346ffa8d9822e475488443d7f037562))
* **providers:** don't take OpenCode's desktop app for its command line tool ([#429](https://github.com/fleetifydev/fleetify/issues/429)) ([28b03ec](https://github.com/fleetifydev/fleetify/commit/28b03ec58447150f93714e4a0df0a52727edc608))
* **providers:** OpenCode refusals and agent files written before OpenCode 2 ([#230](https://github.com/fleetifydev/fleetify/issues/230)) ([b5d700a](https://github.com/fleetifydev/fleetify/commit/b5d700a7532dea8cb56599004b5a8ce3e65ae4bf))
* **providers:** send the health-check key the way the provider expects ([#219](https://github.com/fleetifydev/fleetify/issues/219)) ([4721704](https://github.com/fleetifydev/fleetify/commit/4721704e25b30f19a7ef621c3e7cd3169b71e578))
* **providers:** send the model the user picked, not the first baked one ([#141](https://github.com/fleetifydev/fleetify/issues/141)) ([16c487b](https://github.com/fleetifydev/fleetify/commit/16c487b6aa277147aeb9a159e87864331198f8b7))
* **providers:** support OpenCode 2 ([#217](https://github.com/fleetifydev/fleetify/issues/217)) ([c845a7b](https://github.com/fleetifydev/fleetify/commit/c845a7bcfa3dbaaf3da68913a67273263cb623a5))
* **reveng:** refuse a trailing space the save tool trimmed away ([#249](https://github.com/fleetifydev/fleetify/issues/249)) ([c85da7c](https://github.com/fleetifydev/fleetify/commit/c85da7c3c1caad4f9d16b86eff3d010a2ce9d9fa))
* **reveng:** return the saved asset's path without the verbatim prefix ([#243](https://github.com/fleetifydev/fleetify/issues/243)) ([3e80fc0](https://github.com/fleetifydev/fleetify/commit/3e80fc07f2953930c4a9cbf7841a134ad53706bd))
* **sessions:** a turn keeps running when its connection drops ([#152](https://github.com/fleetifydev/fleetify/issues/152)) ([593a932](https://github.com/fleetifydev/fleetify/commit/593a932012d1b644b17d99c2cf89cc7d7766644b))
* **sessions:** subscribe to a backend session before sending it commands ([#240](https://github.com/fleetifydev/fleetify/issues/240)) ([1ff17e2](https://github.com/fleetifydev/fleetify/commit/1ff17e2459d1f40c771710c073b8d405dd1da4b5))
* **settings:** show the text of the Antigravity setup button ([#280](https://github.com/fleetifydev/fleetify/issues/280)) ([37333e3](https://github.com/fleetifydev/fleetify/commit/37333e3576cbd53b8f5097a8fcf43659e30a4ae1))
* **sidebar:** show back/forward and the Map/Chat switch on every platform ([#251](https://github.com/fleetifydev/fleetify/issues/251)) ([be7226f](https://github.com/fleetifydev/fleetify/commit/be7226fb9c10d32235c362079c2bbb9b4ff8e7a7))
* **telemetry:** keep the dashboard's sessions in step with the app ([#189](https://github.com/fleetifydev/fleetify/issues/189)) ([d9d29f0](https://github.com/fleetifydev/fleetify/commit/d9d29f0897f4fffcc2cdb6a978446392463b0187))
* **ui:** show the sidebar's menus and dialogs over the whole window ([#281](https://github.com/fleetifydev/fleetify/issues/281)) ([a5c382e](https://github.com/fleetifydev/fleetify/commit/a5c382e8b37c3bad4b4c0b56d599d2a686815e74))
* **updater:** install Linux updates with the package manager ([#433](https://github.com/fleetifydev/fleetify/issues/433)) ([52608c5](https://github.com/fleetifydev/fleetify/commit/52608c59e7cee67b82799c45351ab017f7e30c23))
* **updater:** turn down an update that needs a newer macOS ([#435](https://github.com/fleetifydev/fleetify/issues/435)) ([203365a](https://github.com/fleetifydev/fleetify/commit/203365a0b8b3f2070f2135ed6ffeb99ca2b1ae1c))
* **voice:** close the microphone when the chat is left ([#302](https://github.com/fleetifydev/fleetify/issues/302)) ([6947504](https://github.com/fleetifydev/fleetify/commit/694750474a93c0c6380c5d7094ba2ecd562abc97))


### Performance Improvements

* **gpui:** let Fleet's cards come in without drawing their letters anew ([#445](https://github.com/fleetifydev/fleetify/issues/445)) ([248e8a8](https://github.com/fleetifydev/fleetify/commit/248e8a86a1b140979ebe65414aa545972086d031))
* **gpui:** scroll a chat in time for 120 Hz and more ([#440](https://github.com/fleetifydev/fleetify/issues/440)) ([4c5a26f](https://github.com/fleetifydev/fleetify/commit/4c5a26f70512796fae6369a6651060d4426d18a5))
* **gpui:** zoom Fleet's map without drawing every letter anew ([#441](https://github.com/fleetifydev/fleetify/issues/441)) ([8556291](https://github.com/fleetifydev/fleetify/commit/855629168c95cf324ae00390b3a967bf5b977ccd))
* **voice:** make TinyASR faster on processors without AVX2 ([#447](https://github.com/fleetifydev/fleetify/issues/447)) ([fc31886](https://github.com/fleetifydev/fleetify/commit/fc31886234e8b3fcb805d6210aab97b9fe629ced))


### Dependencies

* bump cpal to 0.18 ([#226](https://github.com/fleetifydev/fleetify/issues/226)) ([2fad55b](https://github.com/fleetifydev/fleetify/commit/2fad55b13502a05e5a2f815e60c47228d7bddf69))
* bump cross-spawn to 7.1.2 and cookie to 0.18.3 ([#223](https://github.com/fleetifydev/fleetify/issues/223)) ([a3de192](https://github.com/fleetifydev/fleetify/commit/a3de192e0ca0370d8df2eb201c03824421927cc9))
* bump dompurify from 3.4.17 to 3.5.1 ([#165](https://github.com/fleetifydev/fleetify/issues/165)) ([b37c2e1](https://github.com/fleetifydev/fleetify/commit/b37c2e1368cf1aca13b624c1be430796de4b2946))
* bump jsonwebtoken to 12 (GHSA-h395-gr6q-cpjc) ([#222](https://github.com/fleetifydev/fleetify/issues/222)) ([f08fe98](https://github.com/fleetifydev/fleetify/commit/f08fe987b19c627f704ad4c15af2683c32ef4141))
* bump lucide-react to 1.x ([#231](https://github.com/fleetifydev/fleetify/issues/231)) ([310ac9e](https://github.com/fleetifydev/fleetify/commit/310ac9e9e84170417618fd254628b1aaad43bf59))
* bump parse5 and hast-util-from-html ([#276](https://github.com/fleetifydev/fleetify/issues/276)) ([61ecd52](https://github.com/fleetifydev/fleetify/commit/61ecd5276781b5c84c1c67c9e522a4a0e07a6182))
* bump rand to 0.10 ([#233](https://github.com/fleetifydev/fleetify/issues/233)) ([a3c6c36](https://github.com/fleetifydev/fleetify/commit/a3c6c361faf17d319107be300cb7c5b75feed8bb))
* bump serde_json to 1.0.157 (RUSTSEC-2026-0649, RUSTSEC-2026-0650) ([#209](https://github.com/fleetifydev/fleetify/issues/209)) ([1786423](https://github.com/fleetifydev/fleetify/commit/1786423d0535138db8b94a4c1626549b485cb4b0))
* bump shiki to 4.x ([#236](https://github.com/fleetifydev/fleetify/issues/236)) ([333b089](https://github.com/fleetifydev/fleetify/commit/333b089cd06cdfebbddffbdaaff416f78e5e6a38))
* bump sqlx to 0.9.1 and libsqlite3-sys to 0.39.1 ([#89](https://github.com/fleetifydev/fleetify/issues/89)) ([1375f7f](https://github.com/fleetifydev/fleetify/commit/1375f7f221416f038fda08f3e29ca9fa01a49860))
* bump tailwind-merge to 3.x ([#238](https://github.com/fleetifydev/fleetify/issues/238)) ([c91280d](https://github.com/fleetifydev/fleetify/commit/c91280d9142503f5fd44d7854d4a1a12b35b094c))
* bump the npm-production group across 1 directory with 4 updates ([#221](https://github.com/fleetifydev/fleetify/issues/221)) ([01b05e5](https://github.com/fleetifydev/fleetify/commit/01b05e5086980f3f73bb5a699a5bec60105d849b))
* bump toml to 1 ([#237](https://github.com/fleetifydev/fleetify/issues/237)) ([5e5d56b](https://github.com/fleetifydev/fleetify/commit/5e5d56bd228ad18e9ffb0e252dd396e5d80affe2))
* bump which to 8 ([#239](https://github.com/fleetifydev/fleetify/issues/239)) ([2a06e2a](https://github.com/fleetifydev/fleetify/commit/2a06e2aa3f6fb92eccd9a77208749ef5964a3cd2))
* bump windows-sys from 0.59.0 to 0.61.2 ([#126](https://github.com/fleetifydev/fleetify/issues/126)) ([6075959](https://github.com/fleetifydev/fleetify/commit/6075959e98f26c7bec611ba93884de857ad62261))
* move the test rsa dependency to 0.10 ([#248](https://github.com/fleetifydev/fleetify/issues/248)) ([39a128a](https://github.com/fleetifydev/fleetify/commit/39a128ae625086b1f5aa9eadb906a1b61bb37c59))
* update tiny_http to 0.12.2 ([#438](https://github.com/fleetifydev/fleetify/issues/438)) ([c32be35](https://github.com/fleetifydev/fleetify/commit/c32be35013045613021000409bb979306cee6acb))
* update zbus to 5.19.3 and 6.12.0, and zgvariant to 2.1.0 ([#443](https://github.com/fleetifydev/fleetify/issues/443)) ([fd8519e](https://github.com/fleetifydev/fleetify/commit/fd8519ebe40860ac95bc3e100f264351363d20ff))


### Miscellaneous Chores

* **license:** license new versions under PolyForm Noncommercial ([#159](https://github.com/fleetifydev/fleetify/issues/159)) ([4709d2f](https://github.com/fleetifydev/fleetify/commit/4709d2fbf09a1797182adecd4045999dbd6bec93))
* **license:** license new versions under the Functional Source License ([#131](https://github.com/fleetifydev/fleetify/issues/131)) ([b6cb957](https://github.com/fleetifydev/fleetify/commit/b6cb9577afca75c48b257a078696b7d03a41832c))


### Code Refactoring

* move Fleet's intelligence out of the open repository ([#181](https://github.com/fleetifydev/fleetify/issues/181)) ([4b13d40](https://github.com/fleetifydev/fleetify/commit/4b13d407f646c51ae43138e9a3e634ddaf28f265))
* **providers:** retire Cursor CLI, which became Grok Build ([#210](https://github.com/fleetifydev/fleetify/issues/210)) ([2ef10e7](https://github.com/fleetifydev/fleetify/commit/2ef10e753e4534c13626684ac868ed4f6d207611))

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
