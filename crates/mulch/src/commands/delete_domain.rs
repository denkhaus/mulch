//! `mulch delete-domain` — remove a domain entry and its expertise
//! file (the archive file stays).
//!
//! `--json` skips the confirmation prompt entirely (reference quirk:
//! the machine path deletes without `--yes`); the prompt answer is
//! compared raw (`y`/`yes`, no trimming — reference `delete-domain.ts`);
//! EOF cancels instead of blocking (README DEVIATIONS).

use crate::cli::GlobalOpts;
use crate::commands::failure::domain_failure;
use crate::commands::input::read_confirmation;
use crate::commands::store::{DomainVerdict, classify_domain};
use crate::output::{Failure, print_json, print_line, success_envelope};

/// Runs `delete-domain`.
pub(super) fn run(
    opts: &GlobalOpts,
    domain: &str,
    yes: bool,
    dry_run: bool,
) -> Result<(), Failure> {
    // Real runs hold the writer lock across the cycle; --dry-run
    // reads lock-free like the reference (mulch-228d).
    let mut store = if dry_run {
        crate::commands::store::open_store("delete-domain", true)?
    } else {
        crate::commands::store::open_store_mut("delete-domain", true)?
    };

    // The one addressing verdict (mulch-726f): a configured domain is
    // deleted by its canonical name; an alias is an address, not a
    // domain (the hint names the canonical); unknown and invalid names
    // render the shared failure.
    let available = store.domains();
    let domain = match classify_domain(&store, domain) {
        DomainVerdict::Canonical(canonical) => canonical,
        verdict
        @ (DomainVerdict::AliasOf(_) | DomainVerdict::Unknown | DomainVerdict::NotAName) => {
            return Err(domain_failure(
                "delete-domain",
                domain,
                &verdict,
                &available,
                opts.json,
                None,
            ));
        }
    };

    // Strict read: malformed lines abort before anything is deleted
    // (the shared read seam — identical failure shape, mulch-cde9).
    let records = crate::commands::store::read_domain_records(
        "delete-domain",
        &store,
        &domain,
        opts.allow_unknown_types,
    )?;
    let record_count = records.len();
    let plural = if record_count == 1 {
        "record"
    } else {
        "records"
    };

    if dry_run {
        if opts.json {
            let fields = serde_json::json!({
                "domain": domain,
                "dryRun": true,
                "recordCount": record_count,
            });
            print_json(&success_envelope("delete-domain", object(fields)), false);
        } else {
            print_line(
                opts.quiet,
                &format!(
                    "[DRY RUN] Would delete domain {domain} ({record_count} {plural}) and its expertise file."
                ),
            );
        }
        return Ok(());
    }

    // --json deletes immediately (reference prompt-skip quirk).
    if !opts.json && !yes {
        print_prompt(&format!(
            "This will delete domain \"{domain}\" ({record_count} {plural}) and its expertise file. Continue?"
        ));
        let confirmed = read_confirmation().is_ok_and(|answer| {
            let answer = answer.to_lowercase();
            answer == "y" || answer == "yes"
        });
        if !confirmed {
            print_line(opts.quiet, "Cancelled.");
            return Ok(());
        }
    }

    // One domain-level operation: config rewrite + live-file removal.
    store.delete_domain(&domain).map_err(|source| {
        Failure::handled("delete-domain", crate::output::chain_message(&source))
    })?;

    if opts.json {
        let fields = serde_json::json!({
            "domain": domain,
            "deletedFile": true,
            "recordCount": record_count,
        });
        print_json(&success_envelope("delete-domain", object(fields)), false);
    } else {
        print_line(
            opts.quiet,
            &format!("✓ Removed domain {domain} and deleted expertise file."),
        );
    }
    Ok(())
}

/// Renders the prompt on stdout without a trailing newline.
#[allow(clippy::print_stdout, reason = "prompt renders on stdout")]
fn print_prompt(text: &str) {
    use std::io::Write as _;
    print!("{text} ");
    let _ = std::io::stdout().flush();
}

/// A `serde_json::Map` from a `json!` macro result.
fn object(value: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    match value {
        serde_json::Value::Object(map) => map,
        _ => serde_json::Map::new(),
    }
}
