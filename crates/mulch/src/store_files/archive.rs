//! The soft-archive family of [`StoreFiles`] — the banner law, the
//! transaction error, the archive/revive methods, and the stamp law.
//! Split from the store_files monolith (mulch-ad74): the FILE is the
//! friction, never the TYPE — one `impl StoreFiles` across files.

use serde_json::Value;

use super::{Error, Result, StoreFiles, atomic_write_typed};

/// The soft-archive banner (reference `ARCHIVE_BANNER`, archive.ts).
/// DEVIATION (README): the reference promotes its own binary — `Run
/// \`ml restore <id>\`` — while our shipped strings name THIS binary
/// (user directive 2026-10-13, the same law as the record retry-echo),
/// so ours reads `mulch restore`.
const ARCHIVE_BANNER: &str = "# ARCHIVED — not for active use. Run `mulch restore <id>` to revive.";

/// Which half of a two-file store transaction failed (mulch-4cde).
/// The variants name the HALF, not the order — [`StoreFiles::revive`]
/// writes the archive half first, [`StoreFiles::move_to_archive`] the
/// live half. Callers map each half onto their own parity-pinned
/// failure surface (they differ per command); [`Self::as_error`]
/// exposes the underlying store error for chain rendering.
#[derive(Debug, thiserror::Error)]
pub enum TransactionError {
    /// The live domain rewrite failed.
    #[error("live rewrite failed: {0}")]
    Live(#[source] Error),
    /// The soft-archive write failed.
    #[error("archive write failed: {0}")]
    Archive(#[source] Error),
}

impl TransactionError {
    /// The underlying store error of the failed half (what the
    /// commands' chain renderer prints — the wrapper's own Display
    /// never reaches a user surface).
    #[must_use]
    pub fn as_error(&self) -> &Error {
        match self {
            Self::Live(source) | Self::Archive(source) => source,
        }
    }
}

impl StoreFiles {
    /// Rewrites a domain's soft-archive (`writeArchiveFile`): the
    /// banner line, then compact JSON lines, one trailing newline
    /// after the last record — so an EMPTY record set still writes
    /// the banner plus newline (never the 0-byte empty of
    /// [`StoreFiles::rewrite_domain`]). No id is assigned: archived
    /// records keep the ids they carried, including none. Creates
    /// the archive directory when missing; writes through a temp
    /// file + rename.
    ///
    /// # Errors
    ///
    /// [`Error::Write`] on I/O.
    pub fn rewrite_archive(&self, domain: &str, records: &[Value]) -> Result<()> {
        let path = self.archive_path(domain);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| Error::Write {
                path: path.clone(),
                source,
            })?;
        }
        let mut body = String::from(ARCHIVE_BANNER);
        body.push('\n');
        for (index, record) in records.iter().enumerate() {
            if index > 0 {
                body.push('\n');
            }
            body.push_str(&serde_json::to_string(record).unwrap_or_default());
        }
        if !records.is_empty() {
            body.push('\n');
        }
        atomic_write_typed(&path, body.as_bytes())
    }

    /// Moves records into a domain's soft-archive (`archiveRecords`):
    /// stamps each record with the archive lifecycle fields (the
    /// private `stamp_archive_fields` law), merges the archive's
    /// existing records first, and rewrites — existing lines pass
    /// through byte-stably. Empty input is a no-op: no read, no
    /// write. The caller owns the source file's rewrite (and, in the
    /// reference,
    /// its lock).
    ///
    /// # Errors
    ///
    /// [`Error::Read`] / [`Error::Write`] on I/O,
    /// [`Error::MalformedLine`] / [`Error::NotAnObject`] for
    /// unparsable existing archive lines.
    pub fn archive_records(
        &self,
        domain: &str,
        records: &[Value],
        now: &str,
        reason: &str,
    ) -> Result<()> {
        if records.is_empty() {
            return Ok(());
        }
        let stamped: Vec<Value> = records
            .iter()
            .map(|record| stamp_archive_fields(record, now, reason))
            .collect();
        let mut merged: Vec<Value> = self
            .read_archive(domain)?
            .into_iter()
            .map(|line| line.record)
            .collect();
        merged.extend(stamped);
        self.rewrite_archive(domain, &merged)
    }

