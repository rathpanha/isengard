# Isengard docs

Project hand-off for humans and AI agents. Living truth lives in topic files;
history lives only in the changelog.

| File | What it is |
| --- | --- |
| [status.md](status.md) | What works, known gaps, roadmap |
| [architecture.md](architecture.md) | Stack / process map, bootstrap, `src/` map, how pieces fit, pins |
| [design.md](design.md) | UI rules (block style, Kit-only, patterns) — requirements |
| [credits.md](credits.md) | Third-party projects and people we rely on (recognition) |
| [changelog.md](changelog.md) | Chronological history (newest first) |
| [releases/](releases/) | User-facing GitHub Release notes (e.g. `v0.1.0.md`) |

Root [README.md](../README.md) is the human install / license entry point.

Root [AGENTS.md](../AGENTS.md) and [CLAUDE.md](../CLAUDE.md) are thin stubs that
point here (Cursor / Claude tooling). Human license stance stays in
[CONTRIBUTING.md](../CONTRIBUTING.md).

## Agent protocol

Read this file first, then [status.md](status.md) and
[architecture.md](architecture.md). For any UI change, also read
[design.md](design.md).

Isengard is a cross-platform desktop code editor in Rust on **GPUI Kit**
(`gpui-kit` — formerly "gpui-component", Longbridge, on Zed's GPUI). Use Kit
components only; do not hand-build widgets the library already provides.

### Same commit as every change

1. Update the **living** topic file(s) the change makes stale:
   - Feature / bug / TODO → [status.md](status.md)
   - Structure, conventions, deps, bootstrap → [architecture.md](architecture.md)
   - Visual or interaction rule / approved pattern → [design.md](design.md)
   - New bundled asset, vendored query, or notable direct dependency →
     [credits.md](credits.md) (plus keep the license file next to the asset)
2. Append **one** bullet to [changelog.md](changelog.md) only (newest first).

### Releases

When asked to prepare or apply a release, **always review the root
[README.md](../README.md) too**: compare its "Why Isengard" bullets and install
sections with the release notes since it was last touched
(`git log -1 -- README.md`) and update them for every user-visible feature,
platform or install change. Do this in the release commit, alongside
`Cargo.toml` / `Cargo.lock`, `docs/releases/<tag>.md`, the changelog bullet and
`status.md`. If nothing needs changing, say so in the reply.

### Cargo warnings

Agents must **fix** warnings in the `isengard` package (not mute Cargo).
After any `src/` change, `cargo check` / `build` / `run` and
`cargo clippy --all-targets` must show no `isengard` warnings. Rule:
[`.cursor/rules/cargo-warning-free.mdc`](../.cursor/rules/cargo-warning-free.mdc).
Upstream dep notices (e.g. `block v0.1.6`) are out of scope — leave them
visible ([architecture.md](architecture.md)).

### UI test coverage

Any new or changed user-visible behavior must add/update a case in
[`src/app/ui_tests.rs`](../src/app/ui_tests.rs) in the same change. Rule:
[`.cursor/rules/ui-test-coverage.mdc`](../.cursor/rules/ui-test-coverage.mdc).

### Do not

- Put a Changelog section in status, architecture, or design.
- Duplicate the same changelog entry in two files.
- Append narrative history to status or design — edit current truth in place.
- Leave living docs stale; a stale hand-off is worse than none.
- Leave `isengard` compiler warnings for a follow-up, or hide warnings to
  fake a clean build.
