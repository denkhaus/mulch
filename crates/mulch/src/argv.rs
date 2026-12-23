//! The one argv module (mulch-29cf): the parse step, the list-flag
//! table and positional-ambiguity law for the commands with a
//! trailing positional, the comma-list law, and the pre-parse
//! subcommand scan. Everything that reads raw argv lives here.

use std::ffi::OsString;
use std::process::ExitCode;

use clap::error::ErrorKind;
use clap::{CommandFactory as _, FromArgMatches as _};

use crate::cli::{self, Cli, Command};
use crate::output;

/// How a list flag spells several values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListKind {
    /// One value per occurrence, commas inside it (a repeat is a clap
    /// conflict).
    CommaList,
    /// Repeatable, one value per occurrence.
    Repeat,
    /// Repeatable AND comma-separated (prime's `--files`).
    CommaOrRepeat,
}

impl ListKind {
    /// The ambiguity failure's hint for a flag of this kind.
    fn hint(self, long: &str) -> String {
        match self {
            Self::CommaList => format!("a comma list ({long} a,b)"),
            Self::Repeat => format!("repeats ({long} a {long} b)"),
            Self::CommaOrRepeat => {
                format!("a comma list ({long} a,b) or repeated ({long} a {long} b)")
            }
        }
    }
}

/// One list flag of a command: a bare token right behind its value
/// has two readings — another value, or the positional that follows
/// (mulch-fa19, mulch-29cf).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ListFlag {
    /// The clap argument id.
    pub(crate) id:   &'static str,
    /// The long flag as the user spells it.
    pub(crate) long: &'static str,
    /// How this flag spells several values.
    pub(crate) kind: ListKind,
}

impl ListFlag {
    /// How this flag spells several values.
    pub(crate) fn hint(&self) -> String {
        self.kind.hint(self.long)
    }
}

/// The list flags of `record`.
pub(crate) const RECORD_LIST_FLAGS: [ListFlag; 5] = [
    ListFlag {
        id:   "files",
        long: "--files",
        kind: ListKind::CommaList,
    },
    ListFlag {
        id:   "tags",
        long: "--tags",
        kind: ListKind::CommaList,
    },
    ListFlag {
        id:   "relates_to",
        long: "--relates-to",
        kind: ListKind::CommaList,
    },
    ListFlag {
        id:   "supersedes",
        long: "--supersedes",
        kind: ListKind::CommaList,
    },
    ListFlag {
        id:   "dir_anchors",
        long: "--dir-anchor",
        kind: ListKind::Repeat,
    },
];

/// The list flags of `prime`.
pub(crate) const PRIME_LIST_FLAGS: [ListFlag; 1] = [ListFlag {
    id:   "files",
    long: "--files",
    kind: ListKind::CommaOrRepeat,
}];

/// The advice of the unused-positional failure, derived from the one
/// table: every flag takes one value, and the list flags' spellings
/// are named where they are declared.
pub(crate) fn list_flags_advice() -> String {
    let comma = RECORD_LIST_FLAGS
        .iter()
        .find(|flag| flag.kind == ListKind::CommaList)
        .expect("a comma list flag is declared");
    let repeat = RECORD_LIST_FLAGS
        .iter()
        .find(|flag| flag.kind == ListKind::Repeat)
        .expect("a repeatable flag is declared");
    format!(
        "Every flag takes one value; a list flag takes commas ({} a,b) or repeats ({} a {} b).",
        comma.long, repeat.long, repeat.long
    )
}

/// A positional that directly follows the value of a list flag
/// (mulch-fa19, mulch-29cf).
///
/// Which positional the guarded token is: the command names it in the
/// failure sentence and its way out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PositionalRole {
    /// The domain positional.
    Domain,
    /// The content positional.
    Content,
}

