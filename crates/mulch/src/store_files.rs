//! The filesystem-facing half of a `.mulch/` store: discovery, config
//! The soft-archive family lives in archive.rs beside this file
//! (mulch-ad74: the FILE split, one `impl StoreFiles` across both).
//!
//! mutations, and the explicit read/write policies the commands declare.
//!
//! Read policies (reference semantics):
//! - Lenient (documented policy, not yet a type — mulch-00aa): status/
//!   validate/doctor: malformed lines and unregistered types are findings, not
//!   failures.
//! - Strict — every mutating command: unparsable lines and unregistered types
//!   are typed errors *before* any write (reference `readExpertiseFile`).
//!
//! Write policies:
//! - [`StoreFiles::rewrite_domain`] — compact canonical re-serialization with
//!   id generation (reference `writeExpertiseFile`); an empty record set leaves
//!   a 0-byte file.
//! - [`StoreFiles::append_domain_line`] — append verbatim, existing bytes
//!   preserved.
//! - [`StoreFiles::rewrite_domain_text`] — replace a domain file's bytes
//!   verbatim, for the line-preserving repair passes that rebuild the body
//!   themselves (ADR-0004).
//! - [`StoreFiles::rewrite_archive`] / [`StoreFiles::archive_records`] — the
//!   soft-archive writes (reference `writeArchiveFile` / `archiveRecords`):
//!   banner + compact lines, no id assignment; an empty record set still writes
//!   the banner alone.
//! - [`StoreFiles::move_to_archive`] / [`StoreFiles::revive`] — the two-file
//!   transaction seam owning the live↔archive write ORDER (mulch-4cde);
//!   failures carry [`TransactionError`] naming the failed half.
//! - [`StoreFiles::write_config`] / [`StoreFiles::remove_domain`] — config
//!   writes always go through the canonical YAML serializer with defaults
//!   backfilled (`Config::to_yaml`), and domain removal keeps the config's
//!   domain order.
//!
//! Every one of those writes goes through the module's one atomic
//! temp+rename (`atomic_write`), so a lock-free reader — status, prime,
//! validate — never observes a half-written file.
//!
//! Read policies for domain TEXT (as opposed to parsed records):
//! - [`StoreFiles::read_domain_text`] — the raw body, `None` when the file is
//!   absent, an error on non-UTF-8 (ADR-0004).
//! - [`StoreFiles::read_lenient`] / [`StoreFiles::read_domain`] — parsed views,
//!   both treating a missing file as empty.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::config::{Config, walk_alias_chain};
use crate::error::{Error, Result};
use crate::records::{LenientLine, LineRecord, read_strict};
use crate::upsert::write_records;

mod archive;
pub use archive::TransactionError;

/// Where a store lookup landed.
#[derive(Debug)]
pub enum StoreLocation {
    /// `.mulch/` absent.
    Missing,
    /// `.mulch/` exists but `mulch.config.yaml` does not (the reference
    /// crashes here with a runtime stack trace; callers render a clean
    /// error — README DEVIATIONS).
    NoConfig,
    /// Config parsed; domain files are read per command with the
    /// declared policy.
    Open(StoreFiles),
}

/// A `.mulch/` directory with its parsed config: the single owner of the
/// store's filesystem conventions.
///
/// A store is a session, not a shareable snapshot: sessions opened
/// through [`StoreFiles::locate_exclusive`] (mulch-228d) hold the
/// store writer lock until they drop, making the whole
/// load→mutate→save cycle atomic against other mulch processes.
/// Embedders that mutate a store must open it exclusively.
#[derive(Debug)]
pub struct StoreFiles {
    root:        PathBuf,
    config:      Config,
    /// The merged type registry (builtins + validated custom_types),
    /// built once at open (mulch-b4bd).
    registry:    crate::ids::Registry,
    /// The validated alias -> canonical map (ADR-0006): built once at
    /// open from `domain_aliases`; resolution is transitive and
    /// acyclic by construction.
    aliases:     std::collections::HashMap<String, String>,
    /// The validated alias -> canonical pairs of the
    /// `domain_aliases` block (ADR-0006), in CONFIG order — the
    /// read-view merge's file order (mulch-7112). The [`Self::aliases`]
    /// map above owns resolution; this list owns order.
    alias_pairs: Vec<(String, String)>,
    /// The writer lock held by exclusive sessions; `None` for
    /// read-only sessions. Held for its drop side effect — releasing
    /// the lock — never read.
    #[expect(dead_code, reason = "holding the lock is the field's whole purpose")]
    lock:        Option<crate::lock::WriterLock>,
}

impl StoreFiles {
    /// Locates the store under `project_root` (which holds `.mulch/`).
    ///
    /// # Errors
    ///
    /// [`Error::Read`] when the config exists but cannot be read,
    /// [`Error::ConfigParse`] / [`Error::UnsupportedVersion`] when it
    /// does not parse.
    pub fn locate(project_root: &Path) -> Result<StoreLocation> {
        Self::locate_inner(&project_root.join(".mulch"), None)
    }

    /// Locates the store under the writer lock (mulch-228d): the
    /// advisory exclusive lock on `.mulch/.lock` is acquired BEFORE
    /// the config is read and held until the store drops, so the
    /// whole load→mutate→save cycle of one session is atomic against
    /// other mulch processes. A concurrent writer waits up to the
    /// acquire timeout, then fails fast with [`Error::LockTimeout`].
    /// Every mutating command opens this way; read-only sessions use
    /// [`StoreFiles::locate`].
    ///
    /// # Errors
    ///
    /// [`Error::Lock`] / [`Error::LockTimeout`] when the lock cannot
    /// be taken, plus the [`StoreFiles::locate`] failures.
    pub fn locate_exclusive(project_root: &Path) -> Result<StoreLocation> {
        let root = project_root.join(".mulch");
        // The guard is load-bearing: acquiring on a missing store
        // would create `.mulch/.lock` (and report a lock error) where
        // every caller expects `Missing`.
        if !root.is_dir() {
            return Ok(StoreLocation::Missing);
        }
        let lock = crate::lock::WriterLock::acquire(&root)?;
        Self::locate_inner(&root, Some(lock))
    }

    /// The shared locate body: discovery, config read, and the
    /// optional pre-acquired writer lock.
    fn locate_inner(root: &Path, lock: Option<crate::lock::WriterLock>) -> Result<StoreLocation> {
        if !root.is_dir() {
            return Ok(StoreLocation::Missing);
        }
        let config_path = root.join("mulch.config.yaml");
        if !config_path.is_file() {
            return Ok(StoreLocation::NoConfig);
        }
        let text = std::fs::read_to_string(&config_path).map_err(|source| Error::Read {
            path: config_path,
            source,
        })?;
        let config = Config::parse(&text)?;
        config.ensure_supported()?;
        let registry = crate::ids::Registry::from_config(&config)?;
        // Both alias shapes at open (mulch-7112): the pairs keep the
        // block's CONFIG order (the read-view merge's file order), the
        // map owns O(1) resolution.
        let alias_pairs = config.validated_domain_aliases()?;
        let aliases = alias_pairs
            .iter()
            .cloned()
            .collect::<std::collections::HashMap<_, _>>();
        Ok(StoreLocation::Open(Self {
            root: root.to_path_buf(),
            config,
            registry,
            aliases,
            alias_pairs,
            lock,
        }))
    }

