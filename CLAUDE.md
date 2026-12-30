# Pécule

Self-hosted household finances for two people: budget, wealth, optional French simulators, optional server for AI agents.

- Read `CONTRIBUTING.md` first: the rules, and where things are.
- `docs/glossary.md`: the only English name of each French term. `docs/security/threat-model.md`: before a change of the login, the forms, the agents or the outgoing requests.
- cargo runs in a container: always `scripts/cargo`, never `cargo`. The tests need `docker compose up -d db`.
- Finish with `scripts/cargo fmt --all`, `scripts/cargo clippy --all-targets -- -D warnings` and `scripts/cargo test`. Never change a test or a file of `tests/golden/` only to make it pass.
- Only invented data, and `pecule.example.com` as the host name.
