# Contributing

Thank you for helping. Bug reports, corrections of texts and new sources are all welcome.

## Set up

You need Rust 1.97, Node 22 with pnpm 10 and, for the desktop app on Linux, the packages listed in
`.github/workflows/ci.yml`.

```bash
pnpm install
```

```bash
pnpm --dir apps/web build && cargo run -p atlas -- serve
```

For work on the interface, start the server and then `pnpm --dir apps/web dev`. `cargo run -p atlas-lab`
gives you invented data without contacting anybody.

## Before you open a pull request

```bash
cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

```bash
pnpm --dir apps/web check && pnpm --dir apps/web test
```

If you changed the interface of the server, regenerate the types:

```bash
cargo run -p atlas -- openapi > target/openapi.json && pnpm --dir apps/web run types
```

If you changed dependencies: `node scripts/third-party-notices.mjs`.

## What we look for

- **It stays honest.** Measured, calculated and written by a model are told apart. Nothing invented is
  shown without its label. No connection is called a cause.
- **It stays within its limits.** No identification or tracking of people, single vehicles, ships or
  aircraft. See [SECURITY.md](SECURITY.md).
- **Rights follow the data.** Whatever repeats data of a source names it in `derived_from`.
- **Sources are allowed.** Terms, attribution and interval come from the provider's own pages. See
  [docs/CONNECTORS.md](docs/CONNECTORS.md).
- **Texts are short and plain**, in English and German. No raw identifiers in the interface.
- **A test fails without your change.**
- No keys, personal data or private addresses in code, tests or pictures.

By contributing you agree that your work is published under the MIT licence.
