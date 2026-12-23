//! The failure and format surface of the parity commands
//! (mulch-3326): the unknown-domain shapes, the identifier and
//! flag-value failures, the strict-read error rendering, the raw
//! summary law, and the reference-format clock. The store seam
//! lives in [`super::store`].

use mulch::{Error, ResolveError};

use super::store::DomainVerdict;
use crate::argv::PositionalRole;
use crate::output::Failure;

/// The current instant as reference-format `recorded_at`
/// (ISO-8601, millisecond precision, `Z`).
pub(crate) fn now_iso() -> String {
    jiff::Timestamp::now()
        .strftime("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

/// The ONE domain-addressing failure (mulch-fb63, mulch-726f): one
/// sentence and one hint per [`DomainVerdict`] arm of the addressing
/// seam ([`super::store::classify_domain`]). Plain prints
/// `Error: <sentence>` plus the arm's hint; json carries the bare
/// sentence in the stderr envelope. `not_a_name_hint` lets the command
/// name where a misplaced value belongs (prime's extra paths,
/// mulch-d9b8). `mulch add <name>` is offered only for a well-formed
/// unknown name — following it for a path answers `Invalid domain
/// name`, and for an alias `add` refuses.
pub(crate) fn domain_failure(
    command: &str,
    name: &str,
    verdict: &DomainVerdict,
    available: &[String],
    json: bool,
    not_a_name_hint: Option<&str>,
) -> Failure {
    let list = if available.is_empty() {
        "(none)".to_string()
    } else {
        available.join(", ")
    };
    let (sentence, hint) = match verdict {
        DomainVerdict::Unknown => (
            format!("Domain \"{name}\" not found in config. Available domains: {list}"),
            format!(
                "Run `mulch add {name}` to create this domain, or check .mulch/mulch.config.yaml"
            ),
        ),
        DomainVerdict::NotAName => (
            format!("Domain \"{name}\" not found in config. Available domains: {list}"),
            not_a_name_hint.map_or_else(
                || {
                    format!(
                        "\"{name}\" is not a valid domain name (letters, digits, hyphens and \
                         underscores only); check .mulch/mulch.config.yaml"
                    )
                },
                str::to_string,
            ),
        ),
        DomainVerdict::AliasOf(canonical) => (
            format!(
                "Domain \"{name}\" is an alias of \"{canonical}\", not a domain. Available \
                 domains: {list}"
            ),
            format!(
                "Use \"{canonical}\" instead; aliases live under domain_aliases in \
                 .mulch/mulch.config.yaml"
            ),
        ),
        DomainVerdict::Canonical(_) => {
            unreachable!("domain_failure words a failed address, not a configured domain")
        }
    };
    let message = if json {
        sentence
    } else {
        format!("Error: {sentence}\nHint: {hint}")
    };
    Failure::handled_on_stderr(command, message)
}

/// The invalid name of a CONFIGURED domain (ready's walk): the lib's
/// typed [`Error::InvalidDomain`] rendered as the command's error line
/// (mulch-726f — one CLI construction beside [`domain_failure`]).
pub(crate) fn invalid_domain_name_failure(command: &str, domain: &str) -> Failure {
    Failure::error_line(
        command,
        render_core_error(&Error::InvalidDomain {
            domain: domain.to_string(),
        }),
    )
}

/// The ambiguous-positional failure (mulch-fa19, mulch-29cf): the value
/// right behind a list flag's value has two readings — another list
/// value or the positional — so the command asks for one of them
/// instead of picking. The hint names how THAT flag spells several
/// values (the comma lists and the repeatable `--dir-anchor` differ),
/// the tail names the positional's way out.
pub(crate) fn ambiguous_positional_failure(
    command: &str,
    ambiguous: &crate::argv::AmbiguousPositional,
    token: &str,
) -> Failure {
    let tail = match ambiguous.role {
        PositionalRole::Domain => "Place the domain before the flag.",
        PositionalRole::Content => "Pass the content as --content, or place it before the flag.",
    };
    let long = ambiguous.flag.long;
    Failure::error_line(
        command,
        format_args!(
            "ambiguous positional argument \"{token}\" right after {long}: another {long} value \
             or the {}? Write several values as {}. {tail}",
            ambiguous.role.name(),
            ambiguous.flag.hint()
        ),
    )
}

/// The shared identifier-resolution failure: the reference's
/// not-found and ambiguous texts (identical across the record
/// commands; `command` selects the envelope's command field).
pub(crate) fn resolve_failure(command: &str, error: ResolveError) -> Failure {
    match error {
        ResolveError::NotFound(identifier) => Failure::handled_on_stderr(
            command,
            format!(
                "Error: Record \"{identifier}\" not found. Run `mulch query` to see record IDs."
            ),
        ),
        ResolveError::Ambiguous {
            identifier,
            count,
            ids,
        } => Failure::handled_on_stderr(
            command,
            format!(
                "Error: Ambiguous identifier \"{identifier}\" matches {count} records: {}. Use more characters to disambiguate.",
                ids.join(", ")
            ),
        ),
    }
}

/// The strict flag-value failure (utils/numeric-flags.ts wording,
/// mulch-a878): `Error: --<flag> must be a <what> (got "<raw>").` on
/// stderr; the JSON envelope drops the `Error: ` prefix (the shared
/// handled law). One owner beside [`super::store::persist`] — rank,
/// ready, and prime carried private copies.
pub(crate) fn flag_value_failure(
    command: &'static str,
    flag: &str,
    what: &str,
    raw: &str,
) -> Failure {
    Failure::handled_on_stderr(
        command,
        format!("Error: --{flag} must be a {what} (got \"{raw}\")."),
    )
}

/// The raw summary law for user-visible surfaces (mulch-f06a): the
/// reference embeds `getRecordSummary`'s RAW value — JSON omits the
/// key when the summary field is absent and passes non-strings
/// through verbatim. Unregistered types keep the commands' `Unknown
/// record type` error; the truncating laws' TypeErrors render as a
/// clean error line (the reference crashes on the throw).
pub(crate) fn summary_raw(
    command: &str,
    registry: &mulch::Registry,
    record: &serde_json::Value,
) -> Result<Option<serde_json::Value>, Failure> {
    let type_name = record
        .get("type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    if registry.row(type_name).is_none() {
        return Err(Failure::handled_on_stderr(
            command,
            format!("Error: Unknown record type: {type_name}"),
        ));
    }
    mulch::record_summary_value(registry, record)
        .map_err(|error| Failure::error_line(command, error))
}

/// The plain rendering of a raw summary: `String(value)` — `None`
/// renders `undefined` like a JS template literal.
/// Renders a format-core read error the way the reference does (the
/// malformed-line and unknown-type contracts are byte-pinned).
pub(crate) fn render_core_error(error: &Error) -> String {
    // UNPREFIXED (mulch-973e slice 2, consumer-complete): every
    // caller renders through `Failure::error_line`, which owns the
    // `Error:` idiom — the prefix is added exactly once, here at the
    // render boundary's caller.
    match error {
        Error::MalformedLine {
            path,
            line,
            preview,
            reason,
        } => format!(
            "Malformed JSONL at {}:{line}: {reason}. Line: {preview}",
            path.display()
        ),
        Error::UnknownRecordType {
            path,
            line,
            id,
            record_type,
        } => {
            let id_part = id
                .as_ref()
                .map_or_else(String::new, |id| format!(" (id={id})"));
            format!(
                "Unknown record type \"{record_type}\" at {}:{line}{id_part}. Register it under custom_types in mulch.config.yaml, remove the record, or pass --allow-unknown-types to bypass.",
                path.display()
            )
        }
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ONE shape's table (mulch-fb63, mulch-726f): plain carries
    /// prefix, sentence and the arm's hint; json the bare sentence; an
    /// empty store backfills `(none)`; every command renders the same
    /// words. One verdict arm at a time.
    #[test]
    fn the_one_domain_failure_renders_the_same_words_everywhere() {
        let available = vec!["d".to_string()];
        let plain = domain_failure(
            "delete",
            "x",
            &DomainVerdict::Unknown,
            &available,
            false,
            None,
        );
        assert_eq!(
            plain.message,
            "Error: Domain \"x\" not found in config. Available domains: d\n\
             Hint: Run `mulch add x` to create this domain, or check .mulch/mulch.config.yaml"
        );
        assert!(plain.envelope_on_stderr());
        let json = domain_failure(
            "delete",
            "x",
            &DomainVerdict::Unknown,
            &available,
            true,
            None,
        );
        assert_eq!(
            json.message,
            "Domain \"x\" not found in config. Available domains: d"
        );
        // the same words for every command: the old per-command
        // shapes (move's one-liner, query's error-field envelope,
        // ready's lowercase line, compact's list-less sentence,
        // prime's Excluded prefix) all render THIS message now.
        for command in ["move", "query", "ready", "compact", "prime", "audit"] {
            assert_eq!(
                domain_failure(
                    command,
                    "x",
                    &DomainVerdict::Unknown,
                    &available,
                    false,
                    None
                )
                .message,
                plain.message,
                "{command}"
            );
        }
        let none = domain_failure("search", "x", &DomainVerdict::Unknown, &[], false, None);
        assert!(
            none.message.ends_with(
                "Available domains: (none)\n\
                 Hint: Run `mulch add x` to create this domain, or check .mulch/mulch.config.yaml"
            ),
            "{}",
            none.message
        );
    }

    /// The NotAName arm (mulch-d9b8): the sentence is the unknown-domain
    /// one, the hint explains the charset instead of offering `mulch
    /// add <name>` (which answers `Invalid domain name`); a command
    /// that knows where the value belongs supplies its own hint. The
    /// json arm carries the sentence alone.
    #[test]
    fn not_a_name_hint_never_offers_to_add_an_invalid_name() {
        let available = vec!["d".to_string()];
        for name in ["src/roster.py", "d/e", "bad name", "d.e"] {
            let plain = domain_failure(
                "query",
                name,
                &DomainVerdict::NotAName,
                &available,
                false,
                None,
            );
            assert_eq!(
                plain.message,
                format!(
                    "Error: Domain \"{name}\" not found in config. Available domains: d\n\
                     Hint: \"{name}\" is not a valid domain name (letters, digits, hyphens \
                     and underscores only); check .mulch/mulch.config.yaml"
                ),
                "{name}"
            );
            assert!(!plain.message.contains("mulch add"), "{name}");
            assert_eq!(
                domain_failure(
                    "query",
                    name,
                    &DomainVerdict::NotAName,
                    &available,
                    true,
                    None
                )
                .message,
                format!("Domain \"{name}\" not found in config. Available domains: d")
            );
        }
        let prime = domain_failure(
            "prime",
            "src/roster.py",
            &DomainVerdict::NotAName,
            &available,
            false,
            Some("A file path belongs in --files."),
        );
        assert!(
            prime
                .message
                .ends_with("Hint: A file path belongs in --files."),
            "{}",
            prime.message
        );
    }

    /// The AliasOf arm (mulch-726f): an alias is an address, not a
    /// domain — the sentence names the canonical and the hint never
    /// offers `mulch add <alias>` (which `add` refuses).
    #[test]
    fn alias_verdict_words_the_canonical_and_never_offers_add() {
        let available = vec!["dev".to_string(), "rust".to_string()];
        let verdict = DomainVerdict::AliasOf("dev".to_string());
        let plain = domain_failure(
            "delete-domain",
            "devloop",
            &verdict,
            &available,
            false,
            None,
        );
        assert_eq!(
            plain.message,
            "Error: Domain \"devloop\" is an alias of \"dev\", not a domain. Available \
             domains: dev, rust\n\
             Hint: Use \"dev\" instead; aliases live under domain_aliases in \
             .mulch/mulch.config.yaml"
        );
        assert!(!plain.message.contains("mulch add"));
        assert_eq!(
            domain_failure("delete-domain", "devloop", &verdict, &available, true, None).message,
            "Domain \"devloop\" is an alias of \"dev\", not a domain. Available domains: dev, \
             rust"
        );
    }

    /// The configured-domain name law (ready's walk) is constructed
    /// here beside the verdict arms: the lib's typed error rendered as
    /// the command's error line.
    #[test]
    fn invalid_configured_domain_name_renders_through_the_one_constructor() {
        let failure = invalid_domain_name_failure("ready", "bad.name");
        assert_eq!(
            failure.message,
            "Error: Invalid domain name: \"bad.name\". Only alphanumeric characters, hyphens, \
             and underscores are allowed."
        );
        assert_eq!(
            failure.envelope["error"],
            serde_json::json!(
                "Invalid domain name: \"bad.name\". Only alphanumeric characters, hyphens, \
                 and underscores are allowed."
            )
        );
    }
}
