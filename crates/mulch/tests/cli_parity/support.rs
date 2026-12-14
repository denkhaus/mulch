//! The battery's shared harness (mulch-3e7c): temp dirs, store runs,
//! normalization helpers, the store fixtures, and the record-line
//! constants the fixtures use (ALPHA_ONE & friends) — every helper
//! lived in one flat file before; they moved here once, verbatim,
//! with `pub(crate)` visibility. ADR-0008: our binary, our pins.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Our binary under test.
pub(crate) fn mulch_bin() -> &'static str {
    env!("CARGO_BIN_EXE_mulch")
}

/// One captured run.
#[derive(Debug)]
pub(crate) struct Run {
    pub(crate) code:   i32,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

pub(crate) fn run_in(dir: &Path, program: &Path, args: &[&str]) -> Run {
    let output: Output = Command::new(program)
        .args(args)
        .current_dir(dir)
        .output()
        .expect("spawn");
    Run {
        code:   output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

#[path = "../common/mod.rs"]
mod common;

pub(crate) use common::TempDir;

/// A runtime-relative RFC3339 stamp `days`+12h in the past (hours
/// units, the Timestamp-arithmetic precedent below). The half-day
/// margin keeps `Math.floor(age)` at exactly `days` for the whole
/// test run — fixed calendar stamps aged past the 14-day tactical
/// shelf and rotted four byte pins in six weeks (mulch-81ab: a
/// "28d ago" compact pin rendered "74d ago", audit's one-stale
/// fixture grew nine more stale records, doctor --fix pruned
/// fixtures it used to keep).
pub(crate) fn days_ago_stamp(days: i64) -> String {
    (jiff::Timestamp::now() - jiff::Span::new().hours(days * 24 + 12)).to_string()
}

/// Deterministic git in a fixture dir: fixed identity and dates, the
/// stdout captured (callers that ignore it stay statement-calls).
pub(crate) fn run_git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_DATE", "2026-10-23T10:00:00 +0000")
        .env("GIT_COMMITTER_DATE", "2026-10-23T10:00:00 +0000")
        .output()
        .expect("spawn git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// A git repo with the seed store committed as the first commit c0
/// (`git diff HEAD~1` fails there, staged/unstaged still collect —
/// the diff battery's corner). The TempDir guard rides along; the
/// returned path is a clone so use of it keeps the guard alive.
pub(crate) fn git_repo(
    tag: &str,
    config: Option<&str>,
    domains: &[(&str, &str)],
) -> (TempDir, PathBuf) {
    let ours = seeded_store(tag, config, domains, &[]);
    run_git(&ours.0, &["init", "-q"]);
    run_git(&ours.0, &["config", "user.email", "t@example.io"]);
    run_git(&ours.0, &["config", "user.name", "Twin"]);
    run_git(&ours.0, &["add", "-A"]);
    run_git(&ours.0, &["commit", "-qm", "c0"]);
    let path = ours.0.clone();
    (ours, path)
}

/// Replaces volatile ISO timestamps with a stable marker.
pub(crate) fn normalize(text: &str) -> String {
    regex_free_iso(text)
}

fn regex_free_iso(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'2'
            && i + 24 <= bytes.len()
            && bytes[i + 1] == b'0'
            && looks_like_iso(&text[i..i + 24])
        {
            out.push_str("<TS>");
            i += 24;
        } else {
            out.push(char::from(bytes[i]));
            i += 1;
        }
    }
    out
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ` shape check.
fn looks_like_iso(window: &str) -> bool {
    let b = window.as_bytes();
    b[4] == b'-'
        && b[7] == b'-'
        && (b[10] == b'T' || b[10] == b't')
        && b[13] == b':'
        && b[16] == b':'
        && b[19] == b'.'
        && b[23] == b'Z'
}

/// Read a store file's bytes as a lossy string.
pub(crate) fn read_store_file(dir: &Path, relative: &str) -> String {
    String::from_utf8_lossy(
        &std::fs::read(dir.join(".mulch").join(relative)).expect("store file exists"),
    )
    .into_owned()
}

/// The `recorded_at` value inside a freshly written domain file.
pub(crate) fn recent_timestamp(file: &Path) -> String {
    let text = std::fs::read_to_string(file).expect("domain file");
    let start = text
        .find("\"recorded_at\":\"")
        .expect("recorded_at present")
        + 15;
    let rest = &text[start..];
    rest[..24].to_string()
}

// ---- sprint 15 (mulch-7ac9): doctor duplicates + divergent ids ----

/// Shared store fixture: our `mulch init` + one base pattern p1.
pub(crate) fn duration_fixture(dir: &Path) {
    let bin = Path::new(mulch_bin());
    let _ = run_in(dir, bin, &["init"]);
    let _ = run_in(dir, bin, &[
        "record",
        "dev",
        "--type",
        "pattern",
        "--name",
        "p1",
        "--description",
        "d1",
    ]);
}

/// The record id of pattern name "p" (the format contract's sha256 rule).
pub(crate) fn pattern_p_id() -> String {
    use std::fmt::Write as _;

    use sha2::{Digest as _, Sha256};
    let digest = Sha256::digest(b"pattern:p");
    let mut hex = String::new();
    for byte in digest.iter().take(3) {
        let _ = write!(hex, "{byte:02x}");
    }
    format!("mx-{hex}")
}

// ---- sprint 2 (mulch-fdd0): add / record / edit / outcome ----

/// Normalizes recorded_at timestamps for line comparison.
pub(crate) fn normalize_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' && text[i..].starts_with("\"recorded_at\":\"") {
            out.push_str("\"recorded_at\":\"<TS>\"");
            let mut j = i + 15;
            while j < bytes.len() && bytes[j] != b'"' {
                j += 1;
            }
            i = j + 1;
        } else {
            out.push(char::from(bytes[i]));
            i += 1;
        }
    }
    out
}

/// A deterministic store written by hand (fixed timestamps) so byte
/// comparisons are meaningful.
pub(crate) fn write_seed(dir: &Path, domains: &[(&str, &str)]) {
    use std::fmt::Write as _;
    let store = dir.join(".mulch");
    std::fs::create_dir_all(store.join("expertise")).expect("store dirs");
    let mut config = String::from("version: '1'\ndomains:\n");
    for (domain, _) in domains {
        let _ = writeln!(config, "  {domain}: {{}}");
    }
    config.push_str(CONFIG_TAIL);
    std::fs::write(store.join("mulch.config.yaml"), config).expect("config");
    for (domain, body) in domains {
        std::fs::write(
            store.join("expertise").join(format!("{domain}.jsonl")),
            body,
        )
        .expect("domain file");
    }
}

pub(crate) const ALPHA_ONE: &str = "{\"type\":\"pattern\",\"classification\":\"tactical\",\"recorded_at\":\"2026-10-03T20:47:57.690Z\",\"name\":\"Alpha One\",\"description\":\"first alpha pattern\",\"id\":\"mx-1bb21d\"}";

pub(crate) const ALPHA_TWO: &str = "{\"type\":\"pattern\",\"classification\":\"tactical\",\"recorded_at\":\"2026-10-03T20:47:58.050Z\",\"name\":\"Alpha Two\",\"description\":\"second alpha pattern\",\"id\":\"mx-c7129f\"}";

/// The canonical config tail (governance + shelf life — format contract).
/// Every mutating config rewrite backfills it, in this byte order.
pub(crate) const CONFIG_TAIL: &str = "governance:\n  max_entries: 100\n  warn_entries: 150\n  hard_limit: 200\nclassification_defaults:\n  shelf_life:\n    tactical: 14\n    observational: 30\n";

/// A second beta record (fixed timestamp) for cross-domain cases.
pub(crate) const BETA_ONE_LINE: &str = "{\"type\":\"pattern\",\"classification\":\"tactical\",\"recorded_at\":\"2026-10-03T20:47:58.427Z\",\"name\":\"Beta One\",\"description\":\"first beta pattern\",\"id\":\"mx-3242b5\"}";

/// A physical line that is not valid JSON.
pub(crate) const MALFORMED_LINE: &str = "{\"type\":\"pattern\", BAD";

/// A record whose type is not in the payload registry.
pub(crate) const UNKNOWN_TYPE_LINE: &str = "{\"type\":\"zzzcustom\",\"classification\":\"tactical\",\"recorded_at\":\"2026-10-03T20:47:57.690Z\",\"name\":\"Odd\",\"id\":\"mx-zzz111\"}";

/// An archived variant of [`ALPHA_ONE`] (same id).
pub(crate) const ARCHIVED_ALPHA_ONE: &str = "{\"type\":\"pattern\",\"classification\":\"tactical\",\"recorded_at\":\"2026-10-03T20:47:57.690Z\",\"status\":\"archived\",\"name\":\"Old Alpha\",\"description\":\"archived alpha pattern\",\"id\":\"mx-1bb21d\"}";

/// A target domain that demands a field the alpha record lacks.
pub(crate) const REQUIRED_FIELDS_CONFIG: &str =
    "version: '1'\ndomains:\n  alpha: {}\n  beta:\n    required_fields:\n      - owner\n";

/// A target domain that admits only convention records.
pub(crate) const ALLOWED_TYPES_CONFIG: &str =
    "version: '1'\ndomains:\n  alpha: {}\n  beta:\n    allowed_types:\n      - convention\n";

/// A convention record whose `content` is 80 chars (summary window 60).
pub(crate) fn long_convention_line() -> String {
    format!(
        "{{\"type\":\"convention\",\"classification\":\"tactical\",\"recorded_at\":\"2026-10-03T20:47:57.690Z\",\"content\":\"{}\",\"id\":\"mx-1bb21d\"}}",
        "C".repeat(80)
    )
}

/// The truncated form of [`long_convention_line`]'s summary.
pub(crate) fn truncated_summary() -> String {
    format!("{}...", "C".repeat(60))
}

/// [`write_seed`] with a caller-supplied config body.
pub(crate) fn write_seed_with_config(dir: &Path, config: &str, domains: &[(&str, &str)]) {
    let store = dir.join(".mulch");
    std::fs::create_dir_all(store.join("expertise")).expect("store dirs");
    std::fs::write(store.join("mulch.config.yaml"), config).expect("config");
    for (domain, body) in domains {
        std::fs::write(
            store.join("expertise").join(format!("{domain}.jsonl")),
            body,
        )
        .expect("domain file");
    }
}

/// Writes an expertise file the config does not register (orphan).
pub(crate) fn write_orphan(dir: &Path, name: &str, body: &str) {
    std::fs::write(dir.join(".mulch").join("expertise").join(name), body).expect("orphan file");
}

/// Twin stores seeded identically (`None` = the default seed config).
/// The seeded store fixture (ADR-0008: the battery runs OUR binary
/// only — the twin/reference side is gone; the old `twin_seeded`
/// built both via plain file writes).
pub(crate) fn seeded_store(
    tag: &str,
    config: Option<&str>,
    domains: &[(&str, &str)],
    orphans: &[(&str, &str)],
) -> TempDir {
    let ours = TempDir::new(tag);
    match config {
        Some(config) => write_seed_with_config(&ours.0, config, domains),
        None => write_seed(&ours.0, domains),
    }
    for (name, body) in orphans {
        write_orphan(&ours.0, name, body);
    }
    ours
}

/// Folds the temp root so messages carrying absolute paths compare.
pub(crate) fn normalize_dir(text: &str, dir: &Path) -> String {
    text.replace(&dir.display().to_string(), "<DIR>")
}

/// Builds the pretty-printed error envelope literal our json pins
/// compare against (two-space indent, trailing newline).
pub(crate) fn error_envelope(command: &str, error: &str) -> String {
    format!(
        "{{\n  \"success\": false,\n  \"command\": \"{command}\",\n  \"error\": \"{}\"\n}}\n",
        error.replace('"', "\\\"")
    )
}

/// Masks `recorded_at` values: twin fixtures record `now` microseconds
/// apart, and the final stores otherwise match byte-for-byte.
pub(crate) fn mask_timestamps(text: &str) -> String {
    const KEY: &str = "\"recorded_at\":\"";
    let mut out = String::new();
    let mut rest = text;
    while let Some(pos) = rest.find(KEY) {
        let value_start = pos + KEY.len();
        out.push_str(&rest[..value_start]);
        rest = &rest[value_start..];
        let end = rest.find('"').expect("timestamp end");
        out.push_str("<TS>");
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// The sprint-19 pathological fixture: a comment line
/// (jsonl-integrity), a legacy singular `outcome`, a stale-valid
/// record, a stale AND schema-invalid record, and a fresh valid one —
/// all four repair passes fire in check order. Timestamps derive from
/// the runtime clock (stale a full day past the 14-day tactical
/// shelf; fresh a full day inside it).
pub(crate) fn repair_fixture(dir: &Path) {
    let now = jiff::Timestamp::now();
    let stale_at = (now - jiff::Span::new().hours(40 * 24)).to_string();
    let fresh_at = (now - jiff::Span::new().hours(24)).to_string();
    let _ = run_in(dir, Path::new(mulch_bin()), &["init"]);
    let _ = run_in(dir, Path::new(mulch_bin()), &["add", "dev"]);
    let store = [
        "# archived banner".to_string(),
        format!(
            r#"{{"type":"pattern","name":"stale-valid","description":"d","classification":"tactical","recorded_at":"{stale_at}"}}"#
        ),
        // stale AND invalid (no payload fields): the schema pass must
        // claim it (Removed), never the stale pass (Pruned).
        format!(
            r#"{{"type":"pattern","classification":"tactical","recorded_at":"{stale_at}"}}"#
        ),
        format!(
            r#"{{"type":"pattern","name":"legacy","description":"d","classification":"tactical","recorded_at":"{fresh_at}","outcome":{{"status":"success","duration":5}}}}"#
        ),
    ]
    .join("\n")
        + "\n";
    std::fs::create_dir_all(dir.join(".mulch/expertise")).expect("expertise dir");
    std::fs::write(dir.join(".mulch/expertise/dev.jsonl"), store).expect("dev store");
}

/// A crafted store with one record per legacy `outcome` value shape:
/// number, string, null, array, empty object, proper object (control)
/// — plus one mid-object `outcome` key to pin the trailing position
/// of the migrated `outcomes` array through the strict-read rewrite.
/// One fresh-side timestamp for every `odd_legacy_fixture` call in
/// the process: twin stores stay byte-identical (the same test's
/// ours/theirs fixtures must not differ by a now() race).
static LAST_ODD_LEGACY_AT: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub(crate) fn odd_legacy_fixture(dir: &Path) -> String {
    let _ = run_in(dir, Path::new(mulch_bin()), &["init"]);
    let _ = run_in(dir, Path::new(mulch_bin()), &["add", "probe"]);
    // fresh-side by a full day (the sprint-18 time-bomb rule: fixed
    // calendar dates cross the shelf boundary and flip the doctor
    // --fix expectation — this fixture's 2026-10-01 pin did on
    // 2026-10-16)
    let fresh_at = LAST_ODD_LEGACY_AT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get_or_insert_with(|| (jiff::Timestamp::now() - jiff::Span::new().hours(24)).to_string())
        .clone();
    let base = r#"{"type":"pattern","name":"{name}","description":"d","classification":"tactical","recorded_at":"{at}","id":"{id}","outcome":{outcome}}"#
        .replace("{at}", &fresh_at);
    let rows = [
        ("num", "mx-111111", "5"),
        ("str", "mx-222222", "\"x\""),
        ("nul", "mx-333333", "null"),
        ("arr", "mx-444444", "[1]"),
        ("emp", "mx-555555", "{}"),
        (
            "obj",
            "mx-666666",
            "{\"status\":\"success\",\"agent\":\"a\"}",
        ),
    ];
    let mut store = rows
        .iter()
        .map(|(name, id, outcome)| {
            base.replace("{name}", name)
                .replace("{id}", id)
                .replace("{outcome}", outcome)
        })
        .collect::<Vec<_>>();
    // mid-object outcome: the rewrite must append outcomes at the END
    store.push(
        r#"{"type":"pattern","outcome":{"status":"success"},"name":"mid","description":"d","classification":"tactical","recorded_at":"{at}","id":"mx-777777"}"#
            .replace("{at}", &fresh_at),
    );
    std::fs::create_dir_all(dir.join(".mulch/expertise")).expect("expertise dir");
    std::fs::write(
        dir.join(".mulch/expertise/probe.jsonl"),
        store.join("\n") + "\n",
    )
    .expect("probe store");
    fresh_at
}

/// One crafted store shared by the gate probes: five convention
/// records (one valid, one content-less, one with an extra field,
/// one with a wrong-typed payload, one with a legacy singular
/// outcome) plus a pattern. Returns marker → id (ids are content
/// hashes, identical in both stores) captured BEFORE the markers
/// are rewritten away.
pub(crate) fn craft_gate_store(dir: &Path) -> std::collections::HashMap<String, String> {
    let _ = run_in(dir, Path::new(mulch_bin()), &["init"]);
    let _ = run_in(dir, Path::new(mulch_bin()), &["add", "d"]);
    let _ = run_in(dir, Path::new(mulch_bin()), &["add", "d2"]);
    let _ = run_in(dir, Path::new(mulch_bin()), &[
        "record",
        "d",
        "--type",
        "convention",
        "--content",
        "ok body",
    ]);
    let _ = run_in(dir, Path::new(mulch_bin()), &[
        "record",
        "d",
        "--type",
        "convention",
        "--content",
        "contentless body",
    ]);
    let _ = run_in(dir, Path::new(mulch_bin()), &[
        "record",
        "d",
        "--type",
        "convention",
        "--content",
        "extra body",
    ]);
    let _ = run_in(dir, Path::new(mulch_bin()), &[
        "record",
        "d",
        "--type",
        "convention",
        "--content",
        "wrongtyped body",
    ]);
    let _ = run_in(dir, Path::new(mulch_bin()), &[
        "record",
        "d",
        "--type",
        "convention",
        "--content",
        "legacy body",
    ]);
    let _ = run_in(dir, Path::new(mulch_bin()), &[
        "record",
        "d",
        "--type",
        "pattern",
        "--name",
        "p",
        "--description",
        "pd",
    ]);
    // Capture the ids by content marker first (the markers are
    // rewritten away next); ids are content hashes, so both stores
    // agree.
    let path = dir.join(".mulch/expertise/d.jsonl");
    let text = std::fs::read_to_string(&path).expect("store file");
    let mut ids = std::collections::HashMap::new();
    for line in text.lines() {
        let record: serde_json::Value = serde_json::from_str(line).expect("json");
        if let Some(marker) = record["content"].as_str() {
            ids.insert(
                marker.to_string(),
                record["id"].as_str().expect("id").to_string(),
            );
        }
    }
    let mut lines = Vec::new();
    for line in text.lines() {
        let mut record: serde_json::Value = serde_json::from_str(line).expect("json");
        match record["content"].as_str() {
            Some("contentless body") => {
                record.as_object_mut().expect("obj").remove("content");
            }
            Some("extra body") => {
                record["bogus"] = serde_json::json!(1);
            }
            Some("wrongtyped body") => {
                record["content"] = serde_json::json!(5);
            }
            Some("legacy body") => {
                record["outcome"] = serde_json::json!({"status": "success"});
            }
            _ => {}
        }
        lines.push(serde_json::to_string(&record).expect("ser"));
    }
    std::fs::write(&path, lines.join("\n") + "\n").expect("write");
    ids
}

/// Writes a store whose config carries a custom governance block and
/// one domain per record count. Records are fresh foundational
/// patterns with distinct names (no stale/duplicates noise).
pub(crate) fn governance_fixture(dir: &Path, governance: &str, counts: &[(&str, usize)]) {
    use std::fmt::Write as _;

    let mut config = String::from("version: '1'\ndomains:\n");
    for (domain, _) in counts {
        let _ = writeln!(config, "  {domain}: {{}}");
    }
    config.push_str(governance);
    std::fs::create_dir_all(dir.join(".mulch/expertise")).expect("expertise dir");
    std::fs::write(dir.join(".mulch/mulch.config.yaml"), &config).expect("config");
    let now = jiff::Timestamp::now().to_string();
    for (domain, count) in counts {
        let lines: Vec<String> = (0..*count)
            .map(|i| {
                format!(
                    r#"{{"type":"pattern","name":"{domain}-p{i}","description":"d","classification":"foundational","recorded_at":"{now}"}}"#
                )
            })
            .collect();
        std::fs::write(
            dir.join(format!(".mulch/expertise/{domain}.jsonl")),
            lines.join("\n") + "\n",
        )
        .expect("domain store");
    }
}

/// Redacts the parser-text tail of a hook's mutation-ignored warning
/// (`printed non-JSON on stdout (mutation ignored): <parser text>`):
/// the LAW bytes are the prefix; the tail is runtime vocabulary
/// (Bun/Node/serde each word their own parse errors — mulch-5708).
pub(crate) fn normalize_hook_parse_warning(text: &str) -> String {
    text.lines()
        .map(|line| {
            if let Some(index) = line.find("(mutation ignored): ") {
                let mut cut = String::from(&line[..index]);
                cut.push_str("(mutation ignored): <parser text>");
                cut
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The hook's stdin capture (written by `cat > hook-stdin.txt` into
/// the store's cwd during the run); `None` when the hook never fired.
pub(crate) fn hook_stdin(dir: &Path) -> Option<String> {
    std::fs::read_to_string(dir.join("hook-stdin.txt")).ok()
}

/// The config file's text, for domain side-effect pins.
fn config_text(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(".mulch").join("mulch.config.yaml"))
        .expect("init wrote a config")
}

/// Whether the store registered a domain (its `domains:` mapping
/// carries a bare `{}` row).
pub(crate) fn has_domain(dir: &Path, domain: &str) -> bool {
    config_text(dir).contains(&format!("\n  {domain}: {{}}"))
}

/// One captured run with piped stdin (the `--stdin`
/// surface).
pub(crate) fn run_stdin(dir: &Path, program: &Path, args: &[&str], input: &str) -> Run {
    use std::io::Write as _;
    let mut child = Command::new(program)
        .args(args)
        .current_dir(dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn stdin run");
    child
        .stdin
        .as_mut()
        .expect("stdin pipe")
        .write_all(input.as_bytes())
        .expect("write stdin");
    let output = child.wait_with_output().expect("wait stdin run");
    Run {
        code:   output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

/// Reads a store file when it exists, empty text otherwise (failed
/// record paths never write).
pub(crate) fn read_store_text_or_empty(dir: &Path, relative: &str) -> String {
    std::fs::read(dir.join(".mulch").join(relative)).map_or_else(
        |_| String::new(),
        |bytes| String::from_utf8_lossy(&bytes).into_owned(),
    )
}
