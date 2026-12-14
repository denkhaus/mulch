#!/usr/bin/env nu
# Enforce the project toolchain — the `just bootstrap` gate.
#
# Red (exit 1) on the first unmet requirement; green only when the
# whole stack is live: git repo, declared mise tools, resolved
# binaries, the pinned rust toolchain, the seeds/mulch stores, and the
# installed git hooks. Idempotent — safe to rerun anytime.

# The [tools] keys .mise.toml must declare, mapped to the binary each
# resolves and the flag that prints its version. Nushell/ripgrep ride
# the aqua backend here (the repo's pinned spelling).
const required = {
    "cargo:seeds": {bin: "seeds", version-flag: "--version"}
    "cargo:mulch": {bin: "mulch", version-flag: "--version"}
    "aqua:nushell/nushell": {bin: "nu", version-flag: "--version"}
    "just": {bin: "just", version-flag: "--version"}
    "lefthook": {bin: "lefthook", version-flag: "version"}
    "aqua:betterleaks/betterleaks": {bin: "betterleaks", version-flag: "--version"}
}

# The rust toolchain is rustup-owned (pinned nightly, see AGENTS.md),
# not mise-managed — the gate verifies the pin resolves like a tool.
const rust_pin = "nightly-2026-09-22"

def fail [msg: string] {
    print -e $"(ansi red)bootstrap ✗(ansi reset) ($msg)"
    exit 1
}

def main [] {
    if ((git rev-parse --git-dir | complete).exit_code != 0) {
        fail "not a git repo — run `git init` first"
    }

    if not ('.mise.toml' | path exists) {
        fail ".mise.toml missing — this project declares no enforced toolchain"
    }

    let declared = (open .mise.toml | get tools? | default {})
    let missing = ($required | columns | where {|tool| $tool not-in ($declared | columns) })
    if ($missing | is-not-empty) {
        fail $".mise.toml [tools] missing: ($missing | str join ', ')"
    }

    let install = (mise install | complete)
    if ($install.exit_code != 0) {
        fail $"mise install failed: ($install.stderr | str trim)"
    }

    for tool in ($required | columns) {
        let spec = ($required | get $tool)
        let bin = ($spec | get bin)
        let resolved = (mise which $bin | complete)
        if ($resolved.exit_code != 0) or ($resolved.stdout | is-empty) {
            fail $"($tool) declared but '($bin)' does not resolve — run `mise install` and check the backend name"
        }
        let version = (mise exec -- $bin $spec.version-flag | complete)
        let ok = ($version.exit_code == 0) and ($version.stdout | is-not-empty)
        let ver = if $ok {
            $version.stdout | str trim | lines | first
        } else {
            "unknown"
        }
        print $"(ansi green)✓(ansi reset) ($tool) → ($resolved.stdout | str trim) \(($ver)\)"
    }

    # The rust toolchain: rustup-owned, the gate pins the version the
    # repo's fmt/clippy results depend on.
    let rust = (do { ^rustup run $rust_pin rustc --version } | complete)
    if ($rust.exit_code != 0) {
        fail $"rust toolchain ($rust_pin) does not resolve — rustup toolchain install ($rust_pin) --profile minimal --component clippy,rustfmt"
    }
    print $"(ansi green)✓(ansi reset) rust → ($rust.stdout | str trim)"

    # The tracker and expertise stores are git-native — a fresh clone
    # carries them, but the working stores must exist.
    for store in ['.seeds' '.mulch'] {
        if not ($store | path exists) {
            fail $"($store)/ missing — the tracker/expertise store is part of the stack"
        }
    }
    print $"(ansi green)✓(ansi reset) stores → .seeds/ + .mulch/ present"

    # Hooks: lefthook.yml is inert until installed into .git/hooks.
    let hooks = (lefthook install | complete)
    if ($hooks.exit_code != 0) {
        fail $"lefthook install failed: ($hooks.stderr | str trim)"
    }
    for hook in ['.git/hooks/pre-commit' '.git/hooks/pre-push'] {
        if not ($hook | path exists) {
            fail $"($hook) not installed — `lefthook install` did not write it"
        }
    }
    print $"(ansi green)✓(ansi reset) hooks → pre-commit + pre-push installed: betterleaks, lint-nu, fmt on commit; qualitygate on push"
    print $"(ansi green)bootstrap ✓(ansi reset) toolchain enforced, git hooks installed."
}
