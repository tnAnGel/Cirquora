## Summary

<!-- What and why. Link the issue. -->

## Type

- [ ] Bug fix
- [ ] Feature
- [ ] Docs / CI / tooling
- [ ] Breaking change

## Checklist

- [ ] `cargo fmt`, `cargo clippy -- -D warnings`, `cargo test` pass
- [ ] Frontend lint, typecheck, tests, build pass (if UI touched)
- [ ] Tests added or updated; no dependency on the public Tor network
- [ ] Docs and `CHANGELOG.md` (Unreleased) updated
- [ ] docs/design-notes.md updated for architectural changes
- [ ] No secrets, user traffic or destinations logged; no telemetry added
- [ ] New dependencies checked against `deny.toml` licenses
- [ ] UI uses design tokens only (screenshots in light and dark if UI changed)
- [ ] Claims about performance, security or platform support are backed by measurements or verification
