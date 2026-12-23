//! `mulch prime` — session priming with relevance-scoped expertise
//! (mulch-16da).
//!
//! Probed law (ml 0.10.7, 2026-10-23, /tmp/sprint35b/probes):
//! - Flag-combination guards run FIRST (`--manifest --full`, `--manifest
//!   --dry-run`, `--manifest` + scoping), then the strict `--budget` parse
//!   (after the `--context` gate, before any store read).
//! - Unscoped, unconfigured invocations auto-flip to the manifest above 100
//!   records or 5 domains (strict `>`); scoping flags, `--dry-run`, config
//!   `prime.default_mode` and json mode all opt out or override.
//! - `--context` outside git is an error; with no changed files the plain run
//!   prints the notice on STDOUT with exit 0 and the json run prints the
//!   failure envelope on STDERR, still exit 0.
//! - Full mode auto-scopes to the git working set (status + tracker resolvers)
//!   unless `--all`; the scope note goes to stderr.
//! - `--export` writes `output + \n` and confirms on stdout unless
//!   `--quiet`/`--json`; the file content is byte-identical to the console
//!   output.
//! - Hooks: `pre-prime` hooks run ONLY in the real render path (the full-mode
//!   branch after the trust sort; the dry-run preview early-returns before them
//!   and manifest mode never reaches them — probe P2/P3/P4). Payload
//!   `{domains:[{domain,records}]}` over the loaded, context-filtered,
//!   trust-sorted, PRE-budget records; blocking failures abort before any
//!   output; plain mode forwards warnings, hook-mutated records re-sort by
//!   trust and never surface unrequested domains.

use std::collections::HashMap;

use jiff::Timestamp;
use mulch::budget::{DomainRecords, apply_budget, estimate_tokens};
use mulch::prime_format::{
    ManifestDomain, contract_block, manifest_output, manifest_payload, prime_output, session_close,
};
use mulch::prime_ranking::{
    ActiveContext, build_surface_annotations, resolve_tier_weights, sort_by_trust,
};
use mulch::render::estimate_record_text;
use mulch::{Config, Governance, StoreFiles};
use serde_json::{Map, Value};

use crate::argv::comma_list;
use crate::cli::{GlobalOpts, PrimeArgs};
use crate::commands::active_work::resolve_active_work;
use crate::commands::failure::ambiguous_positional_failure;
use crate::commands::git_context::GitContext;
use crate::commands::hooks_surface::{HookPhase, print_hook_warnings};
use crate::commands::store::resolve_domain_scope;
use crate::output::{Failure, print_line};

/// One loaded domain: records plus the file's mtime.
struct Loaded {
    domain:       String,
    records:      Vec<Value>,
    last_updated: Option<Timestamp>,
}

