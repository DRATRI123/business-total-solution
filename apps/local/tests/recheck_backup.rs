//! Independent review of the backups: retention, clock errors, damaged and half-finished copies.
#[path = "../src/backup.rs"]
mod backup;

use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

pub fn rename(from: &Path, to: &Path) -> anyhow::Result<()> {
    Ok(fs::rename(from, to)?)
}

struct Folder(PathBuf);
impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("businessos-recheck-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("data/pg")).unwrap();
        fs::create_dir_all(dir.join("backups")).unwrap();
        fs::write(dir.join("data/pg/PG_VERSION"), "16\n").unwrap();
        fs::write(dir.join("data/secrets.json"), "{}").unwrap();
        fs::write(dir.join("data/pg/table"), "ledger 1000.00\n".repeat(500)).unwrap();
        Self(dir)
    }
    fn data(&self) -> PathBuf {
        self.0.join("data")
    }
    fn backups(&self) -> PathBuf {
        self.0.join("backups")
    }
    fn put(&self, name: &str, age_hours: i64) -> PathBuf {
        let path = self.backups().join(name);
        let file = File::create(&path).unwrap();
        let span = Duration::from_secs(age_hours.unsigned_abs() * 3600);
        let now = SystemTime::now();
        file.set_modified(if age_hours < 0 { now + span } else { now - span }).unwrap();
        path
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The normal case: 14 stay, the oldest goes, and a copy restores.
#[test]
fn fourteen_are_kept_and_restore() {
    let f = Folder::new("normal");
    let old: Vec<_> =
        (0..14).map(|n| f.put(&format!("businessos-202601{:02}-000000.tar.gz", n + 1), 1000 - n)).collect();
    let made = backup::create(&f.data(), &f.backups()).unwrap();
    assert!(made.exists() && !old[0].exists() && old[1].exists());
    assert!(!backup::due(&f.backups()).unwrap());
    fs::write(f.data().join("pg/table"), "changed").unwrap();
    let kept = backup::restore(&made, &f.data()).unwrap().unwrap();
    assert!(fs::read_to_string(f.data().join("pg/table")).unwrap().starts_with("ledger"));
    assert_eq!(fs::read_to_string(kept.join("pg/table")).unwrap(), "changed");
}

/// A PC with an empty clock battery starts in the past. The copy just made must not be the one retention removes.
#[test]
fn a_clock_in_the_past_keeps_the_new_backup() {
    let f = Folder::new("past");
    for n in 0..14 {
        f.put(&format!("businessos-209901{:02}-000000.tar.gz", n + 1), 24);
    }
    let made = backup::create(&f.data(), &f.backups()).unwrap();
    assert!(made.exists(), "{} was reported as made, but retention deleted it", made.display());
}

/// One start with the clock years ahead must not end the daily backups once the clock is right again.
#[test]
fn a_clock_once_in_the_future_does_not_end_the_backups() {
    let f = Folder::new("future");
    f.put("businessos-20260101-000000.tar.gz", 24 * 300);
    f.put("businessos-20990101-000000.tar.gz", -24 * 365 * 70);
    assert!(backup::due(&f.backups()).unwrap(), "no daily backup until the year 2099");
}

/// Copies the owner put there under names of their own are not ours to delete.
#[test]
fn files_with_other_names_are_left_alone() {
    let f = Folder::new("names");
    let own = f.put("before the audit.tar.gz", 24 * 90);
    for n in 0..14 {
        f.put(&format!("businessos-202601{:02}-000000.tar.gz", n + 1), 24);
    }
    backup::create(&f.data(), &f.backups()).unwrap();
    assert!(own.exists(), "the owner's file was deleted");
}

/// A renamed old copy sorts last; it must not make every start take a backup and so push out 14 good days.
#[test]
fn a_renamed_copy_does_not_make_every_start_due() {
    let f = Folder::new("renamed");
    f.put("year end.tar.gz", 24 * 90);
    backup::create(&f.data(), &f.backups()).unwrap();
    assert!(!backup::due(&f.backups()).unwrap(), "due again right after a backup");
}

/// A failed copy (disk full, file in use) must not keep its space.
#[test]
fn a_failed_backup_leaves_nothing_behind() {
    let f = Folder::new("failed");
    assert!(backup::create(&f.0.join("not there"), &f.backups()).is_err());
    let left: Vec<_> = fs::read_dir(f.backups()).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert!(left.is_empty(), "left behind: {left:?}");
}

/// Restoring checks the checksum that gzip carries.
#[test]
fn a_damaged_backup_is_refused() {
    let f = Folder::new("damaged");
    let good = backup::create(&f.data(), &f.backups()).unwrap();
    let mut tar = Vec::new();
    flate2::read::GzDecoder::new(File::open(&good).unwrap()).read_to_end(&mut tar).unwrap();
    // Uncompressed blocks, so that one flipped bit changes one byte of a table, as it can in any gzip file.
    let bad = f.0.join("bad.tar.gz");
    let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::none());
    out.write_all(&tar).unwrap();
    let mut bytes = out.finish().unwrap();
    let at = bytes.windows(14).position(|w| w == b"ledger 1000.00").unwrap() + 7;
    bytes[at] ^= 0x08; // 1000.00 becomes 9000.00
    let mut sum = Vec::new();
    assert!(flate2::read::GzDecoder::new(&bytes[..]).read_to_end(&mut sum).is_err(), "gzip itself notices");
    fs::write(&bad, bytes).unwrap();
    let result = backup::restore(&bad, &f.data());
    let table = fs::read_to_string(f.data().join("pg/table")).unwrap();
    assert!(result.is_err(), "restored without complaint, first record now: {}", &table[..14]);
}

