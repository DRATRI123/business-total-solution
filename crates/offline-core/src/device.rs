use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
};

use businessos_contracts::sync::Device;
use businessos_domain::numbering::{document_no, fiscal_year, parse_document_no};
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    error::{Error, Result},
    store::{Store, local_date, meta, profile, set_meta},
};

/// Kept unencrypted beside the databases, because two accounts on one machine cannot read each
/// other's: it stops them from numbering bills in the same series, and outlives a wiped store.
#[derive(Default, Serialize, Deserialize)]
struct Claim {
    store: Option<String>,
    /// "series/fiscal year" -> last serial used
    serials: BTreeMap<String, i64>,
}

fn claim_path(dir: &Path, device: Uuid) -> PathBuf {
    dir.join(format!("till-{device}.json"))
}

fn read_claim(dir: &Path, device: Uuid) -> Result<Claim> {
    match std::fs::read(claim_path(dir, device)) {
        Ok(b) => serde_json::from_slice(&b).map_err(|_| Error::damaged("till file")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Claim::default()),
        Err(e) => Err(e.into()),
    }
}

fn write_claim(dir: &Path, device: Uuid, claim: &Claim) -> Result<()> {
    let path = claim_path(dir, device);
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(&serde_json::to_vec(claim)?)?;
    f.sync_all()?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

pub(crate) fn current(c: &Connection) -> Result<Option<Device>> {
    meta(c, "device")
}

/// Giving a till back takes two steps so that a crash in between leaves it with its old owner:
/// the serials are recorded first, the owner is cleared once the store has let go of it.
pub(crate) struct Release(Uuid, Claim);

impl Release {
    pub(crate) fn record(c: &Connection, dir: &Path) -> Result<Option<Self>> {
        let Some(device) = current(c)? else { return Ok(None) };
        let mut claim = read_claim(dir, device.id)?;
        let mut st = c.prepare(
            "SELECT series || '/' || fiscal_year, last_serial FROM invoice_serials WHERE series = ?1",
        )?;
        for row in st.query_map([&device.code], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
            let (key, serial) = row?;
            let e = claim.serials.entry(key).or_default();
            *e = serial.max(*e);
        }
        write_claim(dir, device.id, &claim)?;
        Ok(Some(Self(device.id, claim)))
    }

    pub(crate) fn finish(mut self, dir: &Path) -> Result<()> {
        self.1.store = None;
        write_claim(dir, self.0, &self.1)
    }
}

/// Serials only ever move forward.
fn raise_serial(c: &Connection, series: &str, fy: &str, serial: i64) -> Result<()> {
    c.execute(
        "INSERT INTO invoice_serials VALUES (?1, ?2, ?3)
         ON CONFLICT DO UPDATE SET last_serial = max(last_serial, excluded.last_serial)",
        params![series, fy, serial],
    )?;
    Ok(())
}

fn last_serial(c: &Connection, series: &str, fy: &str) -> Result<i64> {
    Ok(c.query_row(
        "SELECT last_serial FROM invoice_serials WHERE series = ?1 AND fiscal_year = ?2",
        [series, fy],
        |r| r.get(0),
    )
    .optional()?
    .unwrap_or(0))
}

/// Takes the next bill number. Gapless because it commits or rolls back with the bill.
pub(crate) fn next_bill_no(c: &Connection, device: &Device, date: NaiveDate) -> Result<String> {
    let fy = fiscal_year(date);
    let next = last_serial(c, &device.code, &fy)? + 1;
    let no = document_no(&device.code, date, next);
    if parse_document_no(&no, &device.code, date) != Some(next) {
        return Err(Error::InvalidState(format!("bill numbers of series {} are used up", device.code)));
    }
    raise_serial(c, &device.code, &fy, next)?;
    Ok(no)
}

impl Store {
    pub fn device(&self) -> Result<Option<Device>> {
        self.read(current)
    }

    /// Fiscal year of today, in the organization's timezone.
    pub fn current_fiscal_year(&self) -> Result<String> {
        self.read(|c| Ok(fiscal_year(local_date(&profile(c)?, self.now())?)))
    }

    /// Makes this store bill as `device`, freshly returned by the server. Numbering continues from the
    /// highest serial known to the server, to this store, or to a store wiped on this machine.
    pub fn assign_device(&self, device: &Device) -> Result<()> {
        let c = device.code.as_bytes();
        if c.len() != 3 || !c[0].is_ascii_uppercase() || !c[1..].iter().all(u8::is_ascii_digit) {
            return Err(Error::invalid("device.code", "is not a letter and two digits"));
        }
        if !device.is_active {
            return Err(Error::DeviceInactive);
        }
        let fy = self.current_fiscal_year()?;
        let replacing = self.device()?.is_some_and(|d| d.id != device.id);
        let store_name = self.identity().file_name();
        let mut claim = read_claim(self.dir(), device.id)?;
        if claim.store.as_ref().is_some_and(|s| *s != store_name) {
            return Err(Error::DeviceInUse);
        }
        claim.store = Some(store_name);
        write_claim(self.dir(), device.id, &claim)?;
        let release = if replacing { self.read(|c| Release::record(c, self.dir()))? } else { None };
        self.write(|tx| {
            for (key, serial) in &claim.serials {
                if let Some((series, year)) = key.split_once('/') {
                    raise_serial(tx, series, year, *serial)?;
                }
            }
            raise_serial(tx, &device.code, &fy, device.last_invoice_serial.max(0))?;
            set_meta(tx, "device", device)
        })?;
        release.map_or(Ok(()), |r| r.finish(self.dir()))
    }

    /// Stops billing from this store so another account on this machine can take the till over.
    pub fn release_device(&self) -> Result<()> {
        let release = self.write(|tx| {
            let count: i64 = tx.query_row(
                "SELECT count(*) FROM documents WHERE kind = 'pos_sale.create' AND status IN ('pending','rejected')",
                [],
                |r| r.get(0),
            )?;
            if count > 0 {
                return Err(Error::PendingItems { count });
            }
            let release = Release::record(tx, self.dir())?;
            tx.execute("DELETE FROM meta WHERE key = 'device'", [])?;
            Ok(release)
        })?;
        release.map_or(Ok(()), |r| r.finish(self.dir()))
    }

    /// The serial the next bill of today would get.
    pub fn next_invoice_serial(&self) -> Result<i64> {
        self.read(|c| {
            let device = current(c)?.ok_or(Error::DeviceNotAssigned)?;
            let fy = fiscal_year(local_date(&profile(c)?, self.now())?);
            Ok(last_serial(c, &device.code, &fy)? + 1)
        })
    }

    /// Takes over the server's view of the assigned till. `fy_at_request` guards against a serial of
    /// the old fiscal year arriving after midnight on 1 April.
    pub(crate) fn refresh_device(&self, devices: &[Device], fy_at_request: &str) -> Result<()> {
        let today = self.current_fiscal_year()?;
        self.write(|tx| {
            let Some(mut mine) = current(tx)? else { return Ok(()) };
            match devices.iter().find(|d| d.id == mine.id) {
                // The series never changes under a till that has printed bills.
                Some(d) if d.code == mine.code => {
                    if today == fy_at_request {
                        raise_serial(tx, &d.code, &today, d.last_invoice_serial.max(0))?;
                    }
                    mine = d.clone();
                }
                _ => mine.is_active = false,
            }
            set_meta(tx, "device", &mine)
        })
    }
}
