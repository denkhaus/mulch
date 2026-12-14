#!/usr/bin/env nu
# The pre-commit fmt gate: the pin comes from rust-toolchain.toml (its
# one owner) and the call rides `rustup run` so a session-level
# RUSTUP_TOOLCHAIN env can never shadow the file (rustup precedence is
# env > file).

let file = 'rust-toolchain.toml'
if not ($file | path exists) {
    print -e 'fmt-check ✗ rust-toolchain.toml missing — the toolchain pin has no owner'
    exit 1
}
let pin = (open $file | get toolchain.channel)
let res = (do { ^rustup run $pin cargo fmt --check --all } | complete)
if $res.exit_code != 0 {
    print ($res.stdout | str trim -r -c "\n")
    print ($res.stderr | str trim -r -c "\n")
    exit 1
}
print 'fmt-check: clean'