    /// Lenient per-line read of one domain file (reference validate/
    /// doctor raw loops): parse outcomes are findings — including
    /// `#` comment lines, which those loops flag as invalid JSON
    /// (only the strict reader skips them). Missing files read
    /// empty.
    pub fn read_lenient(&self, domain: &str) -> Vec<LenientLine> {
        let mut lines = crate::records::read_lenient(&self.domain_path(domain));
        // Aliases apply at this seam too (the reference's validate and
        // doctor checks parse their own lines but run `applyAliases`
        // before the schema verdict — same canonical view).
        for line in &mut lines {
            if let LenientLine::Record { record, .. } = line {
                crate::records::apply_aliases_for(&self.registry, record);
            }
        }
        lines
    }

    /// The write gate for an UPDATED line of a domain (reference
    /// edit/move: the in-memory copy carries the raw line's keys, so a
    /// singular `outcome` key the strict reader normalized away still
    /// reports as an additional property). `line` is the target's
    /// physical (1-based) line number.
    ///
    /// Lives here (mulch-9e28, ADR-0005) because the verdict needs the
    /// RAW key set of the target line — the narrow read only
    /// [`StoreFiles::read_lenient`] provides — so the law belongs to
    /// the seam that owns the read; the two commands (edit, move) keep
    /// only their channel wordings.
    pub fn updated_line_verdict(
        &self,
        domain: &str,
        line: usize,
        updated: &serde_json::Value,
    ) -> crate::schema::FullVerdict {
        let raw_had_outcome = self.read_lenient(domain).into_iter().any(|finding| {
            matches!(&finding,
                LenientLine::Record { line: at, record }
                    if *at == line
                        && record
                            .as_object()
                            .is_some_and(|object| object.contains_key("outcome")))
        });
        if !raw_had_outcome {
            return crate::schema::full_verdict(&self.registry, updated);
        }
        // Key presence alone decides the additional-property report; the
        // reference's undefined value is unrepresentable in JSON, and
        // null behaves identically there.
        let mut augmented = updated.clone();
        if let Some(object) = augmented.as_object_mut() {
            object.insert("outcome".into(), serde_json::Value::Null);
        }
        crate::schema::full_verdict(&self.registry, &augmented)
    }

    /// The `.mulch` directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The parsed config.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// The merged type registry (builtins + the config's
    /// custom_types, validated at open; mulch-b4bd).
    pub fn registry(&self) -> &crate::ids::Registry {
        &self.registry
    }

    /// Resolves a domain ADDRESS onto its canonical domain (ADR-0006,
    /// mulch-b0f7): an alias chains transitively (validated acyclic
    /// at open); a non-alias returns unchanged. Address-level only —
    /// listing and file layout never change: an alias is not a
    /// domain, and an alias-named file stays its own file (the
    /// orphan checks flag it as usual).
    ///
    /// The walk is the same transitive chain the config's open-time
    /// validation runs, so the two can never disagree (mulch-8deb).
    #[must_use]
    pub fn resolve_domain<'a>(&'a self, domain: &'a str) -> &'a str {
        // `None` is the cycle arm, unreachable for a map that passed
        // `validated_domain_aliases` at open; returning the address
        // unchanged keeps the resolver total without a panic.
        walk_alias_chain(&self.aliases, domain).unwrap_or(domain)
    }

    /// The IMMEDIATE alias target of `domain`, when the name is an
    /// alias — the write-time guard's probe (mulch-8deb: `add`/
    /// `doctor --fix` must never register a name the open-time
    /// validation forbids). Not the chain's end: `devloop` in a
    /// `devloop -> develop -> dev` chain yields `"develop"`;
    /// [`StoreFiles::resolve_domain`] walks to the canonical.
    #[must_use]
    pub fn alias_target_of(&self, domain: &str) -> Option<&str> {
        self.aliases.get(domain).map(String::as_str)
    }

    /// The alias names whose chain ends at `canonical`, in CONFIG
    /// order — the read-view merge's file order (mulch-7112). A chain
    /// contributes every member; the order is the block's, never the
    /// chain's: for `devloop: develop` declared before
    /// `develop: dev`, `aliases_of("dev")` is `[devloop, develop]`.
    #[must_use]
    pub fn aliases_of(&self, canonical: &str) -> Vec<&str> {
        self.alias_pairs
            .iter()
            .map(|(alias, _)| alias.as_str())
            .filter(|alias| self.resolve_domain(alias) == canonical)
            .collect()
    }

    /// The canonical's READ VIEW (ADR-0006's deferred half,
    /// mulch-7112): the canonical file's strict records, then every
    /// alias-named file whose chain ends at the canonical — config
    /// order, missing files contribute nothing. The view exists for
    /// consumers that treat a domain's records as a SET (the read
    /// family: query, search, rank, ready, prime, status); writers
    /// and per-file laws stay on [`StoreFiles::read_records`] —
    /// merging files would be the destructive healing ADR-0006
    /// forbids, and line-addressed consumers (edit's write gate,
    /// doctor's integrity passes) must keep physical per-file lines.
    ///
    /// No dedup: a record copied into both files surfaces twice
    /// (healing is destructive and forbidden; the duplicate is the
    /// store's own state, made visible rather than silently
    /// repaired). `domain` may be an alias — it resolves first.
    ///
    /// # Errors
    ///
    /// [`StoreFiles::read_records`]' errors, from whichever file
    /// fails the strict read.
    pub fn read_view(&self, domain: &str, allow_unknown: bool) -> Result<Vec<LineRecord>> {
        let canonical = self.resolve_domain(domain);
        let mut records = self.read_records(canonical, allow_unknown)?;
        for alias in self.aliases_of(canonical) {
            records.extend(self.read_records(alias, allow_unknown)?);
        }
        Ok(records)
    }

    /// The read view's modification time: the NEWEST mtime among the
    /// canonical file and the alias-named files that contributed to
    /// it (mulch-7112) — a view that changed through an alias file
    /// must not stamp the canonical file's older mtime. `None` when
    /// no file of the view exists.
    ///
    /// # Errors
    ///
    /// [`Error::Read`] when an existing file's metadata cannot be
    /// read.
    pub fn view_modified(&self, domain: &str) -> Result<Option<std::time::SystemTime>> {
        let canonical = self.resolve_domain(domain);
        let mut newest = self.domain_modified(canonical)?;
        for alias in self.aliases_of(canonical) {
            if let Some(mtime) = self.domain_modified(alias)? {
                newest = Some(newest.map_or(mtime, |current| current.max(mtime)));
            }
        }
        Ok(newest)
    }

    /// Live domain names in config order.
    pub fn domains(&self) -> Vec<String> {
        self.config
            .domains()
            .into_iter()
            .map(String::from)
            .collect()
    }

    /// Whether the domain's live expertise file exists as a regular
    /// file — the report-only existence probes (doctor's orphan
    /// check). ADR-0004 sanctions `domain_path` for existence probes
    /// as path-as-subject, so this accessor is optional ownership, not
    /// a mandated seam (mulch-cde9); it exists because the answer is
    /// domain-shaped, and callers with a path already in hand for
    /// lifecycle work may keep it.
    pub fn has_domain_file(&self, domain: &str) -> bool {
        self.domain_path(domain).is_file()
    }

