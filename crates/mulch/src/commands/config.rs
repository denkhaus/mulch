//! `mulch config` — the read/write surface over
//! `.mulch/mulch.config.yaml` (mulch-176f). Reference:
//! commands/config.ts (ml 0.10.7), probed live 2026-10-26
//! (/tmp/opencode/sprint54A).
//!
//! Channel contract (probe-pinned): `schema` and `show` print their
//! JSON documents on STDOUT unconditionally — `--json` and `--quiet`
//! change nothing (the reference writes through `process.stdout`
//! directly, config.ts:18/40/58); `set`/`unset` succeed SILENTLY.
//! Every handled error is the bare message on STDERR with exit 1 in
//! BOTH plain and json mode — the catch writes `err.message` and
//! never builds an envelope (config.ts:35/75/93), so this module's
//! [`plain_failure`] renders the message itself in json mode.
//!
//! The write path (`set`/`unset`) re-reads, mutates, validates, and
//! atomically rewrites the document through the LIB's
//! `mulch::config_document` seam (mulch-ebd7): the reference's
//! `readConfig` → `setAtPath`/`unsetAtPath` → AJV → `yaml.dump`
//! pipeline over plain JS objects lives THERE now — this channel
//! keeps flags, the store gate, the lock, and the failure wordings.
//! The lib's [`mulch::Config`] is the store's TYPED view (its
//! `to_yaml` re-orders canonically) and is deliberately NOT used
//! here.

use std::path::{Path, PathBuf};

use mulch::config_document::{
    dump_yaml, normalize_yaml_numbers, read_effective, schema, set_at_path, split_path,
    unset_at_path, validate_node, validate_path_in_schema, walk_config, walk_schema_default,
    yaml_to_json,
};
use serde_norway::Mapping;

use crate::cli::{ConfigSub, GlobalOpts};
use crate::output::{Failure, print_json};

/// Runs `config` (all four subcommands; the subcommand surface lives
/// in `cli.rs` with the other clap types — reference commander tree,
/// config.ts:11-97, clap wording for help/errors is the documented
/// deviation family, README DEVIATIONS).
pub(crate) fn run(opts: &GlobalOpts, sub: &ConfigSub) -> Result<(), Failure> {
    match sub {
        ConfigSub::Schema => {
            // Raw stdout, one trailing newline, no gates (config.ts:18).
            #[allow(clippy::print_stdout, reason = "rendering is this command's job")]
            {
                print!("{}", mulch::config_document::fixture());
            }
            Ok(())
        }
        ConfigSub::Show { path } => show(opts, path.as_deref()),
        ConfigSub::Set { path, value } => set(opts, path, value),
        ConfigSub::Unset { path } => unset(opts, path),
    }
}

// ---- the error-wording renders (the channel's language, mulch-da4e:
// the lib owns the verdicts, the channel owns the sentences — the
// lib-side justification was stale post-ADR-0008) ----

/// Renders the read failure at the reference's two wordings (the
/// in-lock re-read reuses readConfig's own wording — no caller
/// suffix; the `_in_lock` parameter died with the seam fold).
fn render_read_error(source: &mulch::config_document::ConfigReadError) -> String {
    match source {
        mulch::config_document::ConfigReadError::Missing => {
            "No .mulch/ directory found. Run `mulch init` to set up this project.".into()
        }
        mulch::config_document::ConfigReadError::Parse(message) => message.clone(),
    }
}

/// Renders `formatAjvError` (config.ts:278-283): `  - <path>:
/// <message>[ (<title>)]` — `<root>` for the root path, and NO title
/// for root errors (`lookupSchemaMeta("")` short-circuits).
fn render_schema_error(error: &mulch::config_document::SchemaError) -> String {
    let path = if error.path.is_empty() {
        "<root>"
    } else {
        &error.path
    };
    let title = mulch::config_document::lookup_schema_meta(&error.path)
        .map_or_else(String::new, |title| format!(" ({title})"));
    format!("  - {path}: {}{title}", error.message)
}

// ---- the shared no-envelope error law ----

/// The config error shape: the bare message on stderr, exit 1, in
/// BOTH modes (the reference's catch prints `err.message`; json mode
/// gets no envelope, config.ts:35/75/93). In json mode the message is
/// rendered here and `rendered` silences the dispatcher.
fn plain_failure(opts: &GlobalOpts, message: impl Into<String>) -> Failure {
    let message = message.into();
    if opts.json {
        #[allow(clippy::print_stderr, reason = "error rendering is the CLI boundary")]
        {
            eprintln!("{message}");
        }
        return Failure::rendered_exit("config");
    }
    // Plain-only law: the json arm above returns rendered, so the
    // envelope here is never rendered (its content is inert; the
    // divergent ctor supplies the stderr channel).
    Failure::divergent("config", message.clone(), message)
}