/// Runs `prime` against the store at the current directory.
pub(super) fn run(opts: &GlobalOpts, args: &PrimeArgs) -> Result<(), Failure> {
    // A `[DOMAINS]...` token directly behind a `--files` value is
    // ambiguous (mulch-29cf, the same argv law as record): `--files a
    // b` reads as two files and as "a file, then the domain". Rejected
    // before any store read.
    if let Some(ambiguous) = &args.ambiguous_positional {
        let token = args
            .domains
            .get(ambiguous.at)
            .expect("annotate notes an index that exists in the parsed positional (mulch-29cf)");
        return Err(ambiguous_positional_failure("prime", ambiguous, token));
    }
    let store = crate::commands::store::open_store("prime", true)?;
    let config = store.config();
    let registry = store.registry();
    let json_mode = opts.json;

    let prime_format = opts
        .format
        .clone()
        .unwrap_or_else(|| if args.full { "markdown" } else { "compact" }.to_string());
    // The ONE parse — every family (sections, envelope, manifest,
    // contract, session close) threads the value (D1, mulch-3e3b).
    let output_format = mulch::render::Format::parse(&prime_format);

    if args.manifest && args.full {
        return Err(prime_error(
            json_mode,
            "Cannot combine --manifest with --full.",
        ));
    }
    if args.dry_run && args.manifest {
        return Err(prime_error(
            json_mode,
            "Cannot combine --dry-run with --manifest. Manifest mode lists domains, not records; --dry-run previews which records would be primed.",
        ));
    }

    // positional domains first, then --domain; exclusions separately.
    // Resolution and validation belong to the one addressing seam,
    // called after the manifest guard (mulch-726f).
    let requested_raw: Vec<String> = args
        .domains
        .iter()
        .chain(args.domain.iter())
        .cloned()
        .collect();
    let excluded_raw: Vec<String> = args.exclude_domain.clone();

    let is_scoped = !requested_raw.is_empty()
        || !excluded_raw.is_empty()
        || args.context
        || !args.files.is_empty();

    if args.manifest && is_scoped {
        return Err(prime_error(
            json_mode,
            "--manifest cannot be combined with scoping arguments. Manifest mode lists available domains; use `mulch prime <domain>` or `mulch prime --files <path>` to load records.",
        ));
    }

    let default_mode = config
        .prime()
        .ok()
        .flatten()
        .and_then(|prime| prime.default_mode.clone());

    // One addressing seam (mulch-726f, ADR-0006): aliases resolve onto
    // canonical domains, every name validates requested-then-excluded
    // with the shape before the membership check (mulch-d9b8), and the
    // target set is the canonical union in config order. The extra
    // paths of `--files a b c` land in the `[DOMAINS]...` positional
    // and get the --files syntax hint instead of the generic
    // `mulch add` one.
    let target_domains = resolve_domain_scope(
        "prime",
        &store,
        &requested_raw,
        &excluded_raw,
        json_mode,
        &not_a_domain_hint,
    )?;

    // --context resolves the changed-file set before the budget parse.
    let mut files_to_filter: Option<Vec<String>> = None;
    if args.context {
        let git = GitContext::process_cwd();
        if !git.is_git_repo() {
            return Err(prime_error(
                json_mode,
                "Not in a git repository. --context requires git.",
            ));
        }
        let changed = git.changed_files_since("HEAD~1");
        if changed.is_empty() {
            if json_mode {
                let mut fields = Map::new();
                fields.insert(
                    "error".into(),
                    Value::String("No changed files found. Nothing to filter by.".into()),
                );
                let mut failure = Failure::handled_on_stderr(
                    "prime",
                    "No changed files found. Nothing to filter by.",
                );
                failure.code = 0;
                failure.envelope = crate::output::failure_envelope("prime", fields);
                return Err(failure);
            }
            print_line(opts.quiet, "No changed files found. Nothing to filter by.");
            return Ok(());
        }
        files_to_filter = Some(changed);
    } else if !args.files.is_empty() {
        files_to_filter = Some(file_paths(&args.files));
    }

    // Budget: enabled in plain mode unless --no-limit.
    let budget_enabled = !json_mode && !args.no_limit;
    let budget = match args.budget.as_deref() {
        Some(raw) => mulch::parse_strict_positive_int(raw).ok_or_else(|| {
            crate::commands::failure::flag_value_failure("prime", "budget", "positive integer", raw)
        })?,
        None => mulch::budget::DEFAULT_BUDGET,
    };

    // Load every target domain once — the flip decision and the
    // format pipeline share the dataset.
    let mut loaded: Vec<Loaded> = Vec::new();
    for domain in &target_domains {
        // The domain's READ VIEW (mulch-7112): priming a canonical
        // loads the historic alias-named files with it.
        let records = crate::commands::store::read_domain_view(
            "prime",
            &store,
            domain,
            opts.allow_unknown_types,
        )?;
        let last_updated = crate::commands::store::view_modified_ts("prime", &store, domain)?;
        loaded.push(Loaded {
            domain: domain.clone(),
            records: records.into_iter().map(|row| row.record).collect(),
            last_updated,
        });
    }

    // Effective mode: scoping forces records, explicit flags/config
    // win, --dry-run previews records, else the size threshold.
    let use_manifest = if is_scoped {
        false
    } else if args.manifest {
        true
    } else if args.full || default_mode.as_deref() == Some("full") {
        false
    } else if default_mode.as_deref() == Some("manifest") {
        true
    } else if args.dry_run {
        false
    } else {
        should_auto_flip_to_manifest(
            loaded.iter().map(|domain| domain.records.len()).sum(),
            loaded.len(),
        )
    };

    // Auto-context-scope: narrow to the git working set in plain,
    // unscoped, full-mode runs unless --all.
    let mut active_context: Option<ActiveContext> = None;
    let mut scoped_from_git = false;
    if !use_manifest && !is_scoped && !json_mode && !args.all && files_to_filter.is_none() {
        let git = GitContext::process_cwd();
        if git.is_git_repo() {
            let changed_files = git.active_files();
            let work = resolve_active_work(&std::env::current_dir().unwrap_or_default());
            let context = ActiveContext {
                changed_files,
                trackers: work.trackers(),
            };
            if mulch::git_context::active_context_has_signal(&context) {
                scoped_from_git = true;
                active_context = Some(context);
            }
        }
    }

    if let Some(files) = &files_to_filter {
        for domain in &mut loaded {
            domain.records = mulch::git_context::filter_by_context(&domain.records, files);
        }
        if !json_mode {
            loaded.retain(|domain| !domain.records.is_empty());
        }
    } else if let Some(context) = active_context.as_ref() {
        let mut scoped_total = 0;
        let mut scoped_kept = 0;
        for domain in &mut loaded {
            scoped_total += domain.records.len();
            domain.records = mulch::git_context::filter_by_active_context(&domain.records, context);
            scoped_kept += domain.records.len();
        }
        if scoped_from_git {
            let mut sources: Vec<String> = Vec::new();
            if !context.changed_files.is_empty() {
                sources.push("git status".into());
            }
            let tracker_bits: Vec<String> = crate::commands::active_work::TRACKERS
                .iter()
                .filter_map(|tracker| {
                    context
                        .trackers
                        .iter()
                        .find(|(name, _)| name == tracker)
                        .map(|(_, value)| format!("{tracker}:{value}"))
                })
                .collect();
            if !tracker_bits.is_empty() {
                sources.push(format!("active-work ({})", tracker_bits.join(", ")));
            }
            let source = if sources.is_empty() {
                "git status".to_string()
            } else {
                sources.join(" + ")
            };
            scope_note(scoped_kept, scoped_total, &source);
        }
    }

    // A scoped run (--files/--context) that matches nothing in a store
    // that HAS records (any configured domain): the empty output names
    // the scope instead of telling the caller no expertise exists
    // (mulch-a303). The store check runs only in this empty path.
    let scoped_empty = files_to_filter.is_some()
        && loaded.iter().all(|domain| domain.records.is_empty())
        && store_has_records(&store, opts.allow_unknown_types);

    let session_close_config = config
        .prime()
        .ok()
        .flatten()
        .and_then(|prime| prime.session_close.clone());
    let contract = if json_mode || args.dry_run {
        None
    } else {
        contract_block(config, registry, output_format)
    };

    // The annotation context mirrors the filter step: explicit
    // --files/--context paths treat the requested paths as the
    // working set, auto-scope passes its signal through.
    let annotation_context = files_to_filter.as_ref().map_or_else(
        || active_context.clone(),
        |files| {
            Some(ActiveContext {
                changed_files: files.clone(),
                trackers:      Vec::new(),
            })
        },
    );

    let output = if use_manifest {
        let domains: Vec<ManifestDomain> = loaded
            .iter()
            .map(|domain| ManifestDomain {
                domain:       domain.domain.clone(),
                count:        domain.records.len(),
                last_updated: domain.last_updated,
                type_counts:  type_counts(&domain.records),
            })
            .collect();
        if json_mode {
            manifest_payload(&domains, &effective_governance(config))
        } else {
            let mut text = manifest_output(
                &domains,
                &effective_governance(config),
                output_format,
                Timestamp::now(),
            );
            if output_format != mulch::render::Format::Plain {
                let reminder = session_close(output_format, session_close_config.as_ref());
                if !reminder.is_empty() {
                    text.push_str("\n\n");
                    text.push_str(&reminder);
                }
            }
            Value::String(text)
        }
    } else {
        full_mode_output(
            opts,
            args,
            &store,
            &loaded,
            output_format,
            budget_enabled,
            budget,
            annotation_context.as_ref(),
            files_to_filter.is_some(),
            scoped_empty,
            session_close_config.as_ref(),
        )?
    };
    let output = match output {
        Value::String(text) => text,
        value => serde_json::to_string_pretty(&value).unwrap_or_default(),
    };

    let output = contract.map_or_else(
        || output.clone(),
        |contract| format!("{contract}\n\n{output}"),
    );

    if let Some(path) = args.export.as_deref() {
        std::fs::write(path, format!("{output}\n"))
            .map_err(|source| Failure::error_line("prime", source))?;
        if !json_mode && !opts.quiet {
            print_line(false, &format!("✓ Exported to {path}"));
        }
    } else {
        print_line(false, &output);
    }
    Ok(())
}