    /// The live expertise file of a domain.
    ///
    /// A PATH accessor: needed where the file itself is the subject —
    /// lifecycle operations (unlink in `delete`, rename in `move`), the
    /// existence probe in doctor's orphan pass, and the tests. Text IO
    /// belongs to [`Self::read_domain_text`] /
    /// [`Self::rewrite_domain_text`] (ADR-0004), record writes to
    /// [`Self::rewrite_domain`] / [`Self::append_domain_line`] /
    /// [`Self::rewrite_archive`] — every one of those keeps the
    /// module's single atomic temp+rename law. A caller taking this
    /// path to `std::fs::write` re-opens the torn-read hole the methods
    /// exist to close.
    pub fn domain_path(&self, domain: &str) -> PathBuf {
        self.root.join("expertise").join(format!("{domain}.jsonl"))
    }

    /// One domain file's current text, `None` when the file is absent
    /// (the reference's line-preserving repair passes skip silently).
    /// Non-UTF-8 bytes are an error, not a lossy read: those passes
    /// re-emit the text they read, so a decode that changed bytes
    /// would silently corrupt the file.
    ///
    /// # Errors
    ///
    /// [`Error::Read`] on I/O (including invalid UTF-8).
    pub fn read_domain_text(&self, domain: &str) -> Result<Option<String>> {
        let path = self.domain_path(domain);
        match std::fs::read_to_string(&path) {
            Ok(text) => Ok(Some(text)),
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(Error::Read { path, source }),
        }
    }

    /// Replaces one domain file's bytes with `body`, verbatim — no
    /// trailing newline is added, the caller owns the body (the
    /// line-preserving repair passes rebuild it line by line) — via
    /// the same `atomic_write` as every other store write.
    ///
    /// # Errors
    ///
    /// [`Error::Write`] on I/O.
    pub fn rewrite_domain_text(&self, domain: &str, body: &str) -> Result<()> {
        atomic_write_typed(&self.domain_path(domain), body.as_bytes())
    }

    /// Registers a domain: name validation, an empty expertise file,
    /// then the canonical config rewrite (reference `add`/auto-create
    /// behavior).
    ///
    /// The file is written FIRST: a failed file leg leaves the config
    /// untouched, and a failed config leg an empty unregistered file
    /// doctor can adopt. The reverse order left a configured domain
    /// without a file (mulch-d8dc) — `add` then answered "already
    /// exists" over a store that could not record.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidDomain`] for a bad name, [`Error::DomainAliases`]
    /// when the name is a live alias (the port's write-time invariant,
    /// mulch-8deb), [`Error::Write`] on I/O.
    pub fn register_domain(&mut self, domain: &str) -> Result<()> {
        if !is_valid_domain(domain) {
            return Err(Error::InvalidDomain {
                domain: domain.into(),
            });
        }
        self.reject_alias_name(domain, "register")?;
        self.ensure_domain_file(domain)?;
        self.config.add_domain(domain);
        self.write_config()
    }

    /// Adopts an on-disk domain into the config WITHOUT name
    /// validation and WITHOUT writing (the doctor orphan repair
    /// registers whatever `.jsonl` files exist — the reference's
    /// orphan fix adds them unvalidated; its `add` path is the one
    /// that validates). Callers batch their config rewrite.
    ///
    /// # Errors
    ///
    /// [`Error::DomainAliases`] when the name is a live alias: the
    /// reference has no alias block, but adopting an alias-named file
    /// here would brick every later open (mulch-8deb) — name validity
    /// stays unvalidated, the port's own invariant does not.
    pub fn adopt_domain(&mut self, domain: &str) -> Result<()> {
        self.reject_alias_name(domain, "adopt")?;
        self.config.add_domain(domain);
        Ok(())
    }

    /// Creates a domain's missing expertise file (empty), reporting
    /// whether it had to (the doctor orphan repair's second half).
    /// The directory is created with the file (the fresh-clone law).
    ///
    /// # Errors
    ///
    /// [`Error::Write`] on I/O.
    pub fn ensure_domain_file(&self, domain: &str) -> Result<bool> {
        let path = self.domain_path(domain);
        if path.is_file() {
            return Ok(false);
        }
        atomic_write_typed(&path, b"").map(|()| true)
    }

    /// Removes a domain from the config (order preserved).
    ///
    /// # Errors
    ///
    /// [`Error::DomainAliases`] when live aliases still resolve to the
    /// domain (removing it would leave them dangling — the write-time
    /// invariant, mulch-8deb), [`Error::Write`] on I/O.
    pub fn remove_domain(&mut self, domain: &str) -> Result<()> {
        self.reject_aliased_canonical(domain)?;
        self.config.remove_domain(domain);
        self.write_config()
    }

    /// The write-time half of the alias-collision invariant
    /// (mulch-8deb): the open-time validation rejects a configured
    /// domain that is also an alias, so a write introducing that
    /// overlap would brick every later open.
    fn reject_alias_name(&self, domain: &str, action: &str) -> Result<()> {
        if self.alias_target_of(domain).is_none() {
            return Ok(());
        }
        // The message names the CHAIN's canonical end, the useful
        // domain when the typed name sits mid-chain (devloop).
        let canonical = self.resolve_domain(domain);
        Err(Error::DomainAliases {
            message: format!("cannot {action} {domain:?}: it is an alias of {canonical:?}"),
        })
    }

    /// The removal half: a canonical that live aliases still resolve
    /// to cannot go — the dangling aliases fail the open-time
    /// validation ("neither a configured domain nor another alias").
    fn reject_aliased_canonical(&self, domain: &str) -> Result<()> {
        let mut aliases: Vec<&str> = self
            .aliases
            .keys()
            .filter(|alias| walk_alias_chain(&self.aliases, alias.as_str()) == Some(domain))
            .map(String::as_str)
            .collect();
        if aliases.is_empty() {
            return Ok(());
        }
        aliases.sort_unstable();
        Err(Error::DomainAliases {
            message: format!(
                "cannot remove {domain:?}: it still has live aliases ({}); retarget or remove them first",
                aliases.join(", ")
            ),
        })
    }

    /// Deletes a domain entirely: config entry removed and the live
    /// expertise file deleted (the archive file stays).
    ///
    /// The config goes FIRST, on purpose (mulch-cc4a): a failed unlink
    /// leaves the file on disk as an orphan that `doctor --fix`
    /// re-adopts — the deletion is undone, but no record is lost. The
    /// reverse order would leave a configured domain without its file,
    /// the state registration had to be cured of (mulch-d8dc).
    /// Pinned by `delete_domain_leaves_the_file_when_the_unlink_fails`.
    ///
    /// # Errors
    ///
    /// [`Error::DomainAliases`] when live aliases still resolve to the
    /// domain, [`Error::Write`] on a config I/O failure,
    /// [`Error::Remove`] when the unlink fails after the config leg.
    pub fn delete_domain(&mut self, domain: &str) -> Result<()> {
        self.remove_domain(domain)?;
        let path = self.domain_path(domain);
        if path.is_file() {
            std::fs::remove_file(&path).map_err(|source| Error::Remove { path, source })?;
        }
        Ok(())
    }

