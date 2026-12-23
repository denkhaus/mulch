---
name: iterate
description: 'The mulch LOCAL development loop. Drive the project forward in sprints: grilling sessions with docs at decision points, implementation in working mode (git commits, mulch, seeds, quality gates), automatic code-review after every sprint, improve-codebase-architecture after every 3rd sprint, a rust-security review after every 5th sprint, and a self-reflection phase that evolves this skill from session learnings. Runs when the user says "iterate", "weiter", "mach weiter", or asks to advance the project.'
---

# Iterate — the mulch local development loop

One iteration = one **sprint**: a coherent unit of work (milestone step, ticket,
review-fix round). Sprints are counted per project (state file below).

**mulch's own development loop** (user directives 2026-10-03 and
2026-10-06; decoupled from the external platform 2026-12-14,
ADR-0009): mulch is a STANDALONE tool — this loop develops mulch on
its own account, directly on `main`, committing via git and opening
no PRs. After every sprint closeout `main` IS PUSHED to `origin/main`
(fast-forward only) so the work is available on other machines —
pushing is not reviewing. Remember the
crate is an integration surface for embedders: lib API changes are
integration-relevant.

This skill is deliberately THIN. All process knowledge lives cross-referenced
in **Seeds** (issues, decisions, milestones) and **Mulch** (domain expertise,
patterns, failures). This skill only orchestrates and points there.

**Code policy: the rust-style-guide skill** (repo-local copy at
`.agents/skills/rust-style-guide/SKILL.md` — the repo's binding style
policy, per AGENTS.md) governs all Rust code here — planning, writing, testing, and reviewing all load it
(steps 2–4).

## The loop

```
        ┌────────────────────────────────────────────────────────┐
        │ 1. ORIENT      mulch prime + seeds prime + seeds ready      │
        │                (state lives in mulch + seeds)            │
        ▼                                                       │
        │ 2. DECIDE      decision point? -> GRILLING + DOCS       │
        │                (grilling skill; ADRs via domain-modeling)│
        ▼                                                       │
        │ 3. SPRINT      claim seeds ticket -> implement          │
        │                working mode below ALWAYS ON              │
        ▼                                                       │
        │ 4. REVIEW      code-review skill (both axes, always)    │
        │                fix findings -> commit -> close ticket    │
        ▼                                                       │
        │ 5. GATE        sprint count % 3 == 0 ?                  │
        │                -> improve-codebase-architecture          │
        │                   (HTML report served on localhost;     │
        │                    work candidates as a chain)           │
        ▼                                                       │
        │ 6. REFLECT     after EVERY sprint close (short) +        │
        │                session end (full): self-reflection (below)│
        └────────────────────────────────────────────────────────┘
```

## 1. Orient

