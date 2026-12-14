#!/usr/bin/env nu
# Touched-crates quality gate: derives the crates the working tree
# actually changed and gates exactly those. Exit 0 = green. Sections,
# `do { ^cmd } | complete`, first red stops the gate.
#
# Base detection: an optional CLI argument names the diff base (a commit
# or ref); the default is HEAD — uncommitted working-tree changes are
# the touched-set of a draft, which matches the loop's usage (gate
# before every commit round). Untracked files join the diff (a
# brand-new test file never appears in `git diff --name-only`).
#
# Flaky-test policy: nextest retries each failing test once. A known
# timeout-under-load class gets its second chance; deterministic
# failures still fail the gate.
const NEXTEST_RETRIES = 1

def touched-crates [base: string] {
    # Fail loud on an unresolvable base (the pre-push gate passes
    # origin/main): a missing ref would make `git diff` fail
    # mid-pipeline, nu swallows the failure, and the gate would exit
    # green having checked nothing.
    let verify = (git rev-parse --verify $base | complete)
    if ($verify.exit_code != 0) {
        print $"gate FAIL: diff base ($base) does not resolve — \(git fetch origin first\)"
        exit 1
    }
    let paths = ((git diff --name-only $base | lines | compact) | append (git ls-files --others --exclude-standard | lines | compact) | uniq)
    let crate_paths = ($paths | where {|p| ($p | str starts-with 'crates/') })
    # `parse` yields a table PER input string, so `each` would nest the
    # result (list<list<record>>) — flatten first.
    # crates/<name>/** is this repo's layout.
    let crates = ($crate_paths
        | each {|p| $p | parse --regex '^crates/(?P<crate>[^/]+)/' }
        | flatten
        | get -o crate
        | uniq
        | compact)
    # Loud failure: an all-Rust diff that derives no crate used to fall
    # through to "no crates touched" and exit green.
    let rs_touched = ($paths | where {|p| $p | str ends-with '.rs' } | is-not-empty)
    if $rs_touched and ($crates | is-empty) {
        print "gate FAIL: diff touches *.rs files but no workspace crate could be derived (expected crates/<name>/... paths)"
        exit 1
    }
    if ($crate_paths | is-empty) {
        return []
    }
    let root_touched = ($paths | where {|p|
        ($p in ['Cargo.toml' 'Cargo.lock' 'rust-toolchain.toml'])
    } | is-not-empty)
    if $root_touched {
        print "root manifest/lock changed -> workspace compile check PLUS touched-crate gates"
        # Additive: the sentinel triggers check-workspace-compiles
        # IN ADDITION to the per-crate clippy/tests (a diff carrying a
        # root manifest AND new .rs files must never skip clippy).
        return ($crates | append "__workspace__")
    }
    $crates
}

# The rust toolchain is rustup-owned: rust-toolchain.toml is the ONE
# owner of the pin, and every cargo call here rides `rustup run $pin`
# (parsed from the file) so a session-level RUSTUP_TOOLCHAIN env can
# never shadow the pin — rustup precedence is env > file.

# The pin, parsed from its one owner; fails loud when absent.
def toolchain-pin [] {
    let file = 'rust-toolchain.toml'
    if not ($file | path exists) {
        print 'gate FAIL: rust-toolchain.toml missing — the toolchain pin has no owner'
        exit 1
    }
    open $file | get toolchain.channel
}

def check-fmt [pin: string] {
    print "== cargo fmt --check --all =="
    let res = (do { ^rustup run $pin cargo fmt --check --all } | complete)
    if $res.exit_code != 0 {
        print ($res.stdout | str trim -r -c "\n")
        print ($res.stderr | str trim -r -c "\n")
        return false
    }
    print "format clean"
    true
}

# Loop-asset tier: deterministic machine verification of the loop's own
# .nu scripts (parse check of every repo script plus the
# interpolated-regex scan that parse checks cannot see). Runs in BOTH
# main paths — crates touched or not — so a scripts-only diff is no
# no-op gate.
def check-loop-assets [] {
    print '== checking loop-asset scripts =='
    let lint = (do { ^nu scripts/lint-nu.nu } | complete)
    print $lint.stdout
    if ($lint.exit_code != 0) {
        print $lint.stderr
        return false
    }
    print "loop-asset scripts green"
    true
}

def check-clippy [pin: string, crates: list<string>] {
    if ($crates | is-empty) { return true }
    # '-p' and the crate name MUST be separate argv elements: a single
    # "-p crate" string gets word-split by nu's external spread, handing
    # cargo a package name with a leading space.
    let pkgs = ($crates | each {|c| ['-p' $c] } | flatten)
    print $"== cargo clippy ($crates | str join ', ') -D warnings =="
    let res = (do { ^rustup run $pin cargo clippy ...$pkgs --all-targets -- -D warnings } | complete)
    if $res.exit_code != 0 {
        print ($res.stdout | str trim -r -c "\n" | lines | last 30)
        print ($res.stderr | str trim -r -c "\n")
        return false
    }
    print "clippy clean"
    true
}

def check-tests [pin: string, crates: list<string>] {
    if ($crates | is-empty) { return true }
    let pkgs = ($crates | each {|c| ['-p' $c] } | flatten)
    print $"== cargo nextest ($crates | str join ', ') — retries ($NEXTEST_RETRIES) =="
    let res = (do { ^rustup run $pin cargo nextest run ...$pkgs --no-fail-fast --retries $NEXTEST_RETRIES } | complete)
    if $res.exit_code != 0 {
        print ($res.stdout | str trim -r -c "\n" | lines | where {|l| ($l | str contains 'FAIL') or ($l | str contains 'Summary')} | last 20)
        print ($res.stderr | str trim -r -c "\n")
        return false
    }
    print "tests green"
    true
}

# Workspace-wide fallback when root manifests changed: a compile check only
# (clippy+tests on the whole workspace would blow the gate budget).
def check-workspace-compiles [pin: string] {
    print '== cargo check --workspace — root manifest changed =='
    let res = (do { ^rustup run $pin cargo check --workspace } | complete)
    if $res.exit_code != 0 {
        print ($res.stderr | str trim -r -c "\n" | lines | last 30)
        return false
    }
    print "workspace compiles"
    true
}

def main [base: string = "HEAD"] {
    let pin = (toolchain-pin)
    let crates = (touched-crates $base)
    if ($crates | is-empty) {
        print "no crates touched"
        let green = ((check-loop-assets) and (check-fmt $pin))
        if $green { print "GATE GREEN"; exit 0 }
        print "GATE RED"
        exit 1
    }
    # The workspace sentinel rides WITH the real crates: the compile
    # check runs when present, clippy/tests always run on every crate
    # the diff names.
    let workspace = ($crates | any {|c| $c == '__workspace__' })
    let real = ($crates | where {|c| $c != '__workspace__' })
    mut green = ((check-loop-assets) and (check-fmt $pin))
    if $workspace {
        $green = ($green and (check-workspace-compiles $pin))
    }
    if ($real | is-not-empty) {
        print $"touched crates: ($real | str join ', ')"
        $green = ($green and (check-clippy $pin $real) and (check-tests $pin $real))
    }
    if $green {
        print "GATE GREEN"
        exit 0
    }
    print "GATE RED"
    exit 1
}
