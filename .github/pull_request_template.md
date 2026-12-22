## What changes, and why

## How it was checked

<!-- Commands you ran and what you saw. Say what you could not check. -->

- [ ] `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
- [ ] `pnpm --dir apps/web check`, `pnpm --dir apps/web test`
- [ ] New data sources: licence, attribution and update interval come from the provider's own documentation
- [ ] No keys, personal data or private addresses in code, tests or pictures