// ---- config show ----

/// `config show`: the effective config as JSON, or one knob with the
/// schema-default fallback (config.ts:21-59).
fn show(opts: &GlobalOpts, path: Option<&str>) -> Result<(), Failure> {
    let effective = read_effective(&config_path()?)
        .map_err(|source| plain_failure(opts, render_read_error(&source)))?;
    let json = yaml_to_json(&serde_norway::Value::Mapping(effective));
    let Some(path) = path else {
        print_json(&json, false);
        return Ok(());
    };
    let segments = split_path(path);
    if segments.is_empty() {
        return Err(plain_failure(opts, "--path must not be empty."));
    }
    let value = match walk_config(&json, &segments) {
        Some(found) => Some(found.clone()),
        None => walk_schema_default(&segments),
    };
    match value {
        Some(value) => {
            print_json(&value, false);
            Ok(())
        }
        None => Err(plain_failure(
            opts,
            format!("Path '{path}' not found in config and has no schema default."),
        )),
    }
}

// ---- config set / config unset ----

/// The set/unset mutation cycle, composed ONCE (mulch-da4e's rider):
/// the writer lock, the effective re-read, the caller's mutation (its
/// bool = "the document changed" — unset's never-set path is a silent
/// no-op that skips the rewrite), the schema re-validation, and the
/// atomic rewrite. The channel keeps the gates and the wordings.
fn mutate_document(
    opts: &GlobalOpts,
    config_path: &Path,
    verb: &str,
    mutate: impl FnOnce(&mut Mapping) -> bool,
) -> Result<(), Failure> {
    let _writer_lock = lock_store(opts, config_path)?;
    let mut doc = read_effective(config_path)
        .map_err(|source| plain_failure(opts, render_read_error(&source)))?;
    if !mutate(&mut doc) {
        return Ok(());
    }
    validate_mutation(opts, &doc, verb)?;
    mulch::atomic_write(config_path, dump_yaml(&doc).as_bytes())
        .map_err(|source| plain_failure(opts, format!("writing config: {source}")))?;
    Ok(())
}

/// `config set` (config.ts:61-78, 99-140): empty-path gate, store
/// gate, schema-path gate, value YAML parse, then the locked
/// read→mutate→validate→write cycle.
fn set(opts: &GlobalOpts, path: &str, value: &str) -> Result<(), Failure> {
    let segments = split_path(path);
    if segments.is_empty() {
        return Err(plain_failure(opts, "<path> must not be empty."));
    }
    let config_path = store_gate(opts, "set")?;
    validate_path_in_schema(&segments).map_err(|message| plain_failure(opts, message))?;
    let parsed: serde_norway::Value = serde_norway::from_str(value)
        .map_err(|source| plain_failure(opts, format!("Invalid YAML for <value>: {source}")))?;
    let parsed = normalize_yaml_numbers(parsed);

    mutate_document(opts, &config_path, "set", |doc| {
        set_at_path(doc, &segments, parsed);
        true
    })
}

/// `config unset` (config.ts:80-96, 142-178): the same gates, then the
/// locked read→remove→validate→write cycle. A never-set path is a
/// SILENT no-op — the file is not rewritten (probe-pinned).
fn unset(opts: &GlobalOpts, path: &str) -> Result<(), Failure> {
    let segments = split_path(path);
    if segments.is_empty() {
        return Err(plain_failure(opts, "<path> must not be empty."));
    }
    let config_path = store_gate(opts, "unset")?;
    validate_path_in_schema(&segments).map_err(|message| plain_failure(opts, message))?;

    mutate_document(opts, &config_path, "unset", |doc| {
        unset_at_path(doc, &segments)
    })
}

/// The set/unset store gate: the config FILE must exist (the
/// reference checks `existsSync(configPath)`, config.ts:106/149) — a
/// `.mulch/` without a config fails the same way as no `.mulch/` at
/// all. The trailing clause promotes this binary (the reference
/// itself already says `mulch init` here; its `ml config set` becomes
/// `mulch config set` under the promote law).
fn store_gate(opts: &GlobalOpts, verb: &str) -> Result<PathBuf, Failure> {
    let config_path = current_dir_config()?;
    if config_path.is_file() {
        return Ok(config_path);
    }
    Err(plain_failure(
        opts,
        format!(
            "No .mulch/ directory found. Run `mulch init` to set up this project before `mulch config {verb}`."
        ),
    ))
}