impl PositionalRole {
    /// The user-facing role word.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Domain => "domain",
            Self::Content => "content",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AmbiguousPositional {
    /// The list flag whose value the positional follows.
    pub(crate) flag: ListFlag,
    /// Which positional the token is.
    pub(crate) role: PositionalRole,
    /// Which value of the positional (0 for single-valued ones;
    /// `prime`'s `[DOMAINS]...` is a list).
    pub(crate) at:   usize,
}

/// One trailing positional a command guards with the ambiguity law.
struct PositionalRule {
    /// The clap argument id.
    id:   &'static str,
    /// The user-facing role.
    role: PositionalRole,
}

const RECORD_POSITIONALS: [PositionalRule; 2] = [
    PositionalRule {
        id:   "domain",
        role: PositionalRole::Domain,
    },
    PositionalRule {
        id:   "content",
        role: PositionalRole::Content,
    },
];

const PRIME_POSITIONALS: [PositionalRule; 1] = [PositionalRule {
    id:   "domains",
    role: PositionalRole::Domain,
}];

/// The first guarded positional whose index directly follows a list
/// flag's value index (clap's index model counts every switch, flag
/// and value, comma-split values included — mulch-fa19).
fn note_ambiguous(
    sub_matches: Option<&clap::ArgMatches>,
    rules: &[PositionalRule],
    lists: &[ListFlag],
) -> Option<AmbiguousPositional> {
    let sub_matches = sub_matches?;
    for rule in rules {
        let indices: Vec<usize> = sub_matches.indices_of(rule.id)?.collect();
        for (at, index) in indices.into_iter().enumerate() {
            for flag in lists {
                let directly_after = sub_matches
                    .indices_of(flag.id)
                    .is_some_and(|mut values| values.any(|value| value + 1 == index));
                if directly_after {
                    return Some(AmbiguousPositional {
                        flag: *flag,
                        role: rule.role,
                        at,
                    });
                }
            }
        }
    }
    None
}

/// Notes on the parsed args a positional that directly follows the
/// value of a list flag (mulch-fa19, mulch-29cf): `--files a b` reads
/// as two files and as "a file, then the content"; `--files a greeter`
/// as two files or as "a file, then the domain". A `--` marker is the
/// caller's own disambiguation and suspends the rule
/// ([`has_positional_marker`]).
pub(crate) fn annotate(cli: &mut Cli, matches: &clap::ArgMatches, explicit_marker: bool) {
    if explicit_marker {
        return;
    }
    match cli.command.as_mut() {
        Some(Command::Record(args)) => {
            args.ambiguous_positional = note_ambiguous(
                matches.subcommand_matches("record"),
                &RECORD_POSITIONALS,
                &RECORD_LIST_FLAGS,
            );
        }
        Some(Command::Prime(args)) => {
            args.ambiguous_positional = note_ambiguous(
                matches.subcommand_matches("prime"),
                &PRIME_POSITIONALS,
                &PRIME_LIST_FLAGS,
            );
        }
        _ => {}
    }
}

/// The comma-list law of every list flag's value (`record --files`,
/// `--tags`, `prime --files`, `audit --ignore-domains`, `--records`,
/// `edit --files`, ...): items split on commas, trimmed, empty items
/// dropped — `""` and comma-only values yield an EMPTY list. An empty
/// item is never a path, a tag, or an ID.
pub(crate) fn comma_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|item| item.trim().to_string())
        .filter(|item| !item.is_empty())
        .collect()
}

/// Whether argv carries the `--` marker: everything after it is a
/// positional by the caller's intent.
pub(crate) fn has_positional_marker<I>(tokens: I) -> bool
where
    I: IntoIterator<Item = OsString>,
{
    tokens.into_iter().any(|token| token == "--")
}

/// Global flags that take a separate value token. The reference's
/// only value-taking global today is `--format <format>`
/// (cli.ts:130); `--format=x` carries its value inline and needs no
/// skip.
const VALUE_TAKING_GLOBALS: [&str; 1] = ["format"];

/// The first non-flag argv token (the subcommand position). Boolean
/// globals skip as-is; a [`VALUE_TAKING_GLOBALS`] long flag without
/// `=` also swallows its value token, so `--format compact record`
/// still resolves to `record`. `args_os` + lossy conversion: a
/// non-UTF-8 argv must fall through to clap's parse error, not
/// panic in the pre-parse scan.
pub(crate) fn invoked_subcommand(argv: &[OsString]) -> Option<String> {
    subcommand_from_argv(argv.iter().skip(1).cloned())
}

/// The scan law over an arbitrary token stream: skip flag tokens
/// (any token starting with `-`); a bare long flag naming a
/// value-taking global skips the next token too; the first
/// non-flag token is the subcommand.
fn subcommand_from_argv<I>(tokens: I) -> Option<String>
where
    I: Iterator<Item = OsString>,
{
    let mut tokens = tokens.peekable();
    while let Some(token) = tokens.next() {
        let token = token.to_string_lossy();
        let Some(long) = token.strip_prefix("--") else {
            if token.starts_with('-') {
                continue;
            }
            return Some(token.into_owned());
        };
        if long.contains('=') {
            continue;
        }
        if VALUE_TAKING_GLOBALS.contains(&long) {
            tokens.next();
        }
    }
    None
}