    /// Rewrites the config through the canonical serializer.
    ///
    /// Atomic (temp + rename): `record`'s pre-hook
    /// phase reads the config LOCK-FREE (mulch-7f49, the reference's
    /// order), so a concurrent domain auto-create must never expose a
    /// truncated file to a reader (mulch-228d parallel writers).
    ///
    /// # Errors
    ///
    /// [`Error::Write`] on I/O.
    pub fn write_config(&self) -> Result<()> {
        let path = self.root.join("mulch.config.yaml");
        atomic_write_typed(&path, self.config.to_yaml().as_bytes())
    }

    /// A domain's records, STRICT (the reference `readExpertiseFile`):
    /// unparsable lines and unregistered types are typed errors, so a
    /// caller never mutates a store it could not read. Scalar and
    /// `null` lines are errors too (the reference reader crashes on
    /// them — README DEVIATIONS); blank and `#` comment lines are
    /// skipped, arrays pass as records. `allow_unknown` is the CLI's
    /// `--allow-unknown-types` escape hatch (worktree/CI lag): it
    /// tolerates unregistered types but never malformed lines.
    ///
    /// # Errors
    ///
    /// [`Error::MalformedLine`] for unparsable lines,
    /// [`Error::NotAnObject`] for scalar/`null` lines,
    /// [`Error::UnknownRecordType`] for unregistered types (unless
    /// `allow_unknown`), [`Error::Read`] for I/O failures.
    pub fn read_records(&self, domain: &str, allow_unknown: bool) -> Result<Vec<LineRecord>> {
        read_strict(&self.registry, &self.domain_path(domain), allow_unknown)
    }

    /// A domain file's modification time (a read need the reporting
    /// commands have; `None` when the file does not exist).
    ///
    /// # Errors
    ///
    /// [`Error::Read`] when the file exists but its metadata cannot be
    /// read.
    pub fn domain_modified(&self, domain: &str) -> Result<Option<std::time::SystemTime>> {
        let path = self.domain_path(domain);
        match std::fs::metadata(&path) {
            Ok(metadata) => metadata
                .modified()
                .map(Some)
                .map_err(|source| Error::Read { path, source }),
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(Error::Read { path, source }),
        }
    }

    /// The soft-archive file of a domain (`.mulch/archive/
    /// <domain>.jsonl`; the archive command's write side — 7c55 —
    /// owns creating it, `restore` consumes it).
    pub fn archive_path(&self, domain: &str) -> PathBuf {
        self.root.join("archive").join(format!("{domain}.jsonl"))
    }

    /// Reads a domain's soft-archive (`readArchiveFile`: the same
    /// line law as live reads — `#` banner and blank lines skip,
    /// aliases apply — but ALWAYS unknown-type tolerant, the escape
    /// hatch hard-wired for archived records). `Ok(vec![])` when no
    /// archive exists.
    ///
    /// # Errors
    ///
    /// [`Error::MalformedLine`] for unparsable lines,
    /// [`Error::NotAnObject`] for scalar/`null` lines,
    /// [`Error::Read`] for I/O failures.
    pub fn read_archive(&self, domain: &str) -> Result<Vec<LineRecord>> {
        // `true` = the hard-wired unknown-type tolerance above.
        crate::records::read_strict(&self.registry, &self.archive_path(domain), true)
    }

    /// Rewrites a domain compactly (canonical; 0 bytes when empty).
    ///
    /// # Errors
    ///
    /// [`Error::Write`] on I/O.
    pub fn rewrite_domain(&self, domain: &str, records: &[Value]) -> Result<()> {
        write_records(&self.registry, &self.domain_path(domain), records)
    }

    /// Appends one line verbatim (existing bytes preserved).
    ///
    /// # Errors
    ///
    /// [`Error::Read`] / [`Error::Write`] on I/O.
    pub fn append_domain_line(&self, domain: &str, line: &str) -> Result<()> {
        let path = self.domain_path(domain);
        let mut bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(source) => return Err(Error::Read { path, source }),
        };
        if !bytes.is_empty() && !bytes.ends_with(b"\n") {
            bytes.push(b'\n');
        }
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        atomic_write_typed(&path, &bytes)
    }
}

/// Writes `body` through a unique scratch file and an atomic rename, so
/// a concurrent lock-free reader never observes a truncated half-file.
/// The ONE owner of that law — every store write (config rewrites,
/// record rewrites, appends, the archive transaction) and the
/// commands' config channel (`config set`/`unset`) go through here,
/// and embedders may: the scratch name carries the pid and a
/// nanosecond stamp — two writers never share one — and a failed
/// rename cleans the scratch up best-effort.
///
/// # Errors
///
/// The raw [`std::io::Error`] of the failed write or rename.
pub fn atomic_write(path: &Path, body: &[u8]) -> std::io::Result<()> {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let temp = PathBuf::from(format!(
        "{}.tmp.{}.{unique:x}",
        path.display(),
        std::process::id()
    ));
    std::fs::write(&temp, body)?;
    std::fs::rename(&temp, path).inspect_err(|_| {
        std::fs::remove_file(&temp).ok();
    })
}

/// The typed mapping every store write uses: the target's parent
/// directory is created when missing, then the atomic write runs. A
/// failed directory or write leg is an [`Error::Write`] naming the
/// TARGET path on both legs (the scratch file is the law's private
/// detail and never names a TYPED store error; the public
/// [`atomic_write`] surfaces raw `io::Error`s, whose Display may
/// embed it).
///
/// The ONE owner of the fresh-clone law (mulch-d8dc): git never
/// tracks the empty `.mulch/expertise/` that `init` leaves, so the
/// first write in a clone of a record-less store meets no directory.
/// Every store writer creates it on demand by going through here;
/// the public [`atomic_write`] stays pure (it creates nothing but
/// the file, and fails `NotFound` on a missing parent).
pub(crate) fn atomic_write_typed(path: &Path, body: &[u8]) -> Result<()> {
    ensure_parent_dir(path)
        .and_then(|()| atomic_write(path, body))
        .map_err(|source| Error::Write {
            path: path.to_path_buf(),
            source,
        })
}

/// Creates the target's parent directory when missing. A bare file
/// name needs no directory (`create_dir_all` accepts the empty path),
/// a root path has no parent.
fn ensure_parent_dir(path: &Path) -> std::io::Result<()> {
    match path.parent() {
        Some(parent) => std::fs::create_dir_all(parent),
        None => Ok(()),
    }
}