/// The config path under the process cwd (the port's store law — no
/// worktree redirection, like every other command here). A cwd
/// failure rides the shared [`crate::commands::store::cwd`] law.
fn current_dir_config() -> Result<PathBuf, Failure> {
    let cwd = crate::commands::store::cwd("config")?;
    Ok(cwd.join(".mulch").join("mulch.config.yaml"))
}

/// `config show`'s config path (same law, the show error wording).
fn config_path() -> Result<PathBuf, Failure> {
    let cwd = crate::commands::store::cwd("config")?;
    Ok(cwd.join(".mulch").join("mulch.config.yaml"))
}

/// Acquires the store writer lock for a mutation cycle. The reference
/// locks `<config>.lock` (an `O_CREAT | O_EXCL` lockfile); the port's
/// kernel-owned store-wide `.mulch/.lock` is the documented deviation
/// that already covers config mutations (README DEVIATIONS, mulch-228d).
fn lock_store(opts: &GlobalOpts, config_path: &Path) -> Result<mulch::lock::WriterLock, Failure> {
    let store_root = config_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    mulch::lock::WriterLock::acquire(&store_root)
        .map_err(|source| plain_failure(opts, crate::output::chain_message(&source)))
}

// ---- readConfig (utils/config.ts:252-277) ----

// ---- the validator (config.ts:129-135, 167-173, 278-315) ----

/// Validates the post-mutation document against the pinned schema
/// (an AJV subset: type/enum/minimum/maximum/required/properties/
/// additionalProperties/items — every keyword the schema uses) and
/// renders the reference's error block on failure. Error order:
/// type, then enum/bounds, then (for objects) required, properties
/// in schema order, additionalProperties in instance order — the
/// traversal AJV's allErrors walk produced in the probes.
fn validate_mutation(opts: &GlobalOpts, doc: &Mapping, verb: &str) -> Result<(), Failure> {
    let json = yaml_to_json(&serde_norway::Value::Mapping(doc.clone()));
    let mut errors = Vec::new();
    validate_node(schema(), &json, "", &mut errors);
    if errors.is_empty() {
        return Ok(());
    }
    let lines: Vec<String> = errors.iter().map(render_schema_error).collect();
    Err(plain_failure(
        opts,
        format!("Invalid config after {verb}:\n{}", lines.join("\n")),
    ))
}

#[cfg(test)]
mod tests {
    use serde_norway::Mapping;

    use super::*;

    #[test]
    fn unset_at_path_prunes_and_stops_at_required() {
        // prime.tier_weights.star: unset prunes tier_weights AND prime.
        let mut doc = Mapping::new();
        set_at_path(
            &mut doc,
            &split_path("prime.tier_weights.star"),
            serde_norway::Value::from(5),
        );
        assert!(unset_at_path(
            &mut doc,
            &split_path("prime.tier_weights.star")
        ));
        assert!(
            doc.get(serde_norway::Value::String("prime".into()))
                .is_none(),
            "prime pruned"
        );

        // governance.max_entries is required in governance: the leaf
        // removes but the parent stays (the VALIDATOR then rejects —
        // pinned in the mutation table below).
        let dir = scratch_init_store("cfg-unset-req");
        let config_path = dir.join(".mulch").join("mulch.config.yaml");
        let mut doc = read_effective(&config_path).expect("reads");
        assert!(unset_at_path(
            &mut doc,
            &split_path("governance.max_entries")
        ));
        assert!(
            doc.get(serde_norway::Value::String("governance".into()))
                .is_some(),
            "required parent kept"
        );
        let mut errors = Vec::new();
        let json = mulch::config_document::yaml_to_json(&serde_norway::Value::Mapping(doc));
        mulch::config_document::validate_node(
            mulch::config_document::schema(),
            &json,
            "",
            &mut errors,
        );
        assert_eq!(
            errors.iter().map(render_schema_error).collect::<Vec<_>>(),
            ["  - /governance: must have required property 'max_entries' (Governance limits)"]
        );
        std::fs::remove_dir_all(&dir).ok();

        // never-set and non-object-intermediate paths are misses.
        let mut doc = Mapping::new();
        set_at_path(
            &mut doc,
            &split_path("search.boost_factor"),
            serde_norway::Value::from(0.5),
        );
        assert!(!unset_at_path(
            &mut doc,
            &split_path("decay.anchor_validity.threshold")
        ));
        assert!(!unset_at_path(
            &mut doc,
            &split_path("search.boost_factor.deep")
        ));
        assert!(
            doc.get(serde_norway::Value::String("search".into()))
                .is_some(),
            "a miss never touches the document"
        );
    }

