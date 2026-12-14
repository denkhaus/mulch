# ADR-0009: mulch is decoupled from the retired external platform

- Status: Accepted
- Date: 2026-12-14
- Deciders: user (direct directive, sprint 58, seed mulch-9aae)
- Related: ADR-0001 (landing flow), ADR-0007/0008 (self-hosting,
  parity dissolved), README (product posture)

## Context

mulch originated on a retired external platform: a develop line ran
here, its workflow assets lived in a dedicated asset tree, pushes went
through a platform-side push gate, and the lib was framed as "the
engine that platform embeds". The self-hosting cutover (ADR-0007) and
the parity dissolution (ADR-0008) removed every functional dependency
on external tooling; what remained was vocabulary, asset trees, gate
plumbing, and product-posture wording tying this repo to a platform it
no longer uses.

User directive 2026-12-14: erase every reference to that platform from
this repository — mulch has nothing to do with it or its push gate.

## Decision

mulch has no relationship to the external platform. Every reference is
removed from the repository:

1. **The platform asset tree is deleted** — workflows, scripts,
   journal, reviews, vendored skills. The repo's loop assets
   are `scripts/`, `.agents/skills/`, and the seeds/mulch stores.
2. **The push gate is retired** — the gate script, its
   lefthook pre-push wiring, and the two-layer push procedure. Push is
   plain `git push origin main`, fast-forward only (the GitHub ruleset
   enforcing linear history stays the only push-time guard).
3. **The run-platform tooling is deleted** — the workflow runner, the
   stage verifier, the workflow-graph/prompt-lint tiers of the quality
   gate, and the workflows-permission doc. The quality gate keeps
   fmt/clippy/nextest over touched crates plus the nushell lint.
4. **The product posture is embedder-neutral**: `crates/mulch` is a
   public, embeddable expertise engine — no named external consumer.
   The lib API stays an integration surface for embedders generally.
5. **History is scrubbed, not falsified in meaning**: closed seeds,
   expertise records, and sprint notes keep their incidents and
   lessons, with platform names and dead paths reworded to
   embedder/loop-neutral phrasing. This record deliberately names no
   platform either — the name should return zero hits anywhere in the
   repository.

## Consequences

- `just qualitygate` is simpler and faster (no loop-asset tiers beyond
  the nushell lint); the runner and verifier recipes are gone.
- The lefthook bootstrap step is gone; checkouts carry no hooks.
- Sprint-note history and closed seeds read platform-neutral; a grep
  for the platform name returns zero hits.
- Future embedding consumers integrate against the lib's public API
  without this repo naming them.