/// The one parse step (mulch-29cf): read argv ONCE, augment the tree
/// from the store's registry, parse, derive the args structs, carry
/// in the dynamic flags and annotate the ambiguity rule. The custom
/// types block fails the global surface here (a broken custom_types
/// config fails before parsing, mulch-d524).
///
/// # Errors
///
/// Returns the exit code of a rendered parse or config failure.
pub(crate) fn parse() -> Result<Cli, ExitCode> {
    let argv: Vec<OsString> = std::env::args_os().collect();
    let mut command = Cli::command();
    let dynamic = match cli::augment(&mut command, &argv) {
        Ok(dynamic) => dynamic,
        Err(failure) => {
            let json = argv.iter().any(|token| token == "--json");
            output::render_failure(&failure, json);
            return Err(ExitCode::from(failure.code));
        }
    };
    let matches = match command.try_get_matches_from(argv.clone()) {
        Ok(matches) => matches,
        Err(error) => return Err(render_parse_failure(&error)),
    };
    let mut cli = match Cli::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(error) => return Err(render_parse_failure(&error)),
    };
    cli::inject_dynamic(&mut cli, &matches, &dynamic);
    annotate(
        &mut cli,
        &matches,
        has_positional_marker(argv.into_iter().skip(1)),
    );
    Ok(cli)
}

/// Maps clap parse failures onto the reference's exit-1 contract:
/// no arguments print the help to STDERR, unknown commands print the
/// two-line unknown hint; `--help` keeps clap's stdout/exit-0 shape.
fn render_parse_failure(error: &clap::Error) -> ExitCode {
    match error.kind() {
        ErrorKind::DisplayHelp => {
            #[allow(clippy::print_stdout, reason = "help renders on stdout")]
            {
                println!("{}", error.render());
            }
            ExitCode::SUCCESS
        }
        ErrorKind::InvalidSubcommand => {
            #[allow(clippy::print_stderr, reason = "error rendering is the CLI boundary")]
            {
                eprintln!("Unknown command: {}", unknown_command(error));
                eprintln!("Run 'mulch --help' for usage.");
            }
            ExitCode::from(output::EXIT_ERROR)
        }
        _ => {
            #[allow(clippy::print_stderr, reason = "error rendering is the CLI boundary")]
            {
                eprintln!("{}", error.render());
            }
            ExitCode::from(output::EXIT_ERROR)
        }
    }
}

