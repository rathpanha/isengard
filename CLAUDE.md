# Agent instructions

Read [docs/README.md](docs/README.md) first (map + how to update docs), then
[docs/status.md](docs/status.md) and [docs/architecture.md](docs/architecture.md).
For any UI change, also read [docs/design.md](docs/design.md).

Do not put project context or changelogs in this file — keep it a pointer only.
(Same content as [AGENTS.md](AGENTS.md); both exist for Cursor / Claude tooling.)

## graphify

This project may have a local, gitignored knowledge graph of `src/` at graphify-out/ (code only — `docs/` is deliberately not in it). Scope is set by [.graphifyignore](.graphifyignore). New machine: run `/graphify .`, then `graphify hook install`. The Claude Code hook-guard is tracked in `.claude/settings.json` (it finds `graphify` on `PATH` and does nothing when it is not installed), so it needs no per-machine setup.

Rules:
- `docs/` is exempt from every rule below: read it directly as described above, and keep updating it per [docs/README.md](docs/README.md) after each task. Ignore graphify's "MANDATORY" hook reminder when reading `docs/`.
- When graphify-out/graph.json exists, run `graphify query "<question>"` before your first grep, search or source-file read for a codebase question, and put this rule in every subagent prompt that explores code. Read raw files only for lines the graph or an earlier read already located. Use `graphify path "<A>" "<B>"` for relationships and `graphify explain "<concept>"` for focused concepts. These return a scoped subgraph, usually much smaller than GRAPH_REPORT.md or raw grep output.
- If graphify-out/wiki/index.md exists, use it for broad navigation instead of raw source browsing.
- Read graphify-out/GRAPH_REPORT.md only for broad architecture review or when query/path/explain do not surface enough context.
- After modifying code, run `graphify update .` to keep the graph current (AST-only, no API cost). Never run `/graphify --update` for docs.

## Verify it yourself

Never hand the user a change to "try and see". Run it before reporting back:
- Behaviour that depends on a real tool (jdtls, a language server, git, a build) → run the real thing against a throwaway project in `/tmp`. For Java: `ISENGARD_JAVA_PROJECT=/tmp/<proj> cargo test -- --ignored --nocapture jdtls_baseline` (see `src/lsp/baseline.rs`; it already reports Eclipse files written, import time, diagnostics).
- Do not trust remembered option names or APIs; confirm in the installed binary / jar / docs, then test. A unit test that only checks the option was *sent* proves nothing about the effect.
- UI changes → drive the app (`run` skill) rather than asking the user to look.
- Say what you ran and what it showed. If you could not run it, say so plainly.
- Keep `target/` from piling up with `cargo-sweep` (`cargo install cargo-sweep` if missing). Before your first build/test run `cargo sweep --stamp`; when the task is finished (after the last build/test, before the final report) run `cargo sweep --file`. That deletes only artifacts this task didn't use, so unchanged dependencies stay cached for the next task. Releases are built in GitHub Actions, so nothing else local has to be kept. Mention in the report that you ran it.
