#!/usr/bin/env nu
# lint-nu: side-effect-free lint for every nushell script the repo ships
# (scripts/ incl. subdirectories). Wired into pre-commit (lefthook.yml),
# the qualitygate's loop-asset tier, and `just lint`.
#
# Provenance: layers 1-2 were born in this repo (the interpolated-regex
# class: scripts/verify.nu, run 01M2GVW7GGGB's implementer); the
# project-bootstrap standard (v1) adopted them and contributed layers
# 3-7. This file IS the standard lint now — upstream drift lands here
# first.
#
# Layers (each born from a real incident):
#   1. parse — `nu --ide-check` reports Error-severity diagnostics
#      (unbalanced delimiters, bad syntax, output-type mismatches like a
#      `: nothing -> nothing` helper calling `error make`). Parse-only by
#      design: a bare `source <file>` would auto-invoke `def main`.
#   2. interpolated-regex scan — an interpolated string (`$'...'`/`$"..."`)
#      evaluates EVERY `(...)` as a subexpression, so a regex group like
#      `(?P<sha>...)` parses clean and dies at RUNTIME with
#      `Command ?P<sha>... not found`. `nu --ide-check` and `nu-check`
#      both miss this class — the scan is the only reliable detector.
#   3. bare-paren scan — literal prose parens inside interpolated strings
#      parse as subexpressions or list syntax and explode at runtime;
#      escaped \(...\) is the correct idiom.
#   4. NUL-byte check — a literal NUL makes git treat the file as binary:
#      no diff, no review, silent grep degradation.
#   5. deprecated-command check — nu's parser deprecation warnings for
#      renamed commands; maintained ban list with replacements.
#   6. built-in-error-swallowing check — `complete` captures stdout/
#      stderr/exit_code of EXTERNAL commands only; a built-in piped into
#      it (`http get URL | complete`) still raises its hard shell error
#      (nu::shell::io::connection_refused et al.) past complete and
#      aborts the whole script. Fix: try/catch around the built-in.
#      Born from run_tests.nu: the readiness poll crashed on the first
#      iteration exactly this way.
#   7. nushell-background-job check — `&` on a `nu -c` invocation whose
#      child `exec`s into a long-running process (a server) blocks the
#      parent script FOREVER: nushell's job tracking waits on the exec'd
#      child despite `&`; even without exec, nu waits for background
#      jobs at script exit. Fix: `sh -c 'nohup BIN ARGS >> LOG 2>&1 &'`
#      — sh exits right after backgrounding, the child reparents to
#      init. Born from test_instance.nu: the forgejo server spawn hung
#      the whole test suite before go test ever ran, and it looked like
#      'slow tests' for two days.
#
# Every finding names its fix. When a new incident class shows up, add a
# layer or a ban-list entry — never weaken one to make a script pass.

def script-paths [] {
    (glob scripts/*.nu)
    | append (glob scripts/**/*.nu)
    | uniq
    | sort
}

def parse-check [file: string] {
    # --ide-check exits 0 even on parse errors: diagnostics are JSON lines
    # on stdout; an Error-severity line is the failure signal. A non-zero
    # exit with NO diagnostics means nu itself did not run the check
    # (unknown flag, broken install) — that is a failure, never a pass.
    let res = (do { ^nu --ide-check 10 $file } | complete)
    let errors = ($res.stdout | lines | where {|l| $l | str contains '"severity":"Error"' })
    if ($errors | is-not-empty) {
        print $"parse FAILED: ($file)"
        print ($errors | last 5)
        false
    } else if $res.exit_code != 0 {
        print $"parse FAILED: ($file) — nu --ide-check exited ($res.exit_code) without diagnostics: ($res.stderr | str trim)"
        false
    } else {
        true
    }
}

def interpolated-regex-check [file: string] {
    # A `$'`/`$"` string containing a regex group opener `(?P<`, `(?<`, or
    # `(?:` is always the subexpression bug — plain strings or
    # concatenation are the fix. Comment lines are skipped: prose about
    # the pattern (this file's own docblock) is not an occurrence.
    let text = (open --raw $file)
    let hits = ($text | lines | enumerate | where {|it|
        ($it.item | str trim | str starts-with '#') == false and (
            # Backtick raw string: regex quotes and backslashes stay literal.
            $it.item | parse --regex `\$['"][^'"\n]*\(\?(?:P<|<|:)` | is-not-empty
        )
    })
    if ($hits | is-not-empty) {
        for h in $hits {
            print $"interpolated-regex FAILED: ($file):($h.index + 1) — regex group inside an interpolated string"
            print $"  ($h.item | str trim)"
        }
        false
    } else {
        true
    }
}