/// A restore cut short at any point ends with the backup or the data from before, never with nothing.
#[test]
fn an_interrupted_restore_is_finished() {
    let f = Folder::new("interrupted");
    // Between the two renames.
    fs::create_dir_all(f.0.join("restoring")).unwrap();
    fs::rename(f.data(), f.0.join("restoring/data")).unwrap();
    fs::create_dir_all(f.0.join("data-before-20260101-000000/pg")).unwrap();
    backup::recover(&f.data()).unwrap();
    assert!(f.data().join("pg/PG_VERSION").exists() && !f.0.join("restoring").exists());
    // While unpacking: what is there is not complete.
    fs::create_dir_all(f.0.join("restoring.partial/data/pg")).unwrap();
    backup::recover(&f.data()).unwrap();
    assert!(f.data().join("pg/table").exists() && !f.0.join("restoring.partial").exists());
    // Only the data from before is left.
    fs::remove_dir_all(f.data()).unwrap();
    let problem = backup::recover(&f.data()).unwrap_err().to_string();
    assert!(problem.contains("data-before-20260101-000000"), "{problem}");
}

/// Several copies of one day do not push out the days before.
#[test]
fn many_copies_in_a_day_keep_the_other_days() {
    let f = Folder::new("many");
    for n in 1..=13 {
        f.put(&format!("businessos-202601{n:02}-000000.tar.gz"), 1000);
        f.put(&format!("businessos-202601{n:02}-120000.tar.gz"), 1000);
    }
    let today = chrono::Utc::now().format("%Y%m%d");
    for n in 0..20 {
        f.put(&format!("businessos-{today}-0000{n:02}.tar.gz"), 1);
    }
    backup::create(&f.data(), &f.backups()).unwrap();
    let left: Vec<_> = fs::read_dir(f.backups())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.contains("-202601"))
        .collect();
    assert!(left.len() == 13 && left.iter().all(|n| n.contains("-120000")), "{left:?}");
}

/// A truncated copy is refused and the present data stays.
#[test]
fn a_truncated_backup_changes_nothing() {
    let f = Folder::new("truncated");
    let good = backup::create(&f.data(), &f.backups()).unwrap();
    let bytes = fs::read(&good).unwrap();
    let bad = f.0.join("bad.tar.gz");
    for part in [0, 10, bytes.len() / 2, bytes.len() * 9 / 10] {
        fs::write(&bad, &bytes[..part]).unwrap();
        assert!(backup::restore(&bad, &f.data()).is_err(), "{part} bytes");
        assert!(f.data().join("pg/PG_VERSION").exists());
    }
}

/// Without a database there is nothing to back up. A copy that `restore` refuses must not take a good one's place.
#[test]
fn a_backup_without_a_database_is_refused() {
    let f = Folder::new("empty");
    fs::remove_dir_all(f.data().join("pg")).unwrap();
    assert!(backup::create(&f.data(), &f.backups()).is_err(), "made a copy that cannot be restored");
}

/// Entries that point out of the folder are not written there.
#[test]
fn an_archive_cannot_write_elsewhere() {
    let f = Folder::new("escape");
    let bad = f.0.join("bad.tar.gz");
    let mut out = tar::Builder::new(flate2::write::GzEncoder::new(
        File::create(&bad).unwrap(),
        flate2::Compression::fast(),
    ));
    let mut add = |path: &str, link: Option<&str>| {
        let mut h = tar::Header::new_gnu();
        h.as_gnu_mut().unwrap().name[..path.len()].copy_from_slice(path.as_bytes());
        h.set_mode(0o644);
        h.set_size(if link.is_some() { 0 } else { 4 });
        if let Some(to) = link {
            h.set_entry_type(tar::EntryType::Symlink);
            h.set_link_name(to).unwrap();
        }
        h.set_cksum();
        out.append(&h, if link.is_some() { &b""[..] } else { &b"evil"[..] }).unwrap();
    };
    add("data/pg/PG_VERSION", None);
    add("../../escaped1", None);
    add("data/../../escaped2", None);
    add("data/way", Some("../.."));
    add("data/way/escaped3", None);
    out.into_inner().unwrap().finish().unwrap();
    println!("{:?}", backup::restore(&bad, &f.data()));
    for base in [&f.0, f.0.parent().unwrap()] {
        for n in 1..4 {
            assert!(!base.join(format!("escaped{n}")).exists(), "{n}");
        }
    }
}