/// Whether `domain` is a valid domain name (reference
/// `src/utils/config.ts:204`: `^[a-zA-Z0-9][a-zA-Z0-9_-]*$`, the law
/// behind [`Error::InvalidDomain`]). A name that fails here can never
/// be configured, so a caller reporting it as unknown words the
/// failure for a typo or a misplaced value instead of offering to add
/// it (mulch-d9b8).
pub fn is_valid_domain(domain: &str) -> bool {
    let mut chars = domain.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The shared scratch-store builder for the LIB's unit tests
/// (mulch-a115: the near-identical copies in store_files, repair and
/// hooks folded; doctor lives in the BIN crate and uses
/// `commands::testscratch` — a dependency's `#[cfg(test)]` items are
/// invisible across the crate line, so the same law has two homes,
/// each pointing at the other). Callers own cleanup
/// (`remove_dir_all` at test end), the folded helpers' contract.
#[cfg(test)]
pub(crate) mod testscratch {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::{StoreFiles, StoreLocation};

    /// One serial per store: nextest runs per-process (pid differs),
    /// but plain `cargo test` shares one process — two same-tag
    /// stores in different modules would otherwise collide on the
    /// same directory.
    static SERIAL: AtomicU64 = AtomicU64::new(0);

    /// A fresh scratch root with `.mulch` present (a previous run's
    /// leftovers removed) — the config write needs the directory.
    fn root(tag: &str) -> PathBuf {
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "mulch-scratch-{tag}-{}-{serial}",
            std::process::id()
        ));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join(".mulch")).expect("scratch root");
        dir
    }

    /// A scratch store over the given config body; `expertise_dir`
    /// pre-creates `.mulch/expertise` for the tests that write domain
    /// files directly.
    pub(crate) fn store_with(
        tag: &str,
        config: &str,
        expertise_dir: bool,
    ) -> (PathBuf, StoreFiles) {
        let dir = root(tag);
        if expertise_dir {
            std::fs::create_dir_all(dir.join(".mulch").join("expertise")).expect("expertise dir");
        }
        std::fs::write(dir.join(".mulch").join("mulch.config.yaml"), config).expect("config");
        match StoreFiles::locate(&dir).expect("store opens") {
            StoreLocation::Open(store) => (dir, store),
            other => panic!("expected an open store, got {other:?}"),
        }
    }
}

#[cfg(test)]
pub(crate) mod util {
    use super::{PathBuf, StoreFiles};

    /// A scratch store with one configured domain (the reference
    /// probe's layout: `ml prune` over a two-record expertise file).
    pub(crate) fn scratch(tag: &str) -> (PathBuf, StoreFiles) {
        super::testscratch::store_with(tag, "version: '1'\ndomains:\n  dev: {}\n", false)
    }
}

#[cfg(test)]
mod tests {

    pub(crate) use super::util::scratch;
    use super::*;

    /// A throwaway store with a raw `dev` body (byte laws, not parsed
    /// records) — the fixture for [`StoreFiles::updated_line_verdict`]
    /// (moved from the command with the law, mulch-9e28).
    fn verdict_store(tag: &str, body: &str) -> (PathBuf, StoreFiles) {
        let (root, store) = scratch(tag);
        std::fs::create_dir_all(root.join(".mulch/expertise")).expect("expertise dir");
        std::fs::write(root.join(".mulch/expertise/dev.jsonl"), body).expect("domain body");
        (root, store)
    }

    fn valid_updated() -> serde_json::Value {
        serde_json::json!({
            "type": "pattern",
            "classification": "tactical",
            "recorded_at": "2026-10-20T10:00:00.000Z",
            "name": "Kept",
            "description": "kept body",
            "id": "mx-123456",
        })
    }