    /// Moves records live→archive in one transaction (mulch-4cde):
    /// rewrites the live domain file with `keep`, then merges
    /// `archived` into the soft archive under the stamp law
    /// (`now`/`reason`, existing-first, `??` spare). The projection
    /// to the record sets stays at the call site — it differs per
    /// command; this seam owns the ORDER and the failure window.
    /// Callers hold the store writer lock across the whole cycle.
    ///
    /// # Errors
    ///
    /// [`TransactionError::Live`] when the live rewrite fails (the
    /// archive is untouched); [`TransactionError::Archive`] when the
    /// archive write fails AFTER the live rewrite — the documented
    /// window: the live file is already rewritten, so the moved
    /// records are neither live nor archived (the reference's
    /// append-after-write has the same window; a rollback seam would
    /// change failure behaviour the parity laws pin).
    pub fn move_to_archive(
        &self,
        domain: &str,
        keep: &[Value],
        archived: &[Value],
        now: &str,
        reason: &str,
    ) -> std::result::Result<(), TransactionError> {
        self.rewrite_domain(domain, keep)
            .map_err(TransactionError::Live)?;
        self.archive_records(domain, archived, now, reason)
            .map_err(TransactionError::Archive)
    }

    /// Revives records archive→live in one transaction (mulch-4cde):
    /// rewrites the soft archive with `remaining` FIRST, then the
    /// live domain file with `restored` — the reverse order of
    /// [`StoreFiles::move_to_archive`], pinning the reference's
    /// restore sequence under one owner. The caller strips the
    /// archive lifecycle fields and computes both sets; the seam owns
    /// the order and the failure window (an archive-side success
    /// followed by a live failure leaves the record spliced out of
    /// the archive but not live — same window the reference has).
    ///
    /// # Errors
    ///
    /// [`TransactionError::Archive`] when the archive splice fails
    /// (the live file is untouched); [`TransactionError::Live`] when
    /// the live rewrite fails after the splice.
    pub fn revive(
        &self,
        domain: &str,
        remaining: &[Value],
        restored: &[Value],
    ) -> std::result::Result<(), TransactionError> {
        self.rewrite_archive(domain, remaining)
            .map_err(TransactionError::Archive)?;
        self.rewrite_domain(domain, restored)
            .map_err(TransactionError::Live)
    }
}

