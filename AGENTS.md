# AGENTS.md — mulch

Native Rust implementation of the mulch structured-expertise format
(the `ml` CLI, `@os-eco/mulch-cli`). Format-compatibility contract and
product direction live in `README.md`; the contract is pinned by this
repo's own schema tests (ADR-0008). Sister repo of denkhaus/seeds
(this loop was cloned from the seeds pattern).

## Build and test

- `cargo build --workspace` — build
- `cargo nextest run --workspace` — all tests
- `cargo nextest run -p mulch -- <test_name>` — single test
- `cargo fmt --check --all` — format check (the pin lives in
  rust-toolchain.toml; rustup installs the toolchain automatically on
  the first cargo call in-repo)
- `cargo clippy --workspace --all-targets -- -D warnings`
- `just qualitygate` — the loop's touched-crates gate
- Reference `ml` TS source — HISTORICAL (ADR-0008 dissolved parity;
  read it for format questions only, no tool runs it):
  `~/.local/share/mise/installs/npm-os-eco-mulch-cli/0.10.7/
  node_modules/@os-eco/mulch-cli/src` while an install remains

The Rust toolchain is owned by rustup — `rust-toolchain.toml` is the
ONE owner of the pin (rustup installs it automatically on the first
cargo call in-repo);
mise owns just/bun/nushell/ripgrep; this repo's OWN `mulch` binary
(`just install`, crates.io release 0.1.0) is the expertise surface
(ADR-0007/0008). The tracker is the EXTERNAL `seeds` binary (denkhaus/seeds,
installed via its GitHub Releases install script or
`cargo install --locked seeds`) — this repo does not build it.

## Issue tracking (Seeds)

Work is tracked in Seeds (the `seeds` binary, git-native in `.seeds/`),
not GitHub Issues. Seed ids carry the prefix `mulch-`.

- **Session start:** run `seeds prime`.
- **Filers file UNASSIGNED.** Agents that file seeds create them without
  `--assignee` — new seeds land unassigned in the backlog.
- **Claim:** `seeds update <id> --status in_progress`.
- **Close:** this loop closes its own tickets explicitly with a
  mandatory reason referencing the commits — and reads the commit hash
  from `git log` in the same cell, never from memory.
- Supported read path: `seeds show <id> --format json`. Never parse
  `.seeds/issues.jsonl` by hand.
- **Never parse raw tracker files; never invent seeds flags.**

## Expertise (Mulch)

- **Self-hosting (ADR-0007/0008): this repo runs on ITS OWN `mulch`
  binary** — pinned to its crates.io release in `.mise.toml`
  (`cargo:mulch`, the strict dogfood: the session's everyday `mulch`
  is the PUBLISHED binary; dev changes surface after the next `v*`
  tag push, which fires `publish.yml`; work-in-progress probing goes
  through `target/debug/mulch`). The retired `ml` CLI has
  no role — parity with it is dissolved, the format contract (ml-
  readable stores, additive changes only) is pinned by our own
  schema tests.
- **Session start:** run `mulch prime`.
- Before finishing a task, record durable insights (`mulch record <domain>
  --type <convention|pattern|failure|decision|reference|guide>
  --description "..."`); skip when nothing surfaced. Upserts by `--name`
  merge outcomes — amend the existing record instead of filing a second
  one for the same lesson.
- **Commit `.mulch/` (and `.seeds/`) together with the change they
  document** — `mulch sync` / `seeds sync` open their own commits, so stage
  the tracker + expertise paths explicitly in the same `git add` /
  `git commit` batch (`seeds sync --status` / `--dry-run` remains the
  pending-change check).

## Version control (plain git)

This is a plain-git checkout. `main` IS the product line AND the branch
local work happens on — there is no separate loop lane. Other agents
take their own branch, one per agent/line.

**Git hooks (lefthook, operator opt-in):** pre-commit runs betterleaks
(secrets over the staged files), lint-nu, and `cargo fmt --check --all`
(toolchain from rust-toolchain.toml); pre-push runs the touched-crates
quality gate over the push's own range (`origin/main` diff base). Hooks
activate once per checkout with `just bootstrap`; a checkout that
skips bootstrap stays ungated. The hooks' tool calls resolve through
mise/rustup, never global binaries.

- Normal git applies: `git add` / `git commit` / `git switch` /
  `git fetch` / `git rebase`. Read-only inspection (`git log`,
  `git show`, `git diff`, `git fetch`) is always fine.
- **Pushing the work:** local commits sit on `main` and go out with
  `git push origin main` — fast-forward only: `git fetch` +
  `git pull --ff-only` first (main keeps required-linear-history, so a
  diverged main is never force-pushed). This loop opens no PRs.
- `git fetch` before reading tracker state when another machine may have
  moved `main` (the tracker view is branch-local), and compare
  `.iterate-state.json` against `origin/main`'s top commit before
  trusting the worktree. WAIT for any background cargo to finish before
  you pull/rebase/switch branches — it rewrites the tree under you.

## Rust style

`.agents/skills/rust-style-guide/SKILL.md` is the binding coding policy for
every Rust diff — read it before writing or reviewing Rust. The workspace
lints in `Cargo.toml` mirror it mechanically.

## Agent skills

### Issue tracker

Issues live in this repo's own Seeds tracker (`.seeds/`, `seeds` CLI, prefix `mulch-`) — not GitHub Issues. See `docs/agents/issue-tracker.md`.

### Triage labels

The five canonical triage labels are used as-is (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `CONTEXT.md` and `docs/adr/` at the repo root; read before exploring, create lazily via `/domain-modeling`. See `docs/agents/domain.md`.

## Iterate loop (LOCAL)

Local development runs in sprints via the local `iterate` skill
(`.agents/skills/iterate/SKILL.md`): grilling-with-docs at decision points,
working mode (git commits + mulch + seeds + quality gates) always on,
code-review after every sprint, improve-codebase-architecture every 3rd
sprint, self-reflection evolving the skill at sprint close/session end.
Sprint counter: `.iterate-state.json`. The loop runs DIRECTLY ON `main`
— no loop-lane branch, no PRs of its own; all commits via `git`, with
`.seeds/` + `.mulch/` staged in the same commit (never `mulch sync`),
pushed to `origin/main` at every sprint close. Local-loop skills live
under `.agents/skills/` (iterate + the repo-local rust-style-guide
copy, the loop's own binding original).