- `mulch prime` + `seeds prime` (self-hosting, ADR-0007/0008: the repo's own binary)
- Start from a clean tree (`git status`): leftover changes from earlier
  sessions leak into sprint diffs and reviews — commit or discard them on
  their own branch first. Never pull/rebase/switch branches while a
  background cargo runs (the tree is rewritten under you).
- **MAIN-STALENESS CHECK (the sprint-29 "lane staleness" lesson)**: a
  clean `git status` does NOT mean the worktree is current — another
  machine may have moved `origin/main`. `git fetch`, then compare the
  state file's `sprints_completed` against `origin/main`'s top commit
  message BEFORE trusting the tree; when behind: `git pull --ff-only`
  (or `git rebase origin/main` when you already carry local commits),
  never while a background cargo runs and never on a dirty worktree —
  commit or stash first.
- **REFLECTION GATE (hard)**: if the state file has
  `sprints_completed > sprints_reflected`, run the pending reflection
  (step 6) NOW, before `seeds ready`. A forgotten reflection blocks the next
  sprint — reflection is a MUST, never silently deferred.
- **INFRASTRUCTURE ESCALATION (ask EARLY, not after sprints of working
  around it)**: at ORIENT (and again whenever a sprint's value depends on
  it), check whether the work depends on missing external resources —
  registry access, toolchains, binaries, hardware. If something is
  missing or suboptimal, surface the request to the user IMMEDIATELY
  with options; do NOT silently script around it for sprints.
- Run `seeds ready` (it lists assigned tickets too) and pick the
  highest-priority unblocked ticket from the UNASSIGNED ones.
  **Ownership rule**: seeds are worked UNASSIGNED — claiming sets
  `in_progress`, never an assignee (assignment stays the user's
  ownership switch). The user's explicit pick outranks priority order. Several
  ready and the pick is not obvious? Record pick + reason on the CHOSEN
  ticket (`seeds update <id> --append-description "$(cat /tmp/x.txt)"` —
  `seeds update` has `--append-description`/`--set-description`/
  `--replace-in-description`, never `--description`; long text through a
  file, per the quoted-argument rule) so the rationale survives the
  session.
- **Probe before plan (sprint 69, mulch-d9b8's lesson)**: a bug seed's
  diagnosis is a hypothesis — above all one transferred from another
  tracker. Reproduce the EXACT reported invocation with the published
  binary (or `target/debug/mulch`) BEFORE planning the fix shape; a
  non-reproduction usually means the repro differs from the report
  (there: the NUMBER of paths after `--files`), not that the bug needs
  more preconditions. File the corrected diagnosis back into the seed
  (`seeds update <id> --append-description`, text through a file) so
  the next reader starts right.
- No ticket fits the frontier? Create one via a grilling session (step 2) or
  from an out-of-scope finding (working mode).

## 2. Decide — grilling sessions WITH docs

Trigger a grilling round whenever a **load-bearing decision** is open (scope,
architecture direction, milestone content, go/no-go):

- Use the **grilling** skill (rounds, whole frontier, recommended answers).
- **Questions go through the question tool, ALWAYS (user directive
  2026-10-26)**: every grilling question is a structured selection —
  the RECOMMENDED option first (labelled "(Recommended)"), the real
  alternatives as further options, `multiple: true` where several
  choices combine. Free-text question lists in chat are OUT; chat
  carries the context AROUND a question (why it is load-bearing, what
  the frontier is), the question tool carries the question itself.
  Rationale: overview — the user answers decisions in one place with
  one click each, and the recommendation is visible before the
  alternatives.
- Rust design decisions (API shape, errors, async, traits, newtypes) start
  from the **rust-style-guide**: load the relevant guideline pages FIRST —
  policy pages constrain the options a grilling round may weigh. A decision
  that contradicts a guideline must either follow it or amend it explicitly
  in the ADR.
- Documentation is part of the decision, not an afterthought: pair with
  **domain-modeling** (grill-with-docs pattern) — decisions land as ADRs in
  `docs/adr/`, vocabulary in `CONTEXT.md` (create lazily). Amending an ADR
  means amending the DECISION BODY (with date + seed ref), not just the
  consequences list — a stale decision body contradicts shipped code.
- A grilling round that settles a DIRECTION (milestone, architecture shape,
  Grundsatz) gets its ADR in the SAME session — parking it seed-only costs
  the user a prompt.
- Record outcomes: seeds ticket update/close, map/decision update, ADR
  committed via git.

## 3. Sprint — working mode (ALWAYS on, every sprint)

- **THREE SEEDS PER SPRINT (user directive 2026-10-24, renewed and
  extended 2026-10-25)**: a sprint
  claims and closes at least THREE seeds — otherwise we review more
  than we build. At least ONE of the three must be an OLD seed that
  fits the sprint's theme; when no fitting old seed exists, new seeds
  only. Seed SELECTION is autonomous (user directive 2026-10-25): the
  loop picks the bundle from the architecture ordering (ADR line,
  gate candidate chain) — no grilling round over WHICH seeds, only for
  genuinely open load-bearing design decisions inside the work. Plan
  the bundle at ORIENT (pick a main seed plus
  riders: preps, folds, small bugs from the same family); a sprint
  with fewer than three closable seeds is a planning defect, not a
  small sprint. Big waves still count as one seed of the three
  (their riders come from the same family).
- **Comments are ENGLISH ONLY (user directive 2026-10-24)**: code
  comments, doc comments, commit messages, seeds texts, and mulch
  records — every durable artifact. Session conversation may be
  German; what the repo keeps is not.
- **Claim**: `seeds update <id> --status in_progress` — never with
  `--assignee` (assignment stays the user's ownership switch).
- **Code policy while writing**: the rust-style-guide governs every Rust
  edit — load `guidelines.md` and only the pages the task needs (routing
  table in the skill) BEFORE writing code, and NAME the loaded pages in the
  session before the first code edit.
- **Edit-verification guard**: after EVERY insert-with-anchor edit or
  mechanical rewrite (python/sed over multiple sites), grep-read the touched
  region BEFORE the next step — and compose anchors from the file as it
  reads NOW: a `cargo fmt` pass between cells rewraps macro args, so an
  anchor built from what a previous cell WROTE stops matching (hit in
  sprints 5 and 6) — (a) the anchor item's `///` doc block still
  sits flush above its OWN item (insertions love the gap between a doc and
  its fn), (b) comments that travelled with rewritten arguments still
  annotate the argument they explain, (c) consumers of any REPLACED
  explicit error-match still hold under the replacement's empty/default
  return. (d) after DELETING or RENAMING a concept (module, flag, variant,
  error name), grep the WORKSPACE docs — wording survives in files the diff
  never touched. (e) after introducing a NEW CROSS-CUTTING signal or handle,
  grep every COUNTERPART WAIT/CONSUMER of the thing it must reach and wire
  each one — or write down why not.
- **Commit regularly** — after each coherent unit, never large WIP. All
  writes via plain git: `git add <explicit paths>` (never a repo-wide
  `-A`) + `git commit -m "<msg>"`, batching `.seeds/` + `.mulch/` into
  the same commit per AGENTS.md (never `mulch sync`; `seeds sync --status`
  / `--dry-run` is the pending-change check).
  **Long or quoted arguments go through a FILE, never inline**: commit
  with `git commit -F /tmp/msg.txt`, and pass `seeds close --reason` /
  `mulch record --description` / `mulch record --rationale` as
  `"$(cat /tmp/x.txt)"` (one expansion, the content is never
  re-evaluated). An inline double-quoted string runs every backtick it
  contains AS A COMMAND (sprint 25: a commit message lost its quoted
  parts; 2026-10-17 close: backticked words inside a `mulch record
  --rationale` executed a foreign CLI, corrupted both records, and
  fired an UNGATED push; sprint 52: a `mulch record --description` in
  double quotes ran a backticked example as a mailcap command and the
  stored text lost that clause — re-record with the same `--name` to
  repair, since upsert rewrites the record). Single-quoted arguments
  are safe for text without embedded single quotes; prefer the file.
- **Commit-integrity check (sprint 20 lesson)**: a file can be invisible
  at commit time (the but-era `but status` under-reported the dirty
  worktree — records.rs never entered the commit while the message
  claimed it). List the intended files first (`git status --short` plus
  `git diff --name-only`), stage them by explicit path, and after the
  commit verify the real file list with `git show --stat <hash>`. Never
  write counts into a message ("7 sites collapsed") without counting the
  COMMITTED diff — spec reviewers check exactly that claim.
- **Mulch is the domain brain**: `mulch record <domain> --type
  <convention|pattern|failure|decision|reference|guide>` for every learning
  (API dead-ends, format quirks, gate outcomes). Evidence:
  `--evidence-commit`, `--evidence-seeds`.
- **Seeds is the only tracker**: all work, bugs, feature demands, deferred
  findings become seeds tickets. Out-of-scope findings during a sprint ->
  `seeds create` + `label needs-triage` immediately (never silently
  absorbed). Commit messages are NOT trackers: a deliberate behaviour
  deviation discovered mid-sprint gets its seed BEFORE the commit that
  contains it; the commit then links the seed id.
- **Quality gates (before every commit round)**: `timeout 600 just
  qualitygate` — it runs fmt --check (workspace), clippy `-D warnings`
  and nextest (touched crates) nushell-side, where no bash pipe can mask
  a gate result. At sprint end additionally one full-workspace battery:
  `timeout 600 cargo nextest run --workspace`. The raw cargo commands
  stay documented in AGENTS.md (single source of truth for them). No
  coverage percentage gate exists yet — when one lands as a seed, it
  joins this list (nu-agent precedent: >= 80% lines).
- **Hang guard**: run full suites under a TIMEOUT (e.g. `timeout 420 cargo
  nextest ...`) — a hung test must fail fast, not stall the session.
- **PIPE-TRUTH**: a gate piped through `tail`/`grep` returns the PIPE's
  exit code, not the gate's; a trailing `; echo EXIT=$?` resets even a
  pipefail'd script to exit 0. Gate shape that holds: `set -o pipefail; cmd
  2>&1 | tee <log>; rc=${PIPESTATUS[0]}; echo GATE_RC=$rc; exit $rc` —
  never trust a piped or echo-followed gate's exit. (Retro 2026-10-06:
  two masked gate failures in one sprint — hence the `just qualitygate`
  recipe above as the default; this rule binds any manually typed gate,
  e.g. the sprint-end workspace battery.)

## 4. Review — ALWAYS after each sprint

Run the **code-review** skill once per sprint (user directive
2026-10-25, clarified same day: the "code revisor" IS this skill — its
own two-axis standards+spec subagents, NOTHING additional). Fixed
point = the previous sprint's last commit; spec sources = the sprint's
seeds (`seeds show <id>`); standards sources = the rust-style-guide,
AGENTS.md, and the ADRs. Fold both axes' findings, commit, close the
tickets with commit refs. The SPEC axis' standing brief carries the
verity clause: verify the commit messages' claims against the TREE —
every named surface exists (grep), and the test-count delta matches
`just test-count` (sprint 49: both axes caught a commit describing
work a mid-sprint checkout had silently reverted). Where the diff claims REFERENCE behaviour,
hand the spec axis the reference source path so it can verify the site
and ordering of claimed behaviour (the sprint-46 lesson: an error
placed at a different site than the reference's crash point changed
stdout and write ordering — collection-time vs merge-time, mulch-2809). Scope the diff to the
SPRINT's own commits: fixed point = the last commit of the previous sprint
on the `iterate` lane (sprint-close bookkeeping commits land between sprints
and confuse reviewers otherwise). The STANDARDS reviewer treats the
rust-style-guide as the primary documented-standards source — pass its
guideline pages (plus AGENTS.md, CONTEXT.md, ADRs) into the reviewer prompt.

**Probe hygiene for every reviewer subagent**: every command under
`timeout`, NO nohup/background daemons, kill what you spawn, reads are
BOUNDED (`sed -n`/`head`, never an unbounded cat of a large file), a stuck
tool is ABANDONED after one retry — the verdict forms from what is already
read — and SEND THE REPLY as soon as the verdict is formed: a reviewer that
cannot complete SAYS so instead of hanging. Reviewer subagents are READ-ONLY
(no commits, no writes, no pushes): findings come back as the reply, the host
commits.

**Hand reviewers the COMMIT hash**: give them `git log --grep="<seed>"
--format=%h -1` or "the sprint's single doctor/… commit", so the review
starts on the right diff (sprint-20/21 lesson: an id `git show` cannot
resolve cost both reviewers a hunt).

Aggregate both axes, fix findings, commit via git, then close the ticket
with `seeds close --reason` referencing the commits — and READ the hash
from `git log` in the same cell, never from memory (sprint 53: one close
reason carried a placeholder hash and needed a reopen+reclose; close
reasons are immutable after the fact). (This local loop closes its own
tickets explicitly, per AGENTS.md.) Before the fold commit:
grep-verify EVERY claimed fix against the code in the same cell — the
claim-without-land class (an assert-abort mid-batched-python-cell lands the
EARLIER writes and silently kills the later ones) extends to every claimed
write of ANY multi-replace cell, not only folds. **A reviewer's live probe
that shows a byte divergence becomes a BATTERY TEST, not just a fix** —
verify it red before the fix and green after, so the pin has teeth (sprint
42: the spec probe caught an adoption key-order divergence that 22 hook
tests missed; the negative run proved the new test fails without the fix).
**A new seam gets its own DECISION-TABLE test, not only moved-behaviour
batteries**: when a sprint introduces an adapter/newtype, pin every enum
arm and every fallback law at the module level (sprint 43: the parity
suite proved the eight call sites unchanged while `blocked_reason`'s
three arms — engine reason, empty reason, fallback — and the falsy
adoption rows went untested until the review asked; a `#[must_use]`
seam plus private internals stops consumers bypassing it).
**A pin must name the wrong implementation it catches — and be seen red
against it**: an assertion of absence ("no scratch file left", "no panic",
"compiles") passes against the naive implementation too. Before writing a
consolidation claim, COUNT the copies of the mechanism with a grep, and
before trusting a new test, patch the mechanism to the naive form and watch
the test fail (sprint 44: ADR-0004 claimed one atomicity owner while
`rewrite_archive` still held its own temp+rename, and the round-trip test
would have passed against a plain `fs::write`; the hard-link inode witness
was verified red, and the archive copy was folded). Restore the real form
from a SAVED COPY (write the real form to /tmp first, patch, verify red,
write the saved copy back) — never with `git checkout --`: the checkout
reverts every uncommitted sibling in the file, and mid-red-verification
that file holds the very ctor/table under test (sprint 55: output.rs lost
both ctors + tables to a checkout aimed at the naive patch; the
post-checkout grep-verify rule caught it, but the re-apply cost a full
edit round).
**After any mid-sprint `git checkout --`/restore, re-verify the
sprint's surfaces before committing**: a checkout aimed at one file's
botched edit silently reverts every uncommitted sibling — sprint 49
lost a whole seed's work that way and the commit message described
work that was not in the commit (both review axes caught it: the
claimed file untouched, zero new tests). After ANY restore: grep the
sprint's claimed surfaces, run the sprint's new tests, and check the
TEST-COUNT delta against the message; a commit message is the loop's
record and must never outrun the tree.
**Single replacements go through the edit tool; python heredocs are
for counted, multi-file batches (retro 2026-10-25)**: fmt re-wraps
text between edits, and heredoc anchors assert on the OLD shape —
eight dead batches in sprint 49 alone. After any `cargo fmt --all`,
re-read the anchor before the next heredoc.
**A reference-behaviour claim is probed, not remembered**: read the
reference file:line in the same session before writing "the reference
does X" — port code is evidence of what the PORT does, never of the
reference, no matter how old and authoritative the port copy looks
(sprint 45: `stamp_id`'s `content` fallback had lived in the command so
long it read as parity, but the reference `generateRecordId` throws for
unregistered types; the spec review caught the ADR calling it an exact
port — docs corrected, divergence seeded as mulch-2809).
Clean up reviewer children.
A sprint is NOT closed until its SHORT reflection (step 6) ran and
`sprints_reflected` caught up.
**The test-count ledger closes every sprint (retro 2026-10-25)**: run
`just test-count` and compare against `.iterate-state.json`'s
`last_test_count`; on a match or announced growth, record the new
count in the closeout. A DROP without an announced removal, or a
count below what the sprint's commit messages claim, stops the
closeout — both sprint-49 incidents (the checkout that silently
reverted a seed, the rebase ours/theirs loss) were caught by exactly
this comparison.

## 5. Review cadences — code review every sprint, arch gate every 3rd, rust-security every 5th

After EVERY sprint close run the **code-review** skill (both axes —
see step 4); set `last_code_review_at_sprint` in the state file.

After every **3 completed sprints** (sprint count from the state file), run
the **improve-codebase-architecture** skill (repo-local,
`.agents/skills/`): explorer subagent, HTML report served on a localhost URL
(never xdg-open, never a file path — user policy), work the Strong
candidates as a chain (grill the chosen order), fold judgement calls
opportunistically. Candidate filing is TIERED (user directive 2026-10-25):
every STRONG candidate becomes a seed IMMEDIATELY, and the finding
text rides IN the seed description at filing time — the served HTML
report is a rendering, never the storage (two incidents: the @54 E7
lived only in /tmp, the @57 filings were title-only and sprint 58 had
to reconstruct each intent from title + code); WORTH-EXPLORING findings
are the loop's own relevance call — seed them when they connect to an
active theme or an old seed, skip them otherwise; Speculative ones stay
referenced by their existing seed/ADR. Reset nothing — sprints keep counting.

After every **5 completed sprints** (user directive 2026-10-26), run the
**rust-security** skill: a supply-chain + memory-safety pass over the
workspace — `cargo audit` (RUSTSEC advisories) and the cargo-deny
policies if configured, plus a review of every dependency the last
5 sprints ADDED or bumped (`git log --oneline -20 -- '**/Cargo.toml'`
and the lockfile diff for the span). Findings become seeds (filer files
unassigned); the pass itself sets `last_rust_security_review_at_sprint`
in the state file — with `null` as the starting point, the FIRST review
fires at the next multiple of 5 (sprint 55). Clean runs record the
outcome as a mulch decision (`dev-loop`) so the next gate knows the
baseline.

## 6. Reflect — self-evolution of this skill

Reflection is a MUST, on two cadences, enforced by the state file — never
skip it, never silently defer it:

- **SHORT, after every sprint close** (part of closing, same session): scan
  the sprint's learnings, apply surgical skill changes if the LOOP needs
  them, set `sprints_reflected = sprints_completed`.
- **FULL, at session end**: same procedure across the whole session, plus
  updating `last_reflection`.

If you cannot run it now (session dying), leave `sprints_reflected` behind —
the next ORIENT blocks until it runs.

Procedure (driven by Mulch; do not bloat the skill):

1. `mulch search` this session's learnings (patterns/failures with
   `--evidence-commit`s).
2. Ask per finding: does the LOOP need to change (ordering, gates,
   triggers), or is the learning already captured in mulch/seeds (then no
   skill change)?
3. Apply only surgical changes to this file: adjust triggers/gates, fix a
   step that repeatedly caused friction. Everything else stays referenced,
   not inlined.
4. Record the skill change itself in mulch (`mulch record dev-loop --type
   decision`, evidence = the commit touching this skill) so future sessions
   see WHY the loop looks like this.
5. Update the sprint counter and last-reflection pointer in the state file.
6. Push `main` exactly as AGENTS.md specifies it (fast-forward
   only: `git fetch` + `git pull --ff-only`, then `git push origin
   main`) — the sprint's
   closeout commit must reach `origin/main` so the work is available on
   other machines.

This skill is a LOCAL loop asset owned by this loop (user directive
2026-10-03): it evolves through its own reflection procedure.

## Delegation (user directive 2026-10-03, extended 2026-10-11)

Delegate worthwhile, self-contained work to SUBAGENTS instead of doing
everything in the host session: the post-sprint code-review skill (its
own two built-in subagents — one skill invocation, user directive
2026-10-25),
the arch-gate explorer, mechanical workspace-wide sweeps (renames, doc
consistency greps), research (format-contract questions against the
HISTORICAL ml TS source), and
independent implementation chunks. Spawn children in parallel, collect
their replies, fold results in one pass.

**Parallel-chain sprints (user directive 2026-10-11, proven sprint 22;
the GitButler lane machinery behind it retired 2026-10-17):** a
multi-seed sprint's chain links run as SIMULTANEOUS subagents in this
one worktree. Binding protocol: DISJOINT file ownership per child —
shared files (`tests/`, `README.md`, `.seeds/`, `.mulch/`) are
host-folded from child deliveries under `/tmp/sprintNN/<child>/`;
children NEVER touch git (no add/commit/pull/push/`mulch sync`, no branch of
their own): each child writes only its OWNED files, delivers the rest to
its /tmp dir — INCLUDING shared-file changes as PATCH TEXT with quoted
anchors (cli.rs arms, mod wiring, README bullets), so the host applies
and adapts when anchors drift instead of merging conflicts — and the
HOST commits each delivery as it arrives
(`git add <that child's paths> && git commit` — one commit per child,
explicit paths only — see the commit-integrity check); children run NO
workspace fmt/clippy/qualitygate (host gates at integration) and wrap
every long command in `timeout`; compile errors in files a child does
not own are sibling WIP — wait 60-120s, retry (max 2), never fix foreign
files. Host integration: fmt+clippy over the folded tree, battery folds,
ONE final integration commit (verify the file list with `git show --stat
<hash>`). Reviewers stay strictly read-only; children write only their
owned files + /tmp deliverables. Sprint-23 additions: (a) when seeds
share ONE cross-chain constructor, the HOST pre-lands it on `main`
before spawning (children consume the landed API — no child-to-child
dependencies) — but only lib-side constructors (`pub` items are never
dead code): a `pub(crate)` CLI helper is dead until its adopter lands
and fails the pre-land's clippy gate, so it goes in the ADOPTING
child's brief instead (sprint 37: flag_value_failure); (b) delivered battery fixtures must be clippy-clean BY
CONSTRUCTION — `-D warnings` covers tests, children cannot run clippy,
and hand-rolled string building in fixtures cost four gate iterations
(push_str(&format!) -> format_collect -> write! -> writeln!): prefer
`writeln!`/prebuilt strings, and have each child run
`cargo clippy -p mulch --all-targets -- -D warnings` on a SCRATCH
battery copy before delivering. (c) A child can DIE MID-FLIGHT
(subagent quota/429, session abort): its owned files then hold
UNCOMMITTED, UNREVIEWED work — `cargo check` passing means only that
it compiles. Inventory every aborted child before integrating
(`git status`, compile, full nextest), then review its laws against
probes/fixtures (sprint 39: one wrong superseded-id fixture, a bogus
"valid JSON" row, a banner seeded on both twins, a dead rollback
branch). A child that ends "completed" with NO reply and NO delivery
note is the same shape (sprint 52: no note, zero decision tables, and
a call site still calling a fn the child had deleted) — treat a
missing note as an unmet delivery contract and inventory the diff
before continuing. If the quota blocks respawning, the HOST finishes
the delivery and records the deviation in the sprint note. Best practice
(sprint 54): a child with dispatch needs verifies in a FULL WORKSPACE
COPY under /tmp (host WIP + its patch text applied) and runs the
ENTIRE suite there — verification moves into the child and the host's
integration step shrinks to wiring + gate; out-of-repo copies lose the
.mise.toml pins (historical note: reference-gated children once had to
pin PATH around the ml 0.11.0 hazard — ADR-0008 removed that whole
class).

## State file (sprint counter)

**The notes ARE the handoff.** There is no HANDOFF file (removed
2026-10-17, user directive): seeds are the only source of issues, the
state notes carry session state + a trailing `NEXT:` line, mulch
carries knowledge, AGENTS.md + this skill carry the rules. Anything
found in a handoff-shaped file belongs in one of those four.

`.iterate-state.json` in the repo root (committed via git):

```json
{
  "sprints_completed": <int>,
  "sprints_reflected": <int>,
  "last_arch_review_at_sprint": <int|null>,
  "last_reflection": "<date>",
  "last_code_review_at_sprint": <int|null>,
  "last_rust_security_review_at_sprint": <int|null>,
  "sprints": [{"sprint": <int>, "notes": ["…", …]}],
  "last_test_count": <int>
}
```

The state's unit is the SPRINT OBJECT `{"sprint": N, "notes": […]}`
(user directive 2026-10-26, structure ported from the earlier external
line): a sprint can
carry SEVERAL notes (the close note, a gate note, a correction), the
record doubles as its own archive row, and further fields get
introduced per need without touching the rotation script.

Increment `sprints_completed` when a sprint's ticket closes; set
`sprints_reflected = sprints_completed` when its reflection ran. Invariant:
`sprints_reflected >= sprints_completed - 1` after every session step, and
equal after a reflection. ORIENT refuses to start a sprint while
`sprints_reflected < sprints_completed`.

**Review cadences (all tracked by their `last_*_at_sprint` field):**
- **code review** (the code-review skill, both axes) — EVERY sprint
  close; set `last_code_review_at_sprint = sprints_completed`.
- **architecture gate** (improve-codebase-architecture, explorer +
  candidates → seeds) — trigger when `sprints_completed % 3 == 0` and
  `last_arch_review_at_sprint != sprints_completed`; the field moves
  only when the filings land.
- **rust-security review** (the rust-security skill: cargo-audit /
  cargo-deny over the workspace, RUSTSEC advisories, and a supply-chain
  pass over the dependencies the last 5 sprints added or bumped —
  findings become seeds, the outcome a mulch record) — trigger when
  `sprints_completed % 5 == 0` and `last_rust_security_review_at_sprint
  != sprints_completed`; set the field when the review's findings are
  filed/recorded. First due at sprint 55.

**Notes rotate:** the state file keeps the **last 10** SPRINTS; older
ones move to `.iterate-state-archive.jsonl` as JSONL (history stays
git-diffable, ONE `{"sprint": …, "notes": […]}` record per line,
oldest first, the sprint's whole notes array verbatim). Deterministic
and idempotent (dedup by sprint id, archive written before the state):
`nu scripts/rotate-sprint-notes.nu` (just: `just rotate-notes`, `-dry`
to preview). Run it after every sprint close when the state holds more
than 10 sprint objects. The script needs no entry in the reflection
procedure: it changes the file, not the loop.

## Pointers (read, don't duplicate)

- Format contract + product direction: `README.md`; the contract is
  pinned by the repo's own schema tests (ADR-0008)
- Process decisions + milestones: seeds tickets (`seeds show`)
- Domain expertise: `.mulch/expertise/` (`mulch prime`, `mulch search`) — domains:
  rust, tooling, nushell, dev-loop, mulch-compat, testing
- Working-mode details: AGENTS.md, this skill, memories
- Code policy (Rust): `.agents/skills/rust-style-guide/SKILL.md` — binding
  for writing, planning, reviewing, and testing Rust in every step;
  the loop's own binding original (authoritative since the
  2026-12-14 decoupling, ADR-0009)
- Skills used by this loop: grilling, domain-modeling, code-review,
  codebase-design, research, improve-codebase-architecture
  (repo-local, `.agents/skills/`);
  rust-style-guide (repo-local, see above)
