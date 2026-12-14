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
    dump_yaml, normalize_yaml_numbers, read_effective, render_read_error, render_schema_error,
    schema, set_at_path, split_path, unset_at_path, validate_node, validate_path_in_schema,
    walk_config, walk_schema_default, yaml_to_json,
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

    let _writer_lock = lock_store(opts, &config_path)?;
    let mut doc = read_effective(&config_path)
        .map_err(|source| plain_failure(opts, render_read_error(&source)))?;
    set_at_path(&mut doc, &segments, parsed);
    validate_mutation(opts, &doc, "set")?;
    mulch::atomic_write(&config_path, dump_yaml(&doc).as_bytes())
        .map_err(|source| plain_failure(opts, format!("writing config: {source}")))?;
    Ok(())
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

    let _writer_lock = lock_store(opts, &config_path)?;
    let mut doc = read_effective(&config_path)
        .map_err(|source| plain_failure(opts, render_read_error(&source)))?;
    if !unset_at_path(&mut doc, &segments) {
        return Ok(());
    }
    validate_mutation(opts, &doc, "unset")?;
    mulch::atomic_write(&config_path, dump_yaml(&doc).as_bytes())
        .map_err(|source| plain_failure(opts, format!("writing config: {source}")))?;
    Ok(())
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