/// The auto-scope note (console.error): a stderr side channel the
/// reference emits before any stdout rendering.
#[allow(
    clippy::print_stderr,
    reason = "the reference's console.error note; the output module's boundary rule covers stdout printing"
)]
fn scope_note(kept: usize, total: usize, source: &str) {
    eprintln!(
        "prime: scoped to {kept} of {total} records based on {source}; run with --all for the full corpus"
    );
}

/// The full-mode (record-bearing) pipeline: tier sort, dry-run
/// preview, pre-prime hooks, budget, annotations, the four families.
#[allow(clippy::too_many_arguments, reason = "the pipeline's inputs")]
fn full_mode_output(
    opts: &GlobalOpts,
    args: &PrimeArgs,
    store: &StoreFiles,
    loaded: &[Loaded],
    output_format: mulch::render::Format,
    budget_enabled: bool,
    budget: usize,
    annotation_context: Option<&ActiveContext>,
    files_filter: bool,
    scoped_empty: bool,
    session_close_config: Option<&mulch::SessionClose>,
) -> Result<Value, Failure> {
    let registry = store.registry();
    let prime_config = store.config().prime().ok().flatten();
    let tier_weights = resolve_tier_weights(
        prime_config
            .as_ref()
            .and_then(|prime| prime.tier_weights.as_ref()),
    );
    let loaded: Vec<(String, Vec<Value>, Option<Timestamp>)> = loaded
        .iter()
        .map(|domain| {
            (
                domain.domain.clone(),
                sort_by_trust(&domain.records, &tier_weights),
                domain.last_updated,
            )
        })
        .collect();

    // --dry-run: JSON preview under the same budget rules.
    if args.dry_run {
        let now = Timestamp::now();
        let domains: Vec<DomainRecords> = loaded
            .iter()
            .map(|(domain, records, _)| DomainRecords {
                domain:  domain.clone(),
                records: records.clone(),
            })
            .collect();
        let kept = if budget_enabled {
            apply_budget(&domains, budget, |record, _| {
                estimate_record_text(registry, record, now)
            })
            .kept
        } else {
            domains
        };
        let mut would_prime: Vec<Value> = Vec::new();
        let mut total_tokens = 0_usize;
        for group in &kept {
            for record in &group.records {
                let tokens = estimate_tokens(&estimate_record_text(registry, record, now));
                let mut row = Map::new();
                row.insert(
                    "id".into(),
                    Value::String(
                        record
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .into(),
                    ),
                );
                row.insert(
                    "type".into(),
                    Value::String(
                        record
                            .get("type")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .into(),
                    ),
                );
                row.insert("domain".into(), Value::String(group.domain.clone()));
                row.insert("tokens".into(), Value::from(tokens));
                would_prime.push(Value::Object(row));
                total_tokens += tokens;
            }
        }
        let mut payload = Map::new();
        payload.insert("wouldPrime".into(), Value::Array(would_prime));
        payload.insert("totalTokens".into(), Value::from(total_tokens));
        payload.insert(
            "budgetUsed".into(),
            if budget_enabled {
                mulch::js_number(total_tokens as f64 / budget as f64)
            } else {
                Value::Null
            },
        );
        payload.insert(
            "budgetTotal".into(),
            if budget_enabled {
                Value::from(budget)
            } else {
                Value::Null
            },
        );
        return Ok(Value::Object(payload));
    }

    // pre-prime hooks (prime.ts:503-526) — the REAL render path only: the
    // dry-run preview returned above, and manifest mode never enters
    // this function. The payload carries the context-filtered,
    // trust-sorted, PRE-budget records (probe P10: a budget that
    // drops every record still hands all of them to the hook).
    let hook_payload = {
        let domains: Vec<Value> = loaded
            .iter()
            .map(|(domain, records, _)| serde_json::json!({"domain": domain, "records": records}))
            .collect();
        serde_json::json!({"domains": domains})
    };
    let phase = HookPhase::run(
        mulch::hooks::HookEvent::PrePrime,
        hook_payload,
        store,
        "prime",
    )?;
    if let Some(reason) = phase.blocked_reason("pre-prime hook blocked output") {
        return Err(Failure::error_line("prime", reason));
    }
    if !opts.json {
        print_hook_warnings(phase.warnings());
    }

    // Mutation (prime.ts:526): a per-domain map over the hook's
    // payload.domains — only well-shaped entries ({domain: string,
    // records: array}) register and the LAST entry per domain wins;
    // a domain outside the loaded set is IGNORED (never surface data
    // the user did not ask for). Every loaded domain then re-sorts
    // by trust so hook-mutated records keep the ranking.
    let mut mutated: HashMap<String, Vec<Value>> = HashMap::new();
    if phase.ran_any()
        && let Some(domains) = phase.payload().get("domains").and_then(Value::as_array)
    {
        for entry in domains {
            if let (Some(domain), Some(records)) = (
                entry.get("domain").and_then(Value::as_str),
                entry.get("records").and_then(Value::as_array),
            ) {
                mutated.insert(domain.to_string(), records.clone());
            }
        }
    }
    let loaded: Vec<(String, Vec<Value>, Option<Timestamp>)> = loaded
        .into_iter()
        .map(|(domain, records, last_updated)| {
            let records = mutated.get(&domain).cloned().unwrap_or(records);
            (domain, sort_by_trust(&records, &tier_weights), last_updated)
        })
        .collect();

    if opts.json {
        let mut domains: Vec<Value> = Vec::new();
        for (domain, records, _) in &loaded {
            if files_filter && records.is_empty() {
                continue;
            }
            let mut row = Map::new();
            row.insert("domain".into(), Value::String(domain.clone()));
            row.insert("entry_count".into(), Value::from(records.len()));
            row.insert("records".into(), Value::Array(records.clone()));
            domains.push(Value::Object(row));
        }
        let mut payload = Map::new();
        payload.insert("type".into(), Value::String("expertise".into()));
        payload.insert("domains".into(), Value::Array(domains));
        if scoped_empty {
            payload.insert("message".into(), Value::String(NO_FILE_MATCH.into()));
        }
        return Ok(Value::Object(payload));
    }

    // Plain rendering: budget first, then annotations, then the
    // per-domain sections and the family envelope.
    let now = Timestamp::now();
    let all_domains: Vec<DomainRecords> = loaded
        .iter()
        .map(|(domain, records, _)| DomainRecords {
            domain:  domain.clone(),
            records: records.clone(),
        })
        .collect();
    let (domain_records, dropped_count, dropped_domain_count) = if budget_enabled {
        let result = apply_budget(&all_domains, budget, |record, _| {
            estimate_record_text(registry, record, now)
        });
        (
            result.kept,
            result.dropped_count,
            result.dropped_domain_count,
        )
    } else {
        (all_domains, 0, 0)
    };

    let mut sections: Vec<String> = Vec::new();
    for group in &domain_records {
        let last_updated = loaded
            .iter()
            .find(|(domain, _, _)| domain == &group.domain)
            .and_then(|(_, _, updated)| *updated);
        let annotations: HashMap<String, String> =
            build_surface_annotations(&group.records, annotation_context)
                .into_iter()
                .collect();
        let annotations = (!annotations.is_empty()).then_some(annotations);
        // The ONE family table (mulch-1c32): prime differs from
        // search/query on exactly two axes — annotations and
        // `--full || --verbose`.
        sections.push(mulch::render::render_section(
            output_format,
            registry,
            &group.domain,
            &group.records,
            last_updated,
            annotations.as_ref(),
            args.full || opts.verbose,
            now,
        ));
    }

    let mut output = if scoped_empty {
        mulch::prime_format::prime_output_empty(output_format, NO_FILE_MATCH)
    } else {
        prime_output(output_format, &sections)
    };
    if dropped_count > 0 {
        output.push_str("\n\n");
        output.push_str(&mulch::budget::format_budget_summary(
            dropped_count,
            dropped_domain_count,
        ));
    }
    if output_format != mulch::render::Format::Plain {
        let reminder = session_close(output_format, session_close_config);
        if !reminder.is_empty() {
            output.push_str("\n\n");
            output.push_str(&reminder);
        }
    }
    Ok(Value::String(output))
}

