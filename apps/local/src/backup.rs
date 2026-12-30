//! Copies of the data folder, taken while the database is stopped.

use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result, bail, ensure};
use chrono::{NaiveDateTime, Utc};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};

const KEEP_DAYS: usize = 14;
const NAME: &str = "businessos-%Y%m%d-%H%M%S.tar.gz";

/// Our own backups with their time, the oldest first. Files with other names belong to the owner.
fn existing(dir: &Path) -> Result<Vec<(NaiveDateTime, PathBuf)>> {
    let mut found: Vec<_> = fs::read_dir(dir)?
        .filter_map(|e| {
            let e = e.ok()?;
            Some((NaiveDateTime::parse_from_str(e.file_name().to_str()?, NAME).ok()?, e.path()))
        })
        .collect();
    found.sort();
    Ok(found)
}

pub fn due(dir: &Path) -> Result<bool> {
    let now = SystemTime::now();
    for (_, file) in existing(dir)? {
        // One from the future says nothing: the clock was wrong when it was made.
        if let Ok(age) = now.duration_since(fs::metadata(file)?.modified()?)
            && age < Duration::from_secs(20 * 3600)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

pub fn create(data: &Path, dir: &Path) -> Result<PathBuf> {
    ensure!(data.join("pg/PG_VERSION").exists(), "there is nothing to back up yet");
    // Left by a copy that was cut short.
    for old in fs::read_dir(dir)?.flatten() {
        let name = old.file_name().to_string_lossy().into_owned();
        if name.starts_with("businessos-") && name.ends_with(".partial") {
            fs::remove_file(old.path())?;
        }
    }
    let now = Utc::now().naive_utc();
    let file = dir.join(now.format(NAME).to_string());
    let partial = file.with_extension("partial");
    let written = write(data, &partial).and_then(|()| crate::rename(&partial, &file));
    if written.is_err() {
        let _ = fs::remove_file(&partial);
    }
    written?;
    remove_old(dir, now, &file)?;
    Ok(file)
}

fn write(data: &Path, to: &Path) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    // It holds the passwords. On Windows the folder belongs to this user alone.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut archive = tar::Builder::new(GzEncoder::new(options.open(to)?, Compression::fast()));
    archive.append_dir_all("data", data)?;
    archive.into_inner()?.finish()?.sync_all()?;
    // Read back in full: gzip carries a checksum.
    io::copy(&mut GzDecoder::new(File::open(to)?), &mut io::sink()).context("the new backup is damaged")?;
    Ok(())
}

/// Keeps today's copies and the last one of each day before, 14 days in all.
fn remove_old(dir: &Path, now: NaiveDateTime, made: &Path) -> Result<()> {
    let mut all = existing(dir)?;
    all.sort_by_key(|(at, _)| (*at <= now, *at)); // those of a wrong clock go first
    let mut days = BTreeSet::from([now.date()]);
    for (at, file) in all.iter().rev() {
        let keep =
            file == made || at.date() == now.date() || (days.len() < KEEP_DAYS && days.insert(at.date()));
        if !keep {
            fs::remove_file(file)?;
        }
    }
    Ok(())
}

/// Puts a backup in place. The present data is kept beside it; returns where.
pub fn restore(file: &Path, data: &Path) -> Result<Option<PathBuf>> {
    let base = data.parent().context("data folder")?;
    let (partial, incoming) = (base.join("restoring.partial"), base.join("restoring"));
    for old in [&partial, &incoming] {
        if old.exists() {
            fs::remove_dir_all(old)?;
        }
    }
    let unpacked = unpack(file, &partial);
    if unpacked.is_err() {
        let _ = fs::remove_dir_all(&partial);
    }
    unpacked?;
    // From here on `recover` finishes the work if it is cut short.
    crate::rename(&partial, &incoming)?;
    let old = data.exists().then(|| base.join(format!("data-before-{}", Utc::now().format("%Y%m%d-%H%M%S"))));
    if let Some(old) = &old {
        crate::rename(data, old)?;
    }
    if let Err(e) = crate::rename(&incoming.join("data"), data) {
        if let Some(old) = &old {
            crate::rename(old, data)?;
        }
        return Err(e.context("the backup was not restored; the data is as before"));
    }
    fs::remove_dir_all(&incoming)?;
    Ok(old)
}

fn unpack(file: &Path, to: &Path) -> Result<()> {
    let source = File::open(file).with_context(|| file.display().to_string())?;
    let mut archive = tar::Archive::new(GzDecoder::new(source));
    archive.unpack(to).context("this backup is damaged")?;
    // The checksum stands at the very end, behind what tar reads.
    io::copy(&mut archive.into_inner(), &mut io::sink()).context("this backup is damaged")?;
    ensure!(to.join("data/pg/PG_VERSION").exists(), "{} is not a BusinessOS backup", file.display());
    sync(to)
}

/// Puts every file on the disk, so that a power cut after the next rename loses nothing.
pub fn sync(dir: &Path) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            sync(&entry.path())?;
        } else if entry.file_type()?.is_file() {
            OpenOptions::new().append(true).open(entry.path())?.sync_all()?;
        }
    }
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    Ok(())
}

/// Finishes a restore that was cut short. Never lets a new, empty business take the place of data that is still there.
pub fn recover(data: &Path) -> Result<()> {
    let base = data.parent().context("data folder")?;
    let incoming = base.join("restoring");
    if !data.exists() {
        if incoming.join("data/pg/PG_VERSION").exists() {
            println!("Finishing the restore that was interrupted ...");
            crate::rename(&incoming.join("data"), data)?;
        } else {
            let kept = fs::read_dir(base)?
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("data-before-")))
                .max();
            if let Some(kept) = kept {
                bail!(
                    "the folder {} is missing. Restore a backup, or rename {} to \"data\"",
                    data.display(),
                    kept.display()
                );
            }
        }
    }
    for left in [incoming, base.join("restoring.partial")] {
        if left.exists() {
            fs::remove_dir_all(left)?;
        }
    }
    Ok(())
}