# Bare-paren-text check: inside an interpolated string ($'...' / $"...")
# EVERY (...) is a subexpression — literal prose parens like
# `(ADR-0042, see above)` PARSE as list syntax or a command call and
# explode at RUNTIME with 'Command ... not found'. `nu --ide-check`
# cannot catch this class.

def interpolated-spans [line: string] {
    # Quote-aware LAZY spans: each interpolated string ends at its own
    # unescaped closing quote, so strings carrying embedded quotes
    # (`str join ', '`) do not truncate the span before a prose paren.
    # The dollar is spelled as a class ([$]) so this line never carries
    # the literal $-quote sequence the interpolated-regex scan keys on —
    # self-scan hygiene.
    $line | parse --regex `(?P<s>[$]"(?:[^"]|\\")*?"|[$]'(?:[^']|\\')*?')` | get s
}

def strip-quoted [s: string] {
    # Quoted segments are DATA, never syntax — but ONLY the other quote
    # kind: the span carries its own delimiter pair, and stripping that
    # collapses the whole span to `$Q` (every group vanishes and the lint
    # stands green over the crash class). In a $" span the embedded data
    # quotes are single; in a $' span double.
    if ($s | str starts-with '$"') {
        $s | str replace -ar `'[^']*?'` 'Q'
    } else {
        $s | str replace -ar `"[^"]*?"` 'Q'
    }
}

def paren-comma-bare [line: string] {
    # Examine ONLY the interpolated-string spans: record literals on the
    # same line carry legitimate commas in braces, and `str join ', '`
    # carries its comma inside quotes inside a legitimate subexpression —
    # neither is bare text-paren list syntax. Escaped parens \(...\) are
    # the CORRECT literal-paren idiom — neutralize them first.
    let spans = (interpolated-spans $line)
    if ($spans | is-empty) { false } else {
        ($spans | any {|s| (strip-quoted $s | str replace -ar `\\[()]` 'X' | parse --regex `\([^()]*,[^()]*\)` | is-not-empty) })
    }
}

