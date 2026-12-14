# Task runner — thin launchers, logic lives in nushell (scripts/).

default:
    @just --list

# One-time checkout bootstrap (OPERATORS ONLY): trust + install the
# mise toolset (.mise.toml). Both steps are idempotent.
bootstrap:
    mise trust
    mise install

# Build all workspace crates (debug profile).
build:
    cargo build --workspace

# Build and install THIS repo's mulch CLI globally (the self-hosting
# install path, ADR-0007; the crates.io release feeds mise pins).
# cargo's bin dir is on PATH via rustup.
install: build
    cargo install --path crates/mulch --locked --force

# Touched-crates quality gate (the loop's pre-commit gate; optional
# base ref as argument, default HEAD = working-tree diff).
qualitygate:
    nu scripts/qualitygate.nu

# Rotate sprint notes: .iterate-state.json keeps the newest 10 notes,
# older ones move to .iterate-state-archive.jsonl (one JSON record per
# line, oldest first, append-only). The growing notes list cost every
# session start a full-file read.
# Idempotent; the -dry variant previews the split without writing.
rotate-notes:
    nu scripts/rotate-sprint-notes.nu

rotate-notes-dry:
    nu scripts/rotate-sprint-notes.nu --dry-run

# The workspace test count (ledger: compare against .iterate-state.json's
# last_test_count at every closeout).
test-count:
    nu scripts/test-count.nu
