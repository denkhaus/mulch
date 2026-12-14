//! The failure and format surface of the parity commands
//! (mulch-3326): the unknown-domain shapes, the identifier and
//! flag-value failures, the strict-read error rendering, the raw
//! summary law, and the reference-format clock. The store seam
//! lives in [`super::store`].

use mulch::{Error, ResolveError};

use crate::output::Failure;

/// The current instant as reference-format `recorded_at`
/// (ISO-8601, millisecond precision, `Z`).
pub(crate) fn now_iso() -> String {
    jiff::Timestamp::now()
        .strftime("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

/// The one unknown-domain failure (mulch-fb63): the reference
/// hand-wrote a wording per command — nine shapes carried as an enum
/// before this fold — and ADR-0008 dissolves that duty. ONE shape for
/// every command: the sentence with the available-list join and the
/// `(none)` backfill, the add-hint on the plain channel, the bare
/// sentence (no `Error: ` prefix) as the json message, one envelope
/// law (the handled derivation) throughout.
pub(crate) fn unknown_domain_failure(
    command: &str,
    domain: &str,
    available: &[String],
    json: bool,
) -> Failure {
    let list = if available.is_empty() {
        "(none)".to_string()
    } else {
        available.join(", ")
    };
    let one_line = format!("Domain \"{domain}\" not found in config. Available domains: {list}");
    let message = if json {
        one_line
    } else {
        format!(
            "Error: {one_line}\nHint: Run `mulch add {domain}` to create this domain, \
             or check .mulch/mulch.config.yaml"
        )
    };
    Failure::handled_on_stderr(command, message)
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
pub(crate) fn summary_text(raw: Option<&serde_json::Value>) -> String {
    raw.map_or_else(|| "undefined".into(), mulch::value_text)
}

/// Renders a format-core read error the way the reference does (the
/// malformed-line and unknown-type contracts are byte-pinned).
pub(crate) fn render_core_error(error: &Error) -> String {
    // PREFIXED: the rendering carries the `Error:` idiom itself, and
    // its consumers go beyond the handled_on_stderr set (validate,
    // archive, delete, restore compose it into their own surfaces —
    // the 973e slice-2 split must migrate ALL of them atomically).
    match error {
        Error::MalformedLine {
            path,
            line,
            preview,
            reason,
        } => format!(
            "Error: Malformed JSONL at {}:{line}: {reason}. Line: {preview}",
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
                "Error: Unknown record type \"{record_type}\" at {}:{line}{id_part}. Register it under custom_types in mulch.config.yaml, remove the record, or pass --allow-unknown-types to bypass.",
                path.display()
            )
        }
        other => format!("Error: {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ONE shape's table (mulch-fb63): plain carries prefix, list
    /// and hint; json the bare sentence; an empty store backfills
    /// `(none)`; every command renders the same words.
    #[test]
    fn the_one_unknown_domain_shape_renders_the_same_words_everywhere() {
        let available = vec!["d".to_string()];
        let plain = unknown_domain_failure("delete", "x", &available, false);
        assert_eq!(
            plain.message,
            "Error: Domain \"x\" not found in config. Available domains: d\n\
             Hint: Run `mulch add x` to create this domain, or check .mulch/mulch.config.yaml"
        );
        assert!(plain.envelope_on_stderr());
        let json = unknown_domain_failure("delete", "x", &available, true);
        assert_eq!(
            json.message,
            "Domain \"x\" not found in config. Available domains: d"
        );
        // the same words for every command: the old per-command
        // shapes (move's one-liner, query's error-field envelope,
        // ready's lowercase line, compact's list-less sentence,
        // prime's Excluded prefix) all render THIS message now.
        assert_eq!(
            unknown_domain_failure("move", "x", &available, false).message,
            plain.message
        );
        assert_eq!(
            unknown_domain_failure("query", "x", &available, false).message,
            plain.message
        );
        assert_eq!(
            unknown_domain_failure("ready", "x", &available, false).message,
            plain.message
        );
        assert_eq!(
            unknown_domain_failure("compact", "x", &available, false).message,
            plain.message
        );
        assert_eq!(
            unknown_domain_failure("prime", "x", &available, false).message,
            plain.message
        );
        assert_eq!(
            unknown_domain_failure("prime", "x", &available, true).message,
            json.message
        );
        let none = unknown_domain_failure("search", "x", &[], false);
        assert!(
            none.message.ends_with(
                "Available domains: (none)\n\
                 Hint: Run `mulch add x` to create this domain, or check .mulch/mulch.config.yaml"
            ),
            "{}",
            none.message
        );
    }
}
