# Releasing

Only a person releases. No workflow publishes anything because of a commit.

- [ ] The name is decided, and nobody else has rights to it
- [ ] CI is green on `main`
- [ ] `docs/acceptance.json` has no FAIL, and every NOT_TESTED is acceptable and named in the release notes
- [ ] The version is the same in `Cargo.toml` and `apps/desktop/src-tauri/Cargo.toml`
- [ ] `CHANGELOG.md` has a section for it
- [ ] `node scripts/third-party-notices.mjs --check` and `cargo deny check` find nothing
- [ ] `cargo test --workspace -- --ignored` with internet access and Ollama
- [ ] A database of the previous version opens, and its approved integrations still run
- [ ] Push the tag `v<version>`; `release.yml` builds packages, checksums and a list of parts as a **draft**
- [ ] Install each package on a real computer: start, map, restart, offline, remove
- [ ] Publish the draft. This also sends the server image of the release to the registry of the repository
      (`image.yml`)
- [ ] If wanted, start `pages.yml` by hand

## Signing

Without certificates Windows and macOS warn before the first start. Windows needs a code-signing certificate,
macOS the Apple Developer Program (99 USD a year) and notarisation. Both belong into the secrets of the
repository, never into a file.

## Going back

Packages: install the older version. The database is upgraded when a newer version opens it, and an older one
refuses it, so restore the backup made before the update: `atlas restore <file>`. Server: put the older image
tag into the compose file, then restore. Website: start `pages.yml` on the older commit.
