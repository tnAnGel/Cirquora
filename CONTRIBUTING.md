# Contributing to Cirquora

Thanks for your interest. Cirquora is pre-alpha and verified only on macOS; interfaces change often. Please open an issue before large changes. Reports from Windows and Linux are especially welcome.

## Ground rules

- Keep the terminology precise: proxy endpoint, Tor client, circuit, stream, exit relay, exit IP are different things ([architecture](docs/architecture.md)).
- No performance, security or platform-support claims without measurement or verification. No fake or demo data presented as real results.
- No telemetry. No silent fallback to direct connections. Loopback by default.
- No new dependency without a reason; check its license against `deny.toml`.
- `unsafe` code needs a written justification in the PR.
- Architectural changes should be reflected in [docs/design-notes.md](docs/design-notes.md).

## Development setup

See [docs/building.md](docs/building.md) for prerequisites and [docs/development.md](docs/development.md) for tests, benchmarks, the mock engine and the live scripts.

Before opening a PR, run:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd apps/desktop/ui && npm ci && npm run lint && npm run typecheck && npm test && npm run build
```

Tests must not depend on the public Tor network; use the mock engine. Live-network tests are opt-in and clearly marked.

## Pull requests

- One logical change per PR; link the issue.
- Add or update tests, docs and `CHANGELOG.md` (Unreleased section).
- UI changes use design tokens only ([design notes](docs/design-notes.md#ui-stack-and-design-tokens)); include screenshots in light and dark themes.
- Commit messages: short imperative summary; explain why in the body.

## Licensing of contributions

Cirquora is licensed under the [MIT License](LICENSE). By submitting a contribution you agree that it is released under the same license. A Developer Certificate of Origin sign-off (`git commit -s`) is welcome and may become required.

## Documentation and translations

Documentation lives in `docs/` and is written in English. File names are stable and kebab-case; translations mirror the tree under `docs/i18n/<lang>/` (`zh-CN`, `ru`, `es`, `pt-BR`, `fr`, `de`, `ja`, `ko`). Do not rename or move English files without updating translations and links. Keep claims verifiable: say what was measured and on which platform, and mark the rest as untested. Documented commands, flags, defaults and HTTP examples are run against a real daemon (the mock engine is enough: `cargo build -p cirquora-daemon --features mock-engine,http-api` and `cargo build -p cirquora-cli`, then `cirquora-daemon --engine mock --socket <path>`) before they are merged; `docs/openapi.yaml` must pass `openapi-spec-validator`. Questions that keep coming up belong in [docs/faq.md](docs/faq.md).

## Conduct and security

See [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md). Report vulnerabilities privately as described in [SECURITY.md](SECURITY.md), not in public issues.
