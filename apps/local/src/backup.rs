//! Copies of the data folder, taken while the database is stopped.

use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result, ensure};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};

const KEEP: usize = 14;

fn existing(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut found: Vec<_> = fs::read_dir(dir)?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().ends_with(".tar.gz")))
        .collect();
    found.sort(); // the name starts with the time
    Ok(found)
}

pub fn due(dir: &Path) -> Result<bool> {
    let Some(newest) = existing(dir)?.pop() else { return Ok(true) };
    let age = SystemTime::now().duration_since(fs::metadata(newest)?.modified()?).unwrap_or_default();
    Ok(age > Duration::from_secs(20 * 3600))
}

pub fn create(data: &Path, dir: &Path) -> Result<PathBuf> {
    let file = dir.join(format!("businessos-{}.tar.gz", chrono::Utc::now().format("%Y%m%d-%H%M%S")));
    let partial = file.with_extension("partial");
    let mut archive = tar::Builder::new(GzEncoder::new(File::create(&partial)?, Compression::fast()));
    archive.append_dir_all("data", data)?;
    archive.into_inner()?.finish()?.sync_all()?;
    crate::rename(&partial, &file)?;
    let all = existing(dir)?;
    for old in &all[..all.len().saturating_sub(KEEP)] {
        fs::remove_file(old)?;
    }
    Ok(file)
}

/// Puts a backup in place. The present data is kept beside it; returns where.
pub fn restore(file: &Path, data: &Path) -> Result<Option<PathBuf>> {
    let base = data.parent().context("data folder")?;
    let incoming = base.join("restoring");
    if incoming.exists() {
        fs::remove_dir_all(&incoming)?;
    }
    let source = File::open(file).with_context(|| file.display().to_string())?;
    tar::Archive::new(GzDecoder::new(source)).unpack(&incoming).context("this backup is damaged")?;
    let new = incoming.join("data");
    ensure!(new.join("pg/PG_VERSION").exists(), "{} is not a BusinessOS backup", file.display());
    let old = data
        .exists()
        .then(|| base.join(format!("data-before-{}", chrono::Utc::now().format("%Y%m%d-%H%M%S"))));
    if let Some(old) = &old {
        crate::rename(data, old)?;
    }
    crate::rename(&new, data)?;
    fs::remove_dir_all(&incoming)?;
    Ok(old)
}