    #[test]
    fn updated_verdict_without_singular_outcome_is_the_plain_one() {
        // Catches: gating the verdict on the raw key set at all — the
        // plain path must equal full_verdict, so a valid update stays
        // valid and a missing field stays invalid for its own reason.
        let body = format!("{}\n", valid_updated());
        let (root, store) = verdict_store("plain", &body);
        assert!(matches!(
            store.updated_line_verdict("dev", 1, &valid_updated()),
            crate::schema::FullVerdict::Valid
        ));
        let mut missing = valid_updated();
        missing
            .as_object_mut()
            .expect("object")
            .remove("description");
        let crate::schema::FullVerdict::Invalid { subs, .. } =
            store.updated_line_verdict("dev", 1, &missing)
        else {
            panic!("a record without description must be invalid");
        };
        let rendered = crate::schema::render_subs(&subs).join(crate::schema::SUB_SEP);
        assert!(
            rendered.contains("description"),
            "the missing field is reported: {rendered}"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn updated_verdict_augments_on_a_raw_singular_outcome() {
        // Catches: trusting the strict reader's normalized view — the
        // raw `outcome` key must surface as an additional property.
        let body = format!(
            "{}\n",
            serde_json::json!({
                "type": "pattern",
                "classification": "tactical",
                "recorded_at": "2026-10-20T10:00:00.000Z",
                "name": "Kept",
                "description": "kept body",
                "id": "mx-123456",
                "outcome": {"status": "success"},
            })
        );
        let (root, store) = verdict_store("outcome", &body);
        let crate::schema::FullVerdict::Invalid { subs, .. } =
            store.updated_line_verdict("dev", 1, &valid_updated())
        else {
            panic!("the singular outcome key must fail the record");
        };
        let rendered = crate::schema::render_subs(&subs).join(crate::schema::SUB_SEP);
        assert!(
            rendered.contains("must NOT have additional properties"),
            "additional-property finding, got {rendered}"
        );

        // Key presence alone decides (the reference's `undefined` is
        // unrepresentable in JSON): null augments identically. Catches
        // a value-sensitive augmentation — a probe reading the VALUE
        // would pass this record as valid.
        let mut raw = valid_updated();
        raw.as_object_mut()
            .expect("object")
            .insert("outcome".into(), serde_json::Value::Null);
        let body = format!("{raw}\n");
        let (root2, store2) = verdict_store("outcome-null", &body);
        assert!(matches!(
            store2.updated_line_verdict("dev", 1, &valid_updated()),
            crate::schema::FullVerdict::Invalid { .. }
        ));
        std::fs::remove_dir_all(&root).ok();
        std::fs::remove_dir_all(&root2).ok();
    }

    #[test]
    fn updated_verdict_is_line_exact() {
        // Catches: leaking another line's `outcome` key onto the
        // target — the augmentation must follow the PHYSICAL line.
        let other = serde_json::json!({
            "type": "pattern",
            "classification": "tactical",
            "recorded_at": "2026-10-19T10:00:00.000Z",
            "name": "Other",
            "description": "other body",
            "id": "mx-654321",
            "outcome": {"status": "success"},
        });
        let body = format!("{}\n{other}\n", valid_updated());
        let (root, store) = verdict_store("line-exact", &body);
        assert!(matches!(
            store.updated_line_verdict("dev", 1, &valid_updated()),
            crate::schema::FullVerdict::Valid
        ));
        assert!(matches!(
            store.updated_line_verdict("dev", 2, &valid_updated()),
            crate::schema::FullVerdict::Invalid { .. }
        ));
        std::fs::remove_dir_all(&root).ok();
    }

    fn alias_store(tag: &str, aliases: &str) -> (PathBuf, StoreFiles) {
        let config = format!("version: '1'\ndomains:\n  dev: {{}}\n  rust: {{}}\n{aliases}");
        super::testscratch::store_with(tag, &config, false)
    }

    /// Address resolution (ADR-0006): transitive chains, identity for
    /// non-aliases. Catches a resolution that stops one hop short or
    /// resolves configured domains away.
    #[test]
    fn resolve_domain_walks_chains_and_keeps_domains() {
        let (root, store) = alias_store(
            "resolve",
            "domain_aliases:\n  develop: dev\n  devloop: develop\n  rs: rust\n",
        );
        assert_eq!(store.resolve_domain("devloop"), "dev");
        assert_eq!(store.resolve_domain("develop"), "dev");
        assert_eq!(store.resolve_domain("dev"), "dev");
        assert_eq!(store.resolve_domain("rust"), "rust");
        assert_eq!(store.resolve_domain("unconfigured"), "unconfigured");
        std::fs::remove_dir_all(&root).ok();
    }

    /// Write-time invariant (mulch-8deb): registering an alias name is
    /// refused with the typed error — the reference would happily
    /// write it and brick every later open. Catches a guard placed
    /// after the config write (the store would already be broken).
    #[test]
    fn register_refuses_alias_names() {
        let (root, mut store) = alias_store("register-alias", "domain_aliases:\n  develop: dev\n");
        let err = store.register_domain("develop").expect_err("alias name");
        assert!(matches!(err, Error::DomainAliases { .. }), "{err}");
        assert!(
            err.to_string()
                .contains("cannot register \"develop\": it is an alias of \"dev\""),
            "{err}"
        );
        assert!(
            !store.domains().iter().any(|domain| domain == "develop"),
            "nothing registered"
        );
        drop(store);
        assert!(
            matches!(
                StoreFiles::locate(&root).expect("reopen"),
                StoreLocation::Open(_)
            ),
            "store still opens"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// The doctor-adoption half (mulch-8deb): adopting an alias-named
    /// orphan file is refused for the port's invariant while NAME
    /// validity stays unvalidated (a weird name is fine).
    #[test]
    fn adopt_refuses_alias_names_but_not_weird_names() {
        let (root, mut store) = alias_store("adopt-alias", "domain_aliases:\n  develop: dev\n");
        let err = store.adopt_domain("develop").expect_err("alias name");
        assert!(matches!(err, Error::DomainAliases { .. }), "{err}");
        assert!(
            !store.domains().iter().any(|domain| domain == "develop"),
            "nothing adopted"
        );
        store
            .adopt_domain("weird name!")
            .expect("name validity stays unvalidated");
        std::fs::remove_dir_all(&root).ok();
    }

    /// The removal half (mulch-8deb): a canonical that live aliases
    /// (transitively) still resolve to cannot be removed — listing
    /// every dependent alias in sorted order. Catches a guard that
    /// only walks DIRECT aliases (devloop -> develop -> dev would
    /// leave `develop` dangling).
    #[test]
    fn remove_refuses_canonicals_with_live_aliases() {
        let (root, mut store) = alias_store(
            "remove-alias",
            "domain_aliases:\n  develop: dev\n  devloop: develop\n  rs: rust\n",
        );
        let err = store.remove_domain("dev").expect_err("aliased canonical");
        assert!(matches!(err, Error::DomainAliases { .. }), "{err}");
        assert!(
            err.to_string().contains(
                "cannot remove \"dev\": it still has live aliases (develop, devloop); retarget or remove them first"
            ),
            "{err}"
        );
        assert!(
            store.domains().iter().any(|domain| domain == "dev"),
            "config unchanged"
        );
        let err = store.remove_domain("rust").expect_err("direct alias");
        assert!(err.to_string().contains("aliases (rs)"), "{err}");
        std::fs::remove_dir_all(&root).ok();
    }

    /// An unaliased domain still removes (the guard must not block the
    /// normal path), and the store reopens without the domain.
    #[test]
    fn remove_allows_unaliased_domains() {
        let config =
            "version: '1'\ndomains:\n  dev: {}\n  other: {}\ndomain_aliases:\n  develop: dev\n";
        let (root, mut store) = super::testscratch::store_with("remove-ok", config, false);
        store.remove_domain("other").expect("unaliased domain");
        drop(store);
        match StoreFiles::locate(&root).expect("reopen") {
            StoreLocation::Open(reopened) => {
                assert!(
                    !reopened.domains().iter().any(|domain| domain == "other"),
                    "domain removed"
                );
                assert_eq!(reopened.resolve_domain("develop"), "dev");
            }
            other => panic!("expected open, got {other:?}"),
        }
        std::fs::remove_dir_all(&root).ok();
    }

    /// The read-view merge's ORDER law (mulch-7112): aliases_of lists
    /// every chain member that ends at the canonical, in CONFIG
    /// order — never map order, never sorted.
    #[test]
    fn aliases_of_lists_chain_members_in_config_order() {
        let (root, store) = alias_store(
            "aliases-of",
            "domain_aliases:\n  devloop: develop\n  rs: rust\n  develop: dev\n",
        );
        // devloop is declared BEFORE develop; both end at dev.
        assert_eq!(store.aliases_of("dev"), vec!["devloop", "develop"]);
        assert_eq!(store.aliases_of("rust"), vec!["rs"]);
        assert!(
            store.aliases_of("nope").is_empty(),
            "no aliases of an unknown domain"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// The read view (mulch-7112): the canonical file's records first,
    /// then every alias-named file in config order; missing alias
    /// files contribute nothing; an alias ADDRESS resolves first.
    #[test]
    fn read_view_orders_canonical_then_alias_files_in_config_order() {
        let (root, store) = alias_store(
            "view-order",
            "domain_aliases:\n  devloop: develop\n  develop: dev\n",
        );
        let expertise = root.join(".mulch/expertise");
        std::fs::create_dir_all(&expertise).expect("dir");
        let record = |name: &str| {
            format!(
                "{{\"type\":\"pattern\",\"classification\":\"tactical\",\
                 \"recorded_at\":\"2026-10-26T10:00:00.000Z\",\"name\":\"{name}\",\
                 \"description\":\"d\"}}\n"
            )
        };
        std::fs::write(expertise.join("dev.jsonl"), record("canonical")).expect("dev");
        std::fs::write(expertise.join("devloop.jsonl"), record("first-declared")).expect("devloop");
        std::fs::write(expertise.join("develop.jsonl"), record("second-declared"))
            .expect("develop");
        let names = |domain: &str| {
            store
                .read_view(domain, false)
                .expect("view")
                .iter()
                .map(|line| line.record["name"].as_str().expect("name").to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names("dev"),
            vec!["canonical", "first-declared", "second-declared"],
            "canonical first, then config order"
        );
        assert_eq!(
            names("devloop"),
            vec!["canonical", "first-declared", "second-declared"],
            "an alias address resolves before the view"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// The view's read policy is per-file identical (mulch-7112): a
    /// malformed line in an ALIAS file is the same typed strict error
    /// as one in the canonical; a missing alias file is not an error;
    /// --allow-unknown-types carries through to every file.
    #[test]
    fn read_view_keeps_the_strict_per_file_policy() {
        let (root, store) = alias_store("view-strict", "domain_aliases:\n  develop: dev\n");
        let expertise = root.join(".mulch/expertise");
        std::fs::create_dir_all(&expertise).expect("dir");
        let unknown = "{\"type\":\"exotic\",\"classification\":\"tactical\",\
             \"recorded_at\":\"2026-10-26T10:00:00.000Z\",\"name\":\"x\",\
             \"description\":\"d\"}\n";
        std::fs::write(expertise.join("develop.jsonl"), unknown).expect("alias file");
        assert!(
            store.read_view("dev", false).is_err(),
            "an unknown type in an alias file fails the view like the canonical"
        );
        assert!(
            store
                .read_view("dev", true)
                .is_ok_and(|view| view.len() == 1),
            "allow_unknown carries through to alias files"
        );
        let err = store.read_view("dev", false).expect_err("typed error");
        assert!(matches!(err, Error::UnknownRecordType { .. }), "{err}");
        // a missing canonical file plus a present alias file still views
        let view = store.read_view("rust", false).expect("no aliases of rust");
        assert!(view.is_empty(), "missing files contribute nothing");
        std::fs::remove_file(expertise.join("develop.jsonl")).expect("remove");
        assert!(
            store
                .read_view("dev", false)
                .is_ok_and(|view| view.is_empty()),
            "a gone alias file is not an error"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// No dedup by design (mulch-7112): a record sitting in BOTH the
    /// canonical and an alias file surfaces twice — healing is the
    /// destructive merge ADR-0006 forbids, so the duplicate is made
    /// visible, not silently repaired.
    #[test]
    fn read_view_surfaces_duplicates_rather_than_healing_them() {
        let (root, store) = alias_store("view-dup", "domain_aliases:\n  develop: dev\n");
        let expertise = root.join(".mulch/expertise");
        std::fs::create_dir_all(&expertise).expect("dir");
        let record = "{\"type\":\"pattern\",\"classification\":\"tactical\",\
             \"recorded_at\":\"2026-10-26T10:00:00.000Z\",\"name\":\"same\",\
             \"description\":\"d\",\"id\":\"mx-dup001\"}\n";
        std::fs::write(expertise.join("dev.jsonl"), record).expect("dev");
        std::fs::write(expertise.join("develop.jsonl"), record).expect("develop");
        let view = store.read_view("dev", false).expect("view");
        assert_eq!(view.len(), 2, "the duplicate id surfaces twice: {view:?}");
        std::fs::remove_dir_all(&root).ok();
    }

    /// The view's mtime is the NEWEST contributor (mulch-7112): an
    /// alias file written after the canonical must not report the
    /// canonical's older stamp; `None` when no file of the view
    /// exists.
    #[test]
    fn view_modified_is_the_newest_contributor() {
        let (root, store) = alias_store("view-mtime", "domain_aliases:\n  develop: dev\n");
        let expertise = root.join(".mulch/expertise");
        std::fs::create_dir_all(&expertise).expect("dir");
        assert_eq!(store.view_modified("dev").expect("no files"), None);
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        let record = "{{\"type\":\"pattern\",\"classification\":\"tactical\",\
             \"recorded_at\":\"2026-10-26T10:00:00.000Z\",\"name\":\"x\",\
             \"description\":\"d\"}}\n";
        std::fs::write(expertise.join("dev.jsonl"), record).expect("dev");
        std::fs::write(expertise.join("develop.jsonl"), record).expect("develop");
        std::fs::File::open(expertise.join("dev.jsonl"))
            .and_then(|file| file.set_modified(old))
            .expect("backdate");
        let newest = store.view_modified("dev").expect("view mtime");
        let alias_time = std::fs::metadata(expertise.join("develop.jsonl"))
            .and_then(|meta| meta.modified())
            .expect("alias mtime");
        assert_eq!(newest, Some(alias_time), "the newer alias file wins");
        std::fs::remove_dir_all(&root).ok();
    }

    /// The block survives a canonical config rewrite (write_config's
    /// raw passthrough) — aliases are config data, not a view.
    #[test]
    fn alias_block_round_trips_through_write_config() {
        let (root, mut store) = alias_store("roundtrip", "domain_aliases:\n  develop: dev\n");
        store.adopt_domain("rust").expect("adopt");
        store.write_config().expect("rewrite");
        let text = std::fs::read_to_string(root.join(".mulch/mulch.config.yaml")).expect("config");
        assert!(text.contains("domain_aliases:"), "block survives: {text}");
        assert!(text.contains("develop: dev"), "pair survives: {text}");
        // and the store still validates after the rewrite
        drop(store);
        match StoreFiles::locate(&root).expect("reopen") {
            StoreLocation::Open(reopened) => {
                assert_eq!(reopened.resolve_domain("develop"), "dev");
            }
            other => panic!("expected open, got {other:?}"),
        }
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn domain_text_round_trips_verbatim_and_absent_reads_none() {
        let (root, store) = scratch("text");
        std::fs::create_dir_all(root.join(".mulch/expertise")).expect("expertise dir");
        // A configured domain whose file does not exist yet: the
        // repair passes treat that as "skip", not as an error.
        assert_eq!(store.read_domain_text("dev").expect("absent read"), None);

        // The caller owns the body: no trailing newline is appended.
        let body = "{\"a\": 1}\n{\"b\": 2}";
        store.rewrite_domain_text("dev", body).expect("write");
        assert_eq!(
            std::fs::read_to_string(root.join(".mulch/expertise/dev.jsonl")).expect("file"),
            body
        );
        assert_eq!(
            store.read_domain_text("dev").expect("read").as_deref(),
            Some(body)
        );

        // The write went through the atomic temp+rename law: no
        // scratch file survives either outcome.
        let leftovers: Vec<String> = std::fs::read_dir(root.join(".mulch/expertise"))
            .expect("expertise dir")
            .filter_map(std::result::Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty(), "scratch files left: {leftovers:?}");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn atomic_write_replaces_the_inode_and_cleans_the_scratch() {
        // The PUBLIC law's decision table (mulch-ccf9): rename swaps
        // the inode a hard link shares, the scratch name carries the
        // pid (two writers never share one), and a failed rename
        // leaves no scratch behind.
        let root = std::env::temp_dir().join(format!(
            "mulch-atomic-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos())
        ));
        std::fs::create_dir_all(&root).expect("scratch root");
        let path = root.join("target.yaml");
        std::fs::write(&path, "old\n").expect("seed");
        let witness = root.join("witness");
        std::fs::hard_link(&path, &witness).expect("hard link");

        atomic_write(&path, b"new\n").expect("write");
        assert_eq!(std::fs::read_to_string(&path).expect("file"), "new\n");
        // The sibling link still sees the OLD inode's bytes.
        assert_eq!(std::fs::read_to_string(&witness).expect("witness"), "old\n");
        // The rename consumed the scratch — nothing lingers.
        let dir_read = std::fs::read_dir(&root).expect("dir");
        assert!(
            dir_read
                .filter_map(std::result::Result::ok)
                .all(|entry| !entry.file_name().to_string_lossy().contains(".tmp.")),
            "no scratch survives the rename"
        );

        // A rename to a directory that does not exist fails and
        // cleans its scratch up.
        let missing = root.join("no/such/dir/target.yaml");
        let error = atomic_write(&missing, b"x").expect_err("rename fails");
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        let leftovers: Vec<_> = std::fs::read_dir(&root)
            .expect("dir")
            .filter_map(std::result::Result::ok)
            .map(|entry| entry.file_name())
            .collect();
        assert!(
            leftovers
                .iter()
                .all(|name| !name.to_string_lossy().contains(".tmp.")),
            "no scratch survives the failed rename: {leftovers:?}"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn domain_text_write_replaces_the_inode() {
        // The discriminator a plain `fs::write` fails: rename swaps the
        // inode, an in-place write mutates the bytes a hard link shares.
        let (root, store) = scratch("text-inode");
        let expertise = root.join(".mulch/expertise");
        std::fs::create_dir_all(&expertise).expect("expertise dir");
        let path = expertise.join("dev.jsonl");
        std::fs::write(&path, "old\n").expect("seed");
        let witness = expertise.join("witness");
        std::fs::hard_link(&path, &witness).expect("hard link");

        store.rewrite_domain_text("dev", "new\n").expect("write");
        assert_eq!(std::fs::read_to_string(&path).expect("file"), "new\n");
        // The sibling link still sees the OLD inode's bytes.
        assert_eq!(std::fs::read_to_string(&witness).expect("witness"), "old\n");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn domain_text_read_rejects_non_utf8() {
        // The repair passes re-emit the text they read, so a lossy
        // decode MUST be a typed error rather than changed bytes.
        let (root, store) = scratch("text-binary");
        let expertise = root.join(".mulch/expertise");
        std::fs::create_dir_all(&expertise).expect("expertise dir");
        std::fs::write(expertise.join("dev.jsonl"), [0xff, 0xfe, b'\n']).expect("seed");

        match store.read_domain_text("dev") {
            Err(Error::Read { path, .. }) => {
                assert!(
                    path.ends_with(".mulch/expertise/dev.jsonl"),
                    "path: {path:?}"
                );
            }
            other => panic!("expected a typed read error, got {other:?}"),
        }
        std::fs::remove_dir_all(&root).ok();
    }

    /// The fresh-clone law (mulch-d8dc): `init` leaves
    /// `.mulch/expertise/` empty and git never tracks it, so every
    /// clone of a record-less store lacks the directory. Each domain
    /// writer creates it instead of failing `NotFound` — one store
    /// per arm, so every writer meets the missing directory itself.
    #[test]
    fn domain_writers_create_a_missing_expertise_dir() {
        /// One domain write under test.
        type DomainWrite<'a> = Box<dyn Fn(&StoreFiles) -> Result<()> + 'a>;
        let config = "version: '1'\ndomains:\n  dev: {}\n";
        let writers: [(&str, DomainWrite<'_>); 4] = [
            (
                "append_domain_line",
                Box::new(|store| store.append_domain_line("dev", "{}")),
            ),
            (
                "rewrite_domain",
                Box::new(|store| store.rewrite_domain("dev", &[])),
            ),
            (
                "rewrite_domain_text",
                Box::new(|store| store.rewrite_domain_text("dev", "body")),
            ),
            (
                "ensure_domain_file",
                Box::new(|store| store.ensure_domain_file("dev").map(|_| ())),
            ),
        ];
        for (name, write) in writers {
            let (root, store) = testscratch::store_with("d8dc-writers", config, false);
            write(&store).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(
                root.join(".mulch/expertise/dev.jsonl").is_file(),
                "{name} created the file"
            );
            std::fs::remove_dir_all(&root).ok();
        }
    }

    /// Registration creates the missing directory along with the file
    /// (mulch-d8dc defect 1).
    #[test]
    fn register_domain_creates_a_missing_expertise_dir() {
        let (root, mut store) =
            testscratch::store_with("d8dc-register", "version: '1'\ndomains: {}\n", false);

        store.register_domain("greeter").expect("domain registered");

        let file = root.join(".mulch/expertise/greeter.jsonl");
        assert_eq!(std::fs::read_to_string(&file).expect("file"), "");
        assert!(store.domains().iter().any(|domain| domain == "greeter"));
        std::fs::remove_dir_all(&root).ok();
    }

    /// Registration writes the expertise file BEFORE the config
    /// (mulch-d8dc defect 2): a failed file leg leaves the config
    /// untouched. The old order left the domain registered without a
    /// file — a state `add` ("already exists"), `record` and
    /// `doctor --fix` could not recover from.
    #[test]
    fn register_domain_leaves_the_config_alone_when_the_file_write_fails() {
        let (root, mut store) =
            testscratch::store_with("d8dc-order", "version: '1'\ndomains: {}\n", true);
        // Block the file leg: the target path is a directory.
        std::fs::create_dir_all(root.join(".mulch/expertise/blocked.jsonl")).expect("block");
        let config_path = root.join(".mulch/mulch.config.yaml");
        let before = std::fs::read_to_string(&config_path).expect("config");

        let error = store.register_domain("blocked").expect_err("blocked path");

        assert!(
            matches!(error, Error::Write { .. }),
            "typed write error: {error:?}"
        );
        assert_eq!(
            std::fs::read_to_string(&config_path).expect("config"),
            before
        );
        assert!(!store.domains().iter().any(|domain| domain == "blocked"));
        std::fs::remove_dir_all(&root).ok();
    }

    /// Deletion writes the config BEFORE the unlink (mulch-cc4a, the
    /// mirror of registration's order): a failed unlink leaves the
    /// expertise file on disk — an orphan `doctor --fix` re-adopts —
    /// so no record is ever lost. The reverse order would leave a
    /// configured domain without its file, the unrecoverable state
    /// mulch-d8dc removed from registration.
    #[cfg(unix)]
    #[test]
    fn delete_domain_leaves_the_file_when_the_unlink_fails() {
        let (root, mut store) =
            testscratch::store_with("cc4a-delete", "version: '1'\ndomains:\n  dev: {}\n", true);
        let file = root.join(".mulch/expertise/dev.jsonl");
        std::fs::write(&file, "body\n").expect("domain file");
        let expertise = root.join(".mulch/expertise");
        let permissions = std::fs::metadata(&expertise)
            .expect("metadata")
            .permissions();
        let mut blocked = permissions.clone();
        blocked.set_readonly(true);
        std::fs::set_permissions(&expertise, blocked).expect("read-only");

        let blocked = store.delete_domain("dev");

        // restore first: every assertion below may panic, and the
        // scratch has to stay removable
        std::fs::set_permissions(&expertise, permissions).expect("writable again");
        let Err(error) = blocked else {
            // root unlinks through a read-only directory: the block
            // does not hold for that user
            std::fs::remove_dir_all(&root).ok();
            return;
        };
        assert!(
            matches!(error, Error::Remove { .. }),
            "typed remove error: {error:?}"
        );
        let StoreLocation::Open(reopened) = StoreFiles::locate(&root).expect("store opens") else {
            panic!("the scratch store stays open after a failed delete")
        };
        assert!(
            !reopened.domains().iter().any(|domain| domain == "dev"),
            "the config leg already ran"
        );
        assert_eq!(
            std::fs::read_to_string(&file).expect("file"),
            "body\n",
            "the unlink leg did not: the records stay on disk"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// The domain-name law (`validateDomainName`): the one table for
    /// the lib predicate (ready's private copy folded, mulch-d9b8).
    #[test]
    fn domain_names_follow_the_reference_regex() {
        for valid in ["d", "dev-loop", "dev_loop", "A1", "9"] {
            assert!(is_valid_domain(valid), "{valid}");
        }
        for invalid in [
            "",
            "-d",
            "_d",
            "bad name",
            "d.e",
            "__proto__",
            "d/",
            "src/roster.py",
        ] {
            assert!(!is_valid_domain(invalid), "{invalid}");
        }
    }
}