/// The empty-scope message of a `--files`/`--context` run that matched
/// nothing in a store that has records (mulch-a303). The Quick
/// Reference and the record-type table still ride along.
const NO_FILE_MATCH: &str = "No records match the given files.";

/// Whether ANY configured domain holds at least one record (mulch-a303)
/// — the store-level half of the scoped-empty message, read only when
/// the scope already matched nothing. A read failure in an unrelated
/// domain must not turn a no-match into an error, so it counts as no
/// records.
fn store_has_records(store: &StoreFiles, allow_unknown: bool) -> bool {
    for domain in store.domains() {
        if store
            .read_view(&domain, allow_unknown)
            .is_ok_and(|records| !records.is_empty())
        {
            return true;
        }
    }
    false
}

/// `shouldAutoFlipToManifest`: strict `>` on both thresholds.
fn should_auto_flip_to_manifest(total_records: usize, total_domains: usize) -> bool {
    total_records > 100 || total_domains > 5
}

/// The json/plain error surface of the guard clauses (the handled
/// failure's envelope already carries the unprefixed sentence).
fn prime_error(_json_mode: bool, message: &str) -> Failure {
    Failure::error_line("prime", message)
}

/// The `--files` paths: every occurrence splits on commas, empty
/// items drop ([`comma_list`]). One path per occurrence stays the law
/// — extra space-separated values are positionals (mulch-d9b8).
fn file_paths(files: &[String]) -> Vec<String> {
    files.iter().flat_map(|list| comma_list(list)).collect()
}