/// Stamps one record with the soft-archive lifecycle fields
/// (`{ ...r, status: "archived", archived_at: r.archived_at ?? now,
/// archive_reason: r.archive_reason ?? reason }`): keys already on
/// the record keep their position — `status` always (its value is
/// replaced), `archived_at` / `archive_reason` while non-null (JS
/// `??` falls through on null AND absent, so a pre-existing stamp
/// from a restore rollback survives) — and absent keys append in
/// write order: status, archived_at, archive_reason.
///
/// A NON-OBJECT record coerces to an object of only the three stamps
/// (`{...r}` on a primitive boxes it, so the payload is lost) —
/// unreachable from the strict readers, which reject non-objects
/// before any write.
fn stamp_archive_fields(record: &Value, now: &str, reason: &str) -> Value {
    let mut object = record.as_object().cloned().unwrap_or_default();
    object.insert("status".into(), Value::String("archived".into()));
    for (key, fallback) in [("archived_at", now), ("archive_reason", reason)] {
        let survives = object.get(key).is_some_and(|value| !value.is_null());
        if !survives {
            object.insert(key.into(), Value::String(fallback.into()));
        }
    }
    Value::Object(object)
}
#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::store_files::tests::scratch;

    #[test]
    fn rewrite_archive_empty_is_banner_only() {
        let (root, store) = scratch("empty");
        store.rewrite_archive("dev", &[]).expect("write");
        let bytes = std::fs::read(root.join(".mulch/archive/dev.jsonl")).expect("archive exists");
        // 71 bytes: the probed 68-byte banner+newline (ml) plus the
        // three extra bytes of our `mulch` restore hint — never the
        // 0-byte empty of the live-file writer.
        assert_eq!(bytes.len(), 71);
        assert_eq!(
            String::from_utf8(bytes).expect("utf-8"),
            "# ARCHIVED — not for active use. Run `mulch restore <id>` to revive.\n"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn rewrite_archive_writes_banner_plus_compact_lines_without_ids() {
        let (root, store) = scratch("lines");
        // no archive directory exists yet — the write creates it
        store
            .rewrite_archive("dev", &[
                json!({"id": "a", "type": "pattern", "name": "one"}),
                json!({"type": "convention", "content": "no id"}),
            ])
            .expect("write");
        let text = std::fs::read_to_string(root.join(".mulch/archive/dev.jsonl")).expect("archive");
        assert_eq!(
            text,
            "# ARCHIVED — not for active use. Run `mulch restore <id>` to revive.\n\
             {\"id\":\"a\",\"type\":\"pattern\",\"name\":\"one\"}\n\
             {\"type\":\"convention\",\"content\":\"no id\"}\n"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn archive_records_stamps_appending_absent_and_sparing_present() {
        let (root, store) = scratch("stamp");
        store
            .archive_records(
                "dev",
                &[
                    json!({"id": "fresh", "type": "pattern", "name": "n", "recorded_at": "2020-01-02T03:04:05.678Z"}),
                    json!({"id": "re", "type": "pattern", "name": "m", "status": "active", "recorded_at": "2020-02-02T00:00:00.000Z", "archived_at": "2021-05-05T05:05:05.005Z", "archive_reason": "manual: rollback"}),
                    json!({"id": "nul", "type": "pattern", "name": "k", "archived_at": null}),
                ],
                "2026-10-24T11:02:49.753Z",
                "stale",
            )
            .expect("archive");
        let text = std::fs::read_to_string(root.join(".mulch/archive/dev.jsonl")).expect("archive");
        let lines: Vec<&str> = text.lines().skip(1).collect();
        // probed: absent keys APPEND at object end, in write order
        assert_eq!(
            lines[0],
            "{\"id\":\"fresh\",\"type\":\"pattern\",\"name\":\"n\",\"recorded_at\":\"2020-01-02T03:04:05.678Z\",\"status\":\"archived\",\"archived_at\":\"2026-10-24T11:02:49.753Z\",\"archive_reason\":\"stale\"}"
        );
        // probed: pre-existing stamps survive ??; status is replaced
        // IN PLACE (key position preserved, value overwritten)
        assert_eq!(
            lines[1],
            "{\"id\":\"re\",\"type\":\"pattern\",\"name\":\"m\",\"status\":\"archived\",\"recorded_at\":\"2020-02-02T00:00:00.000Z\",\"archived_at\":\"2021-05-05T05:05:05.005Z\",\"archive_reason\":\"manual: rollback\"}"
        );
        // ?? falls through on null too — the key keeps its position
        // and takes the fallback value
        assert_eq!(
            lines[2],
            "{\"id\":\"nul\",\"type\":\"pattern\",\"name\":\"k\",\"archived_at\":\"2026-10-24T11:02:49.753Z\",\"status\":\"archived\",\"archive_reason\":\"stale\"}"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn archive_records_merges_existing_first() {
        let (root, store) = scratch("merge");
        store
            .archive_records(
                "dev",
                &[json!({"id": "one", "type": "pattern", "name": "a"})],
                "2026-01-01T00:00:00.000Z",
                "stale",
            )
            .expect("first archive");
        store
            .archive_records(
                "dev",
                &[json!({"id": "two", "type": "pattern", "name": "b"})],
                "2026-01-02T00:00:00.000Z",
                "stale",
            )
            .expect("second archive");
        let text = std::fs::read_to_string(root.join(".mulch/archive/dev.jsonl")).expect("archive");
        let lines: Vec<&str> = text.lines().skip(1).collect();
        // probed: [...existing, ...stamped] — the first prune's line
        // passes through byte-stably, the new one appends
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("\"id\":\"one\""));
        assert!(lines[1].contains("\"id\":\"two\""));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn archive_records_empty_input_is_a_no_op() {
        let (root, store) = scratch("noop");
        store
            .archive_records("dev", &[], "2026-01-01T00:00:00.000Z", "stale")
            .expect("noop");
        // no read, no write — not even the archive directory appears
        assert!(!root.join(".mulch/archive/dev.jsonl").exists());
        std::fs::remove_dir_all(&root).ok();
    }

    /// The transaction seam names the failed half (mulch-4cde): one
    /// failure test per direction covers what per-command byte
    /// fixtures cannot — which write gave up.
    #[test]
    fn move_to_archive_names_the_failed_half() {
        // Live half: the domain file path occupied by a directory —
        // the rename fails, the archive is untouched.
        let (root, store) = scratch("tx-live");
        std::fs::create_dir_all(root.join(".mulch/expertise")).expect("expertise dir");
        std::fs::create_dir_all(root.join(".mulch/expertise/dev.jsonl")).expect("block");
        let error = store
            .move_to_archive(
                "dev",
                &[],
                &[json!({"id": "a"})],
                "2026-01-01T00:00:00.000Z",
                "stale",
            )
            .expect_err("live write fails");
        assert!(matches!(error, TransactionError::Live(_)));
        assert!(!root.join(".mulch/archive/dev.jsonl").exists());
        std::fs::remove_dir_all(&root).ok();

        // Archive half: `archive` exists as a regular file — the
        // archive half fails AFTER the live rewrite succeeded: the
        // documented window (live already rewritten, records moved
        // nowhere).
        let (root, store) = scratch("tx-archive");
        std::fs::create_dir_all(root.join(".mulch/expertise")).expect("expertise dir");
        std::fs::write(root.join(".mulch/archive"), b"not a dir").expect("block");
        let error = store
            .move_to_archive(
                "dev",
                &[],
                &[json!({"id": "a"})],
                "2026-01-01T00:00:00.000Z",
                "stale",
            )
            .expect_err("archive write fails");
        assert!(matches!(error, TransactionError::Archive(_)));
        assert_eq!(
            std::fs::metadata(root.join(".mulch/expertise/dev.jsonl"))
                .expect("live already rewritten")
                .len(),
            0
        );
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn revive_names_the_failed_half() {
        // Archive half first: blocked archive — the live file is
        // never touched.
        let (root, store) = scratch("tx-revive-archive");
        std::fs::create_dir_all(root.join(".mulch/expertise")).expect("expertise dir");
        std::fs::write(root.join(".mulch/archive"), b"not a dir").expect("block");
        let error = store
            .revive("dev", &[], &[json!({"id": "a"})])
            .expect_err("archive splice fails");
        assert!(matches!(error, TransactionError::Archive(_)));
        assert!(!root.join(".mulch/expertise/dev.jsonl").exists());
        std::fs::remove_dir_all(&root).ok();

        // Live half: the domain file blocked — the archive splice
        // already landed (remaining set = banner only).
        let (root, store) = scratch("tx-revive-live");
        std::fs::create_dir_all(root.join(".mulch/expertise")).expect("expertise dir");
        std::fs::create_dir_all(root.join(".mulch/archive")).expect("archive dir");
        std::fs::write(
            root.join(".mulch/archive/dev.jsonl"),
            concat!(
                "# ARCHIVED — not for active use. Run `mulch restore <id>` to revive.\n",
                "{\"id\":\"a\"}\n",
            ),
        )
        .expect("archive seed");
        std::fs::create_dir_all(root.join(".mulch/expertise/dev.jsonl")).expect("block");
        let error = store
            .revive("dev", &[], &[json!({"id": "a"})])
            .expect_err("live write fails");
        assert!(matches!(error, TransactionError::Live(_)));
        assert_eq!(
            std::fs::read_to_string(root.join(".mulch/archive/dev.jsonl"))
                .expect("archive spliced"),
            "# ARCHIVED — not for active use. Run `mulch restore <id>` to revive.\n"
        );
        std::fs::remove_dir_all(&root).ok();
    }
}
