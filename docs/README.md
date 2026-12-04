# Cirquora documentation

Cirquora is a cross-platform orchestrator for a pool of local Tor proxies (SOCKS5 and HTTP CONNECT) with distinct exit IPs, a one-click "New IP", and per-endpoint exit-country control, plus an experimental whole-system mode with a kill switch. It is pre-alpha: the proxy pool is verified on macOS (and, headless, in Linux containers); whole-system mode is experimental and verified only in a Linux container lab. Start with the [project README](../README.md) for the overview, architecture diagram and honest limits.

## Read in this order

| If you want to... | Read |
|---|---|
| Build and run it for the first time | [Getting started](getting-started.md) |
| Learn every screen (Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings), unique IPs, rotation, geo profiles | [User guide](user-guide.md) |
| Send the whole computer through Tor (experimental), understand the protection, get the network back | [Whole-system mode](system-mode.md), [installing the helper](system-mode-install.md), [desktop app](system-mode-desktop.md) |
| See what Cirquora records about your usage (and what never) | [Statistics](statistics.md) |
| Plug the pool into curl, browsers, Python, Node, proxychains, Docker apps | [Using the pool with other software](using-with-other-software.md) |
| Script it | [CLI reference](cli.md), [HTTP API](api.md), [OpenAPI](openapi.yaml) |
| Look up a setting or a profile field | [Configuration reference](configuration.md) |
| Fix a problem | [Troubleshooting](troubleshooting.md) |
| Get quick answers (uniqueness, limits, backends, privacy, updates, whole-system mode) | [FAQ](faq.md) |
| Understand how it works | [Architecture](architecture.md), [design notes](design-notes.md), [system-mode architecture](system-mode-architecture.md) |
| Judge the security | [Security model](security.md), [system-mode threat model](system-mode-threat-model.md), [SECURITY.md](../SECURITY.md) |
| Contribute | [Development guide](development.md), [Building](building.md), [Cross-compilation](cross-compilation.md), [Fuzzing](fuzzing.md), [CONTRIBUTING](../CONTRIBUTING.md) |
| Ship a release | [Release process](release-process.md), [Installing and verification matrix](installing.md), [CI](ci.md), [Updater](updater.md), [Windows build notes](windows-build-notes.md) |
| See what is done and what is left | [Roadmap](roadmap.md) |

## Whole-system mode (experimental)

| Document | Contents |
|---|---|
| [system-mode.md](system-mode.md) | User guide: how it works, enabling, protection, lanes, settings, limits, recovery. Starts with what is and is not verified |
| [system-mode-install.md](system-mode-install.md) | Helper installation on each OS, privileges, boot re-arm, the emergency tool `cirquora-restore` |
| [system-mode-desktop.md](system-mode-desktop.md) | Home screen, tray, notifications, quit rules, helper packaging |
| [system-mode-architecture.md](system-mode-architecture.md) | The orchestrator: state machine, connect order, relay allow-list loop, drift handling, invariants |
| [system-mode-threat-model.md](system-mode-threat-model.md) | Leak catalogue, invariants, honest limits |
| [system-mode-linux.md](system-mode-linux.md) | Linux backend and the Docker leak lab (the only platform verified by running) |
| [system-mode-macos.md](system-mode-macos.md), [system-mode-windows.md](system-mode-windows.md) | macOS (pf, utun) and Windows (WFP, Wintun) backends: compiled and dry-run only; acceptance checklists |
| [relay-allowlist.md](relay-allowlist.md) | Which relays the engine tells the firewall about (Arti exact, C Tor partial) |

## Reference and evidence

| Document | Contents |
|---|---|
| [Arti backend notes](arti-backend-notes.md) | Capabilities, limits, live test results and the unique-exit pool measurements |
| [C Tor backend notes](ctor-backend-notes.md) | Process model, per-endpoint exit selection, limits, live verification |
| [Soak results](soak-results.md) | Real-Tor capacity ramp (10, 25, 50 endpoints) and a 12 to 15 minute mini-soak; bugs found. No 24 h result |
| [Uniqueness](uniqueness.md) | Model and measurements of how well "distinct exit IPs" holds |
| [Performance](performance.md) | Benchmark methodology and mock-backend results (not Tor performance) |
| [Statistics](statistics.md) | Statistics feature description |
| [Linux verification](linux-verification.md) | x86_64 (emulated) build, packages, clean-container installs, Docker image, systemd |
| [macOS verification](macos-verification.md) | DMG, signing, single instance |
| [Windows build notes](windows-build-notes.md) | Windows is cross-compiled only; never run |
| [Accessibility](accessibility.md) | WCAG 2.2 AA checks and open issues of the desktop UI |
| [CSP](csp.md) | Content Security Policy of the desktop UI |
| [Updater](updater.md) | Signed auto-update design; inactive until signing keys are provided |
| [Roadmap](roadmap.md) | What is done, what is not, what is next |
| [Changelog](../CHANGELOG.md) | What changed |

## Terminology

These terms are never interchangeable in Cirquora's code, UI or documents: **proxy endpoint** (a local listener), **Tor client** (the shared engine instance), **circuit** (a path through Tor relays), **stream** (one proxied connection), **exit relay** (the last relay), **exit IP** (what the destination sees; an observation). See [architecture.md](architecture.md#terminology).

## Translations

English is the source. Translations mirror this tree under `docs/i18n/<code>/` for `zh-CN`, `ru`, `es`, `pt-BR`, `fr`, `de`, `ja`, `ko`; they may lag behind the English text, which wins on any difference. Screenshots in `docs/assets/` are shared.

## Conventions

- Measured facts are labelled with what was measured, where and how; untested platforms say so.
- Screenshots come from the UI's development backend and show sample data unless a caption says otherwise.
- Not an official Tor Project product; "Tor" is a trademark of the Tor Project, Inc.