/// Extracts the offending command name from clap's invalid-subcommand
/// error (the first context string).
fn unknown_command(error: &clap::Error) -> String {
    error
        .get(clap::error::ContextKind::InvalidSubcommand)
        .and_then(|value| value.to_string().split(' ').next().map(String::from))
        .unwrap_or_else(|| "<unknown>".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The comma-list law (mulch-29cf): split on commas, trim, drop
    /// empty items. An empty item as a changed file suffix-matches
    /// every anchor, so the drop keeps the scope narrow.
    #[test]
    fn comma_list_drops_empty_items() {
        assert_eq!(comma_list("a,b"), ["a", "b"]);
        assert_eq!(comma_list(" a , b "), ["a", "b"]);
        assert_eq!(comma_list("src/lib.rs,"), ["src/lib.rs"]);
        assert_eq!(comma_list(""), Vec::<String>::new());
        assert_eq!(comma_list(" ,, "), Vec::<String>::new());
    }

    /// Parses `argv` as a `mulch` invocation and returns the note
    /// [`annotate`] leaves on the record args.
    fn annotated_record(argv: &[&str], explicit_marker: bool) -> Option<AmbiguousPositional> {
        let matches = Cli::command()
            .try_get_matches_from(std::iter::once("mulch").chain(argv.iter().copied()))
            .expect("argv parses");
        let mut cli = Cli::from_arg_matches(&matches).expect("args derive");
        annotate(&mut cli, &matches, explicit_marker);
        match cli.command {
            Some(Command::Record(args)) => args.ambiguous_positional,
            _ => panic!("argv must parse as a record invocation"),
        }
    }

    /// Parses `argv` and returns the note on the prime args.
    fn annotated_prime(argv: &[&str], explicit_marker: bool) -> Option<AmbiguousPositional> {
        let matches = Cli::command()
            .try_get_matches_from(std::iter::once("mulch").chain(argv.iter().copied()))
            .expect("argv parses");
        let mut cli = Cli::from_arg_matches(&matches).expect("args derive");
        annotate(&mut cli, &matches, explicit_marker);
        match cli.command {
            Some(Command::Prime(args)) => args.ambiguous_positional,
            _ => panic!("argv must parse as a prime invocation"),
        }
    }

    /// The ambiguity rule (mulch-fa19): a positional directly behind
    /// a list flag's value is noted — `[CONTENT]` and the required
    /// `DOMAIN` alike, in every spelling of the list (a separate
    /// token, `=`, a comma list, a repeat) — every other order stays
    /// free, and the `--` marker suspends the rule.
    #[test]
    fn positional_behind_a_list_flag_value_is_ambiguous() {
        let after = |argv: &[&str]| annotated_record(argv, false);
        let files = ListFlag {
            id:   "files",
            long: "--files",
            kind: ListKind::CommaList,
        };
        let anchors = ListFlag {
            id:   "dir_anchors",
            long: "--dir-anchor",
            kind: ListKind::Repeat,
        };
        let behind =
            |flag: ListFlag, role: PositionalRole| Some(AmbiguousPositional { flag, role, at: 0 });
        // the content positional, in every list spelling: a separate
        // token, `=`, a comma list, a repeat
        assert_eq!(
            after(&["record", "d", "--files", "src/a.py", "src/b.py"]),
            behind(files, PositionalRole::Content)
        );
        assert_eq!(
            after(&["record", "d", "--files=a.py", "text"]),
            behind(files, PositionalRole::Content)
        );
        assert_eq!(
            after(&["record", "d", "--files", "a,b", "text"]),
            behind(files, PositionalRole::Content)
        );
        assert_eq!(
            after(&["record", "d", "--dir-anchor", "src", "text"]),
            behind(anchors, PositionalRole::Content)
        );
        assert_eq!(
            after(&[
                "record",
                "d",
                "--dir-anchor",
                "a",
                "--dir-anchor",
                "b",
                "text"
            ]),
            behind(anchors, PositionalRole::Content)
        );
        assert_eq!(
            after(&["record", "d", "--tags", "x", "text"]),
            behind(
                ListFlag {
                    id:   "tags",
                    long: "--tags",
                    kind: ListKind::CommaList,
                },
                PositionalRole::Content,
            )
        );
        // the domain positional rides the rule
        assert_eq!(
            after(&["record", "--files", "a.py", "d"]),
            behind(files, PositionalRole::Domain)
        );
        // the `--` marker is the caller's own disambiguation
        assert_eq!(
            annotated_record(&["record", "d", "--files", "a.py", "--", "text"], true),
            None
        );
        assert!(has_positional_marker(
            ["record", "d", "--", "text"].map(OsString::from)
        ));
        assert!(!has_positional_marker(
            ["record", "d", "text"].map(OsString::from)
        ));
        // every other order is free
        for free in [
            &["record", "d", "text", "--files", "a"][..],
            &[
                "record",
                "d",
                "--files",
                "a",
                "--type",
                "convention",
                "text",
            ][..],
            &["record", "d", "--type", "convention", "text"][..],
            &["record", "d", "--name", "n", "text"][..],
            &["record", "d", "--files", "a"][..],
            &["record", "d", "--content", "c"][..],
        ] {
            assert_eq!(after(free), None, "{free:?}");
        }
    }

    /// Prime rides the same argv law (mulch-29cf): a `[DOMAINS]...`
    /// token directly behind a `--files` value is ambiguous — the
    /// insight mulch-d9b8's bare-name call was missing (`prime
    /// --files a b c` read `b` as a domain and offered `mulch add
    /// b`). The `--` marker suspends it; domains before the flag and
    /// behind a single-value flag stay free.
    #[test]
    fn positional_behind_prime_files_is_ambiguous() {
        let after = |argv: &[&str]| annotated_prime(argv, false);
        let files = ListFlag {
            id:   "files",
            long: "--files",
            kind: ListKind::CommaOrRepeat,
        };
        assert_eq!(
            after(&["prime", "--files", "src/a.py", "b"]),
            Some(AmbiguousPositional {
                flag: files,
                role: PositionalRole::Domain,
                at:   0,
            })
        );
        assert_eq!(
            after(&["prime", "dev", "--files", "a.py", "--files", "b.py", "c"]),
            Some(AmbiguousPositional {
                flag: files,
                role: PositionalRole::Domain,
                at:   1,
            })
        );
        assert_eq!(
            annotated_prime(&["prime", "--files", "a.py", "--", "b"], true),
            None
        );
        for free in [
            &["prime", "dev", "--files", "a.py"][..],
            &["prime", "--files", "a.py", "--domain", "dev"][..],
            &["prime", "--files", "a.py"][..],
            &["prime", "dev", "--manifest"][..],
        ] {
            assert_eq!(after(free), None, "{free:?}");
        }
    }

    /// The hints and the advice come from the one table.
    #[test]
    fn list_flag_hints_follow_the_kind() {
        assert_eq!(
            ListKind::CommaList.hint("--files"),
            "a comma list (--files a,b)"
        );
        assert_eq!(
            ListKind::Repeat.hint("--dir-anchor"),
            "repeats (--dir-anchor a --dir-anchor b)"
        );
        assert_eq!(
            ListKind::CommaOrRepeat.hint("--files"),
            "a comma list (--files a,b) or repeated (--files a --files b)"
        );
        assert_eq!(
            list_flags_advice(),
            "Every flag takes one value; a list flag takes commas (--files a,b) or repeats \
             (--dir-anchor a --dir-anchor b)."
        );
    }

    /// The pre-parse's drift pin: a top-level arg that takes a value
    /// must be listed in [`VALUE_TAKING_GLOBALS`], or its value token
    /// would swallow the subcommand position, skip augmentation, and
    /// send a registry-gated `--type` to the flag path's `expect`
    /// (the law pinned against the reference's `--format compact
    /// record ... --type <custom>`, which records fine).
    #[test]
    fn value_taking_globals_are_listed() {
        let command = Cli::command();
        let unlisted: Vec<String> = command
            .get_arguments()
            .filter(|arg| {
                matches!(
                    arg.get_action(),
                    clap::ArgAction::Set | clap::ArgAction::Append
                )
            })
            .filter_map(clap::Arg::get_long_and_visible_aliases)
            .flatten()
            .map(std::string::ToString::to_string)
            .filter(|long| !VALUE_TAKING_GLOBALS.contains(&long.as_str()))
            .collect();
        assert!(
            unlisted.is_empty(),
            "top-level --{unlisted:?} takes a value but the pre-parse does not skip it"
        );
    }

    /// The scan law over synthetic argv: value-taking globals
    /// (`--format <val>`), inline `--format=val`, boolean globals,
    /// and the no-subcommand tail.
    #[test]
    fn subcommand_scan_skips_value_taking_globals() {
        let argv = |parts: &[&str]| {
            parts
                .iter()
                .map(OsString::from)
                .collect::<Vec<_>>()
                .into_iter()
        };
        assert_eq!(
            subcommand_from_argv(argv(&["--format", "compact", "record", "dev"])),
            Some("record".into())
        );
        assert_eq!(
            subcommand_from_argv(argv(&["--format=compact", "record", "dev"])),
            Some("record".into())
        );
        assert_eq!(
            subcommand_from_argv(argv(&["--json", "-q", "edit", "dev", "mx-1"])),
            Some("edit".into())
        );
        // a flag after the subcommand never reaches the scan
        assert_eq!(
            subcommand_from_argv(argv(&["record", "--format", "compact"])),
            Some("record".into())
        );
        // value flag with no subcommand after it: clap owns the error
        assert_eq!(subcommand_from_argv(argv(&["--format", "compact"])), None);
    }

    /// A non-UTF-8 argv token falls through lossy: a flag-ish one is
    /// skipped, a positional one resolves lossily — the parse error
    /// stays clap's.
    #[cfg(unix)]
    #[test]
    fn subcommand_scan_takes_non_utf8_lossy() {
        use std::os::unix::ffi::OsStringExt as _;
        let flagish = OsString::from_vec(vec![0x2d, 0xff, 0x2d, 0xff]);
        assert_eq!(
            subcommand_from_argv([flagish, "record".into()].into_iter()),
            Some("record".into())
        );
        let positional = OsString::from_vec(vec![0xff, 0xfe]);
        assert_eq!(
            subcommand_from_argv([positional].into_iter()),
            Some("\u{fffd}\u{fffd}".into())
        );
    }
}