/// The hint for a requested or excluded name that cannot be a domain
/// (mulch-d9b8): a file path belongs in --files, not in a domain
/// slot. The scope seam passes it to the one verdict constructor as
/// the not-a-name hint.
fn not_a_domain_hint(domain: &str) -> String {
    format!(
        "\"{domain}\" is not a domain name. A file path belongs in --files: one path per flag \
         (--files a --files b), or comma-separated (--files a,b)."
    )
}

/// `computeTypeCounts`: first-seen type order (a missing type
/// counts under the literal `undefined` key).
fn type_counts(records: &[Value]) -> Vec<(String, u64)> {
    let mut counts = mulch::Counter::seeded(&[]);
    for record in records {
        counts.bump_field(record.get("type"));
    }
    match counts.to_distribution() {
        Value::Object(map) => map
            .into_iter()
            .filter_map(|(name, count)| count.as_u64().map(|count| (name, count)))
            .collect(),
        _ => Vec::new(),
    }
}

/// The governance thresholds with the reference defaults backfilled.
fn effective_governance(config: &Config) -> Governance {
    config.effective_governance()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_flip_is_strict_greater() {
        assert!(!should_auto_flip_to_manifest(100, 5));
        assert!(should_auto_flip_to_manifest(101, 1));
        assert!(should_auto_flip_to_manifest(1, 6));
    }

    /// `--files` paths split on commas per occurrence and drop empty
    /// items (mulch-d9b8).
    #[test]
    fn file_paths_split_every_occurrence() {
        assert_eq!(
            file_paths(&["src/lib.rs,docs/a.md".to_string(), "x.rs,".to_string()]),
            ["src/lib.rs", "docs/a.md", "x.rs"]
        );
    }

    /// The not-a-domain hint names the `--files` syntax (mulch-d9b8);
    /// the verdict constructor composes it with the shared sentence
    /// (mulch-726f).
    #[test]
    fn not_a_domain_hint_names_the_file_flag() {
        assert_eq!(
            not_a_domain_hint("src/roster.py"),
            "\"src/roster.py\" is not a domain name. A file path belongs in --files: one path \
             per flag (--files a --files b), or comma-separated (--files a,b)."
        );
    }
}
