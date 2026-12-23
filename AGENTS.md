# For coding agents

Read `docs/ARCHITECTURE.md` first. Commands are in `CONTRIBUTING.md` and `docs/TESTING.md`.

## Rules that are easy to break

- Data is fetched through `crates/connector`, models are asked through `crates/ai/src/transport.rs`. Nothing
  else opens network connections; never add an HTTP client to a connector or to `atlas-core`.
- Every function in `atlas-core` that returns data takes a `Viewer`. Passing data on (export, model, MCP)
  goes through `Viewer::passing_to`.
- Whatever repeats data of a source sets `derived_from`, also in the journal.
- `verified` and `computed` are set by the server after a check, never taken from a client or a model.
- Migrations in `crates/storage/src/schema.rs` are appended, never edited.
- Private code never enters the public website: only `#reader` and `#workspaces` switch between the two.
  Texts of private pages belong in `work.en.ts` and `work.de.ts`.
- `apps/web/src/data/schema.d.ts` is generated.
- No `playwright install` in the cloud environment; a browser is there.

## Never

- identify or track people, or anything that leads to them. Aircraft are shown without names (airliners with
  their flight number), held in memory only, without a trail, a search or a way to follow one. Ships and
  vehicles are not shown at all
- store, analyse or publish pictures of cameras, or add one that its authority does not itself publish
- add a source whose terms were not read
- send names, addresses or keys to outside services, or log them
- skip, weaken or delete a failing test to get a green run
- claim in a document what was not run