# Prose-paren check: a paren group of THREE OR MORE bare tokens with NO
# expression sigil ($ " ' | ^ = anywhere inside) is prose, not an
# interpolation — it dies at runtime with 'Command <first word> not found'.
# Two bare tokens stay legal (`(date now)`, `(path self)` — real no-arg
# calls); a sigil anywhere marks a real expression (`(total $n)`,
# `(if $x {...})`). Escaped \( groups are the literal idiom and pass.
#
# HYPHEN ARM: `-` in the sigil class would mask every hyphenated prose
# group (`(one-time)`, `(the fast-path fix)`) because a hyphen inside a
# word reads as the minus operator. A hyphen BETWEEN word characters is
# never an operator: embedded hyphens are neutralized before the sigil
# check, and a no-sigil group carrying a hyphenated word is prose at ANY
# token count.
#
# DEF AWARENESS: a word the file DEFINES as a command (def/alias/extern)
# is a legitimate call, not prose. Commands arriving through `source`/
# `use` imports are not visible to this scan — assign an imported call to
# a variable before interpolating it.
def paren-prose-bare [line: string, defined: list<string>] {
    let spans = (interpolated-spans $line)
    if ($spans | is-empty) { false } else {
        ($spans | any {|s|
            # quoted segments are DATA (the `', '` of a str join) — strip
            # before the group scan so embedded quotes neither hide a
            # later prose paren nor fabricate one inside a legitimate
            # subexpression
            let neutral = (strip-quoted $s | str replace -ar `\\[()]` 'X')
            # two passes OR'd: the FLAT pass sees prose groups with no
            # nesting; the STRIPPED pass reduces inner complete groups to
            # a marker first so a nested shape (prose shell around a real
            # interpolation) leaves its outer group testable.
            let flat_groups = ($neutral | parse --regex `\(([^()]*)\)`)
            let stripped = ($neutral | str replace -ar `\([^()]*\)` 'X')
            let outer_groups = ($stripped | parse --regex `\(([^()]*)\)`)
            let groups = ($flat_groups | append $outer_groups)
            ($groups | any {|g|
                let inner = $g.capture0
                # embedded hyphens (word-hyphen-word) are not the minus
                # operator — neutralize them for the sigil check so only a
                # STANDALONE minus counts as an arithmetic sigil. Dot is the
                # neutral filler: it is not in the sigil class.
                let no_embedded = ($inner | str replace -ar `([a-zA-Z0-9])\-([a-zA-Z0-9])` '${1}.${2}')
                # hyphenated words NOT defined as commands in this file are
                # prose at any token count; a standalone minus (spaces
                # around it) never matches the word-hyphen-word shape
                let hyphens = ($inner | parse --regex `([a-zA-Z0-9]+-[a-zA-Z0-9]+)` | get capture0 | uniq)
                let prose_hyphen = ($hyphens | any {|w| $w not-in $defined })
                # an expression carries a sigil or an operator anywhere;
                # prose shells carry none. The X marker from stripping is
                # NOT in the class — it must not exempt the shell.
                let no_sigil = (($no_embedded | parse --regex "[$\"'|^=+*/%<>!-]" | is-not-empty) == false)
                # a group whose head names a file-defined command is a CALL
                # with arguments, whatever the token count. The name must be
                # followed by a boundary (space or end), else sort-key-ish
                # would inherit sort-key's def.
                let starts_defined = ($defined | any {|d|
                    ($d != '') and (($inner == $d) or ($inner | str starts-with $"($d) "))
                })
                ($no_sigil and (not $starts_defined) and (
                    $prose_hyphen or (
                        # three or more whitespace-separated bare tokens
                        ($inner | split row ' ' | where {|t| ($t | str trim) != ''} | length) >= 3
                    )
                ))
            })
        })
    }
}

def bare-paren-check [file: string] {
    let text = (open --raw $file)
    # command names the file itself defines (def/alias/extern, flags and
    # quoted forms tolerated) — the def-awareness list of paren-prose-bare
    let defined = (
        $text | lines
        | where {|l| ($l | str trim) =~ `^(def|alias|extern)\b` }
        | each {|l| $l | parse --regex `^\s*(?:def|alias|extern)(?:\s+--\w+)*\s+"?([a-zA-Z0-9][a-zA-Z0-9-]*)"?` | get -o capture0 | default [] }
        | flatten
    )
    let hits = ($text | lines | enumerate | where {|it|
        (($it.item | str trim | str starts-with '#') == false) and (($it.item | str contains '$"') and ((paren-comma-bare $it.item) or (paren-prose-bare $it.item $defined)))
    })
    if ($hits | is-not-empty) {
        for h in $hits {
            print $"bare-paren FAILED: ($file):($h.index + 1) — paren group inside an interpolated string is text, not an expression; escape the parens or build by concatenation"
            print $"  ($h.item | str trim)"
        }
        false
    } else {
        true
    }
}

# NUL-byte check: a literal NUL in a script makes git treat the file as
# BINARY — no diff, no review, and grep prints 'binary file matches'
# instead of lines. The fix is an escape sequence (`"\u{0}"` in the
# source), never the raw byte.
def nul-byte-check [file: string] {
    # bytes index-of is the only reliable reader: `each` over a binary
    # yields binary chunks and `into int` refuses more than 8 bytes, so a
    # byte-wise loop cannot see the NUL at all.
    let bytes = (open --raw $file | into binary)
    let at = ($bytes | bytes index-of 0x[00])
    if ($at >= 0) {
        print $"nul-byte FAILED: ($file) contains a NUL byte at offset ($at) — write it as an escape sequence, never literally"
        false
    } else {
        true
    }
}

# Deprecated-command check: nu prints a parser deprecation warning for
# renamed commands such as `str downcase`; `nu --ide-check` and `nu-check`
# do not report deprecations, so this is a maintained ban list — every
# entry names its replacement.
const DEPRECATED_COMMANDS = [
    {bad: 'str downcase', good: 'str lowercase'}
    {bad: 'str upcase', good: 'str uppercase'}
]

