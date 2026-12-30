# Contributing

Bug reports, corrections, translations and updates of the French tax rules are welcome. For a new feature, open an issue first: Pécule stays small, for one household.

**Only invented data**, in issues, tests and screenshots. Not real data that was altered.

A vulnerability is not an ordinary issue: see [SECURITY.md](SECURITY.md).

## Start

You need Docker with Compose, nothing else. "Work on the code" in [README.md](README.md) has the commands. Always use `scripts/cargo`, never `cargo`: it runs the right version in a container.

Before you send a change, these must pass. The CI runs them too:

```
scripts/cargo fmt --all --check
scripts/cargo clippy --all-targets -- -D warnings
scripts/cargo test
scripts/cargo deny check
```

After a change of an SQL query or of a migration, run `scripts/cargo sqlx migrate run`, then `scripts/cargo sqlx prepare -- --lib`, and commit the `.sqlx/` folder. A published migration is never changed: add a new one.

## Where things are

| Folder | Content |
|---|---|
| `src/domain/` | Calculations: no database, no clock, no network |
| `src/db/` | SQL queries |
| `src/web/` | Pages. `gate.rs` decides who may open what |
| `src/prices/` | Price sources, behind one trait |
| `src/agent/` | Server for AI agents |
| `templates/`, `static/`, `locales/` | Pages, files of the browser, texts |
| `tests/golden/` | Figures calculated by another program, see its README |

## Rules

**Money**
- Amounts, quantities, rates and prices are `Decimal`, never `f32` nor `f64`; `NUMERIC` in PostgreSQL. Round half away from zero, only where the calculation asks for it.
- A calculation is a pure function in `src/domain/`: today's date is a parameter. It comes with a test whose figures you checked by hand or against an official simulator; give the source.
- A value set each year by the law comes from the "Tax parameters" of the database. A rule that seldom changes goes in `src/domain/legal_rules.rs`, with its source.
- A test of `tests/golden/` that fails means that the code is wrong. If the law has changed, say so and add your own test.

**Security**
- Add each route through `RouteSet`, in the group of its module. A login is required unless the route is in `PUBLIC_ROUTES`. The tests walk through all the routes.
- A module that is switched off is refused by the server, not only hidden.
- A change of data is a `POST` with the form token. SQL always has bound parameters.
- No `unsafe`, and no `unwrap()` nor `expect()` on what comes from a user, the network or the database.
- Secrets come from the environment and never appear in a log or an error page.
- No script nor style inside a page: the security policy of the browser blocks them.

**Words**
- Code, comments and documents are in simple English. The texts of the interface are in `locales/en.yml` and `locales/fr.yml`, always in both.
- [docs/glossary.md](docs/glossary.md) gives the only English name of each French term. Add a missing term there first.

**Dependencies**
- Few, and each one with a reason: say in the pull request what it brings and why the existing ones are not enough. Nothing is loaded from another site by the pages.

## Pull requests

- One subject per pull request, small commits, [Conventional Commits](https://www.conventionalcommits.org/): `fix(budget): count the reverse entries of the month`.
- Say how you checked it. For a visual change, look at it on a phone (390 pixels wide) and on a computer, in light and in dark.
- Your contribution is published under the licence of the project, AGPL-3.0-only.
