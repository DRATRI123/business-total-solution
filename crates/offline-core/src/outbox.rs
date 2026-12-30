use businessos_contracts::sync::{Mutation, MutationResult, MutationStatus};
use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};

use crate::{
    documents::timestamp,
    error::{Error, Result},
    master::{decimal, uuid},
    store::Store,
};

pub(crate) const MAX_BATCH: usize = 100;
/// The server accepts bodies up to 2 MiB.
const MAX_BATCH_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub pending: i64,
    pub rejected: i64,
    pub affected: i64,
}

impl Store {
    /// The next mutations in creation order. Skips records whose customer (or order) was rejected or
    /// is queued behind them after a retry: the server could only refuse them.
    pub(crate) fn next_batch(&self) -> Result<Vec<Mutation>> {
        self.read(|c| {
            let mut st = c.prepare_cached(
                "SELECT o.mutation_id, o.kind, o.payload, o.created_at
                 FROM outbox o JOIN documents d ON d.id = o.document_id
                 WHERE o.status = 'pending' AND NOT EXISTS (
                   SELECT 1 FROM documents b JOIN outbox bo ON bo.mutation_id = b.mutation_id
                   WHERE b.id IN (d.customer_id, d.related_id)
                     AND (b.status = 'rejected' OR (b.status = 'pending' AND bo.seq > o.seq)))
                 ORDER BY o.seq LIMIT ?1",
            )?;
            let mut rows = st.query([MAX_BATCH as i64])?;
            let mut out = vec![];
            let mut bytes = 0;
            while let Some(r) = rows.next()? {
                let payload: String = r.get(2)?;
                bytes += payload.len() + 200;
                if bytes > MAX_BATCH_BYTES && !out.is_empty() {
                    break;
                }
                out.push(Mutation {
                    id: uuid(&r.get::<_, String>(0)?)?,
                    kind: r.get::<_, String>(1)?.parse().map_err(|_| Error::damaged("kind"))?,
                    payload: serde_json::from_str(&payload)?,
                    created_at: DateTime::parse_from_rfc3339(&r.get::<_, String>(3)?)
                        .map_err(|_| Error::damaged("timestamp"))?
                        .to_utc(),
                });
            }
            Ok(out)
        })
    }

    /// Records the server's verdicts. Only mutations in `sent` that are still open are settled.
    /// Returns (applied, rejected).
    pub(crate) fn settle(&self, sent: &[Mutation], results: &[MutationResult]) -> Result<(usize, usize)> {
        let now = timestamp(self.now());
        self.write(|tx| {
            let (mut applied, mut rejected) = (0, 0);
            for r in results.iter().filter(|r| sent.iter().any(|m| m.id == r.id)) {
                let id = r.id.to_string();
                let open: Option<(String, String, Option<String>)> = tx
                    .query_row(
                        "SELECT o.document_id, d.warnings, d.grand_total FROM outbox o JOIN documents d ON d.id = o.document_id
                         WHERE o.mutation_id = ?1 AND o.status = 'pending'",
                        [&id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                let Some((doc, warnings, local_total)) = open else { continue };
                let mut warnings: Vec<String> = serde_json::from_str(&warnings)?;
                warnings.extend(r.warnings.iter().cloned());
                match r.status {
                    MutationStatus::Applied => applied += 1,
                    MutationStatus::Rejected => rejected += 1,
                }
                let differs = match (r.grand_total, local_total) {
                    (Some(server), Some(local)) => decimal(&local)? != server,
                    _ => false,
                };
                tx.execute(
                    "UPDATE outbox SET status = ?2, settled_at = ?3 WHERE mutation_id = ?1",
                    [&id, r.status.as_str(), &now],
                )?;
                tx.execute(
                    "UPDATE documents SET status = ?2, settled_at = ?3, document_no = coalesce(document_no, ?4),
                       error_code = ?5, error_message = ?6, warnings = ?7, server_total = ?8, total_differs = ?9 WHERE id = ?1",
                    params![
                        doc,
                        r.status.as_str(),
                        now,
                        r.document_no,
                        r.error_code,
                        r.error_message,
                        serde_json::to_string(&warnings)?,
                        r.grand_total.map(|t| t.to_string()),
                        differs
                    ],
                )?;
            }
            Ok((applied, rejected))
        })
    }

    pub(crate) fn counts(&self) -> Result<Counts> {
        self.read(|c| {
            Ok(c.query_row(
                "SELECT count(*) FILTER (WHERE d.status = 'pending'), count(*) FILTER (WHERE d.status = 'rejected'),
                   count(*) FILTER (WHERE EXISTS (SELECT 1 FROM documents b
                     WHERE b.id IN (d.customer_id, d.related_id) AND b.status IN ('rejected','discarded')))
                 FROM documents d WHERE d.status IN ('pending','rejected')",
                [],
                |r| Ok(Counts { pending: r.get(0)?, rejected: r.get(1)?, affected: r.get(2)? }),
            )?)
        })
    }

    pub(crate) fn last_sync(&self) -> Result<(Option<DateTime<Utc>>, Option<Error>)> {
        self.read(|c| {
            let (at, error): (Option<String>, Option<String>) =
                c.query_row("SELECT last_success, last_error FROM sync_state", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
            Ok((
                at.and_then(|t| DateTime::parse_from_rfc3339(&t).ok()).map(|t| t.to_utc()),
                error.and_then(|e| serde_json::from_str(&e).ok()),
            ))
        })
    }

    pub(crate) fn sync_finished(&self, error: Option<&Error>) -> Result<()> {
        let now = timestamp(self.now());
        self.write(|tx| {
            match error {
                None => tx.execute("UPDATE sync_state SET last_success = ?1, last_error = NULL", [now])?,
                Some(e) => {
                    tx.execute("UPDATE sync_state SET last_error = ?1", [serde_json::to_string(e)?])?
                }
            };
            Ok(())
        })
    }
}