    #[test]
    fn validator_renders_the_probed_error_lines() {
        let check = |set_path: &str, value: serde_json::Value, expected: &[&str]| {
            let mut doc = Mapping::new();
            // The backfilled blocks every real mutation validates
            // against (readConfig already applied them) — BEFORE the
            // set, which may overwrite one of them.
            doc.insert(
                serde_norway::Value::String("version".into()),
                serde_norway::Value::String("1".into()),
            );
            doc.insert(
                serde_norway::Value::String("domains".into()),
                serde_norway::Value::Mapping(Mapping::new()),
            );
            doc.insert(
                serde_norway::Value::String("governance".into()),
                serde_norway::to_value(serde_json::json!({
                    "max_entries": 100, "warn_entries": 150, "hard_limit": 200
                }))
                .expect("serializes"),
            );
            doc.insert(
                serde_norway::Value::String("classification_defaults".into()),
                serde_norway::to_value(serde_json::json!({
                    "shelf_life": {"tactical": 14, "observational": 30}
                }))
                .expect("serializes"),
            );
            set_at_path(
                &mut doc,
                &split_path(set_path),
                serde_norway::to_value(&value).expect("serializes"),
            );
            let json = mulch::config_document::yaml_to_json(&serde_norway::Value::Mapping(doc));
            let mut errors = Vec::new();
            mulch::config_document::validate_node(
                mulch::config_document::schema(),
                &json,
                "",
                &mut errors,
            );
            let lines: Vec<String> = errors.iter().map(render_schema_error).collect();
            assert_eq!(lines, expected, "set {set_path} = {value}");
        };

        check("governance.max_entries", serde_json::json!("abc"), &[
            "  - /governance/max_entries: must be integer (Soft target)",
        ]);
        check("governance.max_entries", serde_json::json!(0), &[
            "  - /governance/max_entries: must be >= 1 (Soft target)",
        ]);
        check("search.boost_factor", serde_json::json!(-1), &[
            "  - /search/boost_factor: must be >= 0 (Confirmation boost factor)",
        ]);
        check("prime.default_mode", serde_json::json!("bogus"), &[
            "  - /prime/default_mode: must be equal to one of the allowed values (Default prime mode)",
        ]);
        check("prime.session_close.style", serde_json::json!("bogus"), &[
            "  - /prime/session_close/style: must be equal to one of the allowed values (Preset style)",
        ]);
        check("governance", serde_json::json!(5), &[
            "  - /governance: must be object (Governance limits)",
        ]);
        check("search", serde_json::json!(5), &[
            "  - /search: must be object (Search tuning)",
        ]);
        check("domains.warren.allowed_types", serde_json::json!(5), &[
            "  - /domains/warren/allowed_types: must be array (Allowed record types)",
        ]);
        check("disabled_types", serde_json::json!(5), &[
            "  - /disabled_types: must be array (Disabled types)",
        ]);
        check("custom_types.hyp.required", serde_json::json!([1]), &[
            "  - /custom_types/hyp/required/0: must be string",
        ]);

        // required-at-root (unset version): `<root>`, no title.
        let doc = read_effective_scratch("version: '1'\ndomains: {}\n");
        let mut doc = doc;
        doc.shift_remove(serde_norway::Value::String("version".into()));
        let json = mulch::config_document::yaml_to_json(&serde_norway::Value::Mapping(doc));
        let mut errors = Vec::new();
        mulch::config_document::validate_node(
            mulch::config_document::schema(),
            &json,
            "",
            &mut errors,
        );
        assert_eq!(
            errors.iter().map(render_schema_error).collect::<Vec<_>>(),
            ["  - <root>: must have required property 'version'"]
        );
    }

    // ---- test scaffolding (the wording tables' fixtures, mulch-da4e) ----

    /// A scratch `.mulch` with a hand-written config body.
    fn scratch_config(tag: &str, config: &str) -> std::path::PathBuf {
        static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "mulch-config-{tag}-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join(".mulch")).expect("scratch store");
        std::fs::write(dir.join(".mulch").join("mulch.config.yaml"), config).expect("config");
        dir
    }

    /// The fresh-init template store (the probe's starting bytes).
    fn scratch_init_store(tag: &str) -> std::path::PathBuf {
        scratch_config(tag, include_str!("../../fixtures/init/mulch.config.yaml"))
    }

    /// readEffective over a scratch config body.
    fn read_effective_scratch(config: &str) -> Mapping {
        let dir = scratch_config("cfg-inline", config);
        let doc =
            read_effective(dir.join(".mulch").join("mulch.config.yaml").as_path()).expect("reads");
        std::fs::remove_dir_all(&dir).ok();
        doc
    }
}