def deprecated-command-check [file: string] {
    let text = (open --raw $file)
    mut green = true
    for entry in $DEPRECATED_COMMANDS {
        # Match command USE, not the quoted literals of this file's own
        # ban list: preceded by line start or whitespace, followed by
        # whitespace, `)` or `,`. Comment lines skipped.
        let hits = ($text | lines | enumerate | where {|it|
            (($it.item | str trim | str starts-with '#') == false) and ($it.item | parse --regex ('(?:^|\s)' + $entry.bad + '(?:\s|[),])') | is-not-empty)
        })
        if ($hits | is-not-empty) {
            let bad = $entry.bad
            let good = $entry.good
            for h in $hits {
                print $"deprecated FAILED: ($file):($h.index + 1) — '($bad)' is deprecated, use '($good)'"
            }
            $green = false
        }
    }
    $green
}

# Built-in-error-swallowing check: `complete` captures stdout/stderr and
# the exit code of EXTERNAL commands only. A nushell BUILT-IN piped into
# it (`http get URL | complete`) still raises its hard shell error
# (nu::shell::io::connection_refused et al.) straight past complete and
# aborts the whole script — the graceful failure the author intended
# never happens. The fix is try/catch around the built-in
# (`try { http get URL } catch { '' }`), treating failure as the
# not-ready/degraded case. Pattern pieces are split across variables:
# self-scan hygiene — this file must not match its own rule.
def builtin-complete-check [file: string] {
    let text = (open --raw $file)
    let left = ('http ' + 'get')
    let right = ('| ' + 'complete')
    let hits = ($text | lines | enumerate | where {|it|
        (($it.item | str trim | str starts-with '#') == false) and (
            ($it.item | str contains $left) and ($it.item | str contains $right)
        )
    })
    if ($hits | is-not-empty) {
        for h in $hits {
            print $"builtin-complete FAILED: ($file):($h.index + 1) — a built-in piped into complete still raises its hard shell error and aborts the script; wrap it in try/catch instead"
            print $"  ($h.item | str trim)"
        }
        false
    } else {
        true
    }
}

# Nushell-background-job check: `&` on a `nu -c` invocation backgrounds
# the child under nushell's job tracking — when that child `exec`s into
# a long-running process (a server) the parent script blocks FOREVER at
# the spawn line; even a short child keeps nu waiting at script exit.
# The fix for daemons is `sh -c 'nohup BIN ARGS >> LOG 2>&1 &'`: sh
# exits right after backgrounding, the server reparents to init, and
# nushell job control never sees it. Pattern pieces are split across
# variables: self-scan hygiene.
def nu-background-check [file: string] {
    let text = (open --raw $file)
    let nu_c = ('nu ' + '-c')
    let bg = ('&')
    let hits = ($text | lines | enumerate | where {|it|
        (($it.item | str trim | str starts-with '#') == false) and (
            ($it.item | str contains $nu_c) and ($it.item | str trim | str ends-with $bg)
        )
    })
    if ($hits | is-not-empty) {
        for h in $hits {
            print $"nu-background FAILED: ($file):($h.index + 1) — a backgrounded nu -c child blocks the script under nushell job tracking, forever if it execs into a server; spawn daemons via sh -c 'nohup ... &' instead"
            print $"  ($h.item | str trim)"
        }
        false
    } else {
        true
    }
}

def main [] {
    let scripts = (script-paths)
    if ($scripts | is-empty) {
        print 'lint-nu: no scripts found — scope broken'
        exit 2
    }
    print $"lint-nu: ($scripts | length) scripts"
    mut green = true
    for s in $scripts {
        if not (parse-check $s) { $green = false }
        if not (interpolated-regex-check $s) { $green = false }
        if not (bare-paren-check $s) { $green = false }
        if not (nul-byte-check $s) { $green = false }
        if not (deprecated-command-check $s) { $green = false }
        if not (builtin-complete-check $s) { $green = false }
        if not (nu-background-check $s) { $green = false }
    }
    if $green {
        print 'lint-nu: green'
    } else {
        print 'lint-nu: FAILED'
        exit 1
    }
}
