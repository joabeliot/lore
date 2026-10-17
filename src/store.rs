// Safe writes for shared state (ADR 0001 D3, finding F4).
//
// Every write goes to a temp file in the same directory and is renamed over
// the target, so a reader (or a crash) never sees a half-written file.
// `ticket.json` read-modify-writes happen inside an exclusive advisory lock,
// so two agents adding tickets at once can't lose one of them. The lock file
// lives in ~/.lore/locks/, keyed by the ticket file's real path — not beside
// it, where it would be an untracked file in every project's repo. (The
// ticket file itself can't be the lock: rename replaces its inode.)

use crate::models::{load_ticket_file, TicketFile};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Write `bytes` to `path` atomically: temp file in the same dir, fsync, rename.
pub fn atomic_write(path: impl AsRef<Path>, bytes: &[u8]) -> anyhow::Result<()> {
    let path = path.as_ref();
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let tmp = dir.join(format!(
        ".{}.tmp.{}.{}",
        name,
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let result = (|| -> anyhow::Result<()> {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// An exclusive lock for `path`, held in `lock_dir`, released on drop.
pub struct FileLock {
    file: File,
}

impl FileLock {
    pub fn acquire_in(lock_dir: &Path, path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let lock_path = lock_path(lock_dir, path.as_ref());
        std::fs::create_dir_all(lock_dir)?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)?;
        file.lock()?;
        Ok(FileLock { file })
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

pub fn default_lock_dir() -> PathBuf {
    PathBuf::from(format!("{}/.lore/locks", std::env::var("HOME").unwrap_or_default()))
}

/// `<lock_dir>/<file name>-<FNV-1a of the canonical path>.lock`. The file may
/// not exist yet, so its directory is canonicalised.
fn lock_path(lock_dir: &Path, path: &Path) -> PathBuf {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let full = dir.join(path.file_name().unwrap_or_default());
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in full.to_string_lossy().bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    lock_dir.join(format!("{}-{:016x}.lock", name, hash))
}

/// Save a ticket file atomically. Callers that read first should use
/// `update_tickets` instead, so the read and the write share one lock.
pub fn save_ticket_file(path: &str, ticket_file: &TicketFile) -> anyhow::Result<()> {
    let json = serde_json::to_string_pretty(ticket_file)?;
    atomic_write(path, json.as_bytes())
}

/// Load, change and save `ticket.json` under one exclusive lock. The closure's
/// error aborts the write.
pub fn update_tickets<T>(
    path: &str,
    shorthand: &str,
    f: impl FnOnce(&mut TicketFile) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    update_tickets_locked_in(&default_lock_dir(), path, shorthand, f)
}

pub fn update_tickets_locked_in<T>(
    lock_dir: &Path,
    path: &str,
    shorthand: &str,
    f: impl FnOnce(&mut TicketFile) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let _lock = FileLock::acquire_in(lock_dir, path)?;
    let mut ticket_file = load_ticket_file(path, shorthand)?;
    let out = f(&mut ticket_file)?;
    save_ticket_file(path, &ticket_file)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("lore-store-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_temp_files() {
        let d = tmpdir();
        let p = d.join("x.json");
        atomic_write(&p, b"one").unwrap();
        atomic_write(&p, b"two").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "two");
        let names: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names.len(), 1, "{names:?}");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_failed_update_writes_nothing() {
        let d = tmpdir();
        let p = d.join("ticket.json");
        let ps = p.to_str().unwrap();
        update_tickets_locked_in(&d.join("locks"), ps, "T", |tf| {
            tf.counter = 5;
            Ok(())
        })
        .unwrap();
        let err = update_tickets_locked_in(&d.join("locks"), ps, "T", |tf| -> anyhow::Result<()> {
            tf.counter = 99;
            anyhow::bail!("nope")
        });
        assert!(err.is_err());
        assert_eq!(load_ticket_file(ps, "T").unwrap().counter, 5);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn threads_updating_at_once_lose_nothing() {
        let d = tmpdir();
        let p = d.join("ticket.json").to_str().unwrap().to_string();
        let handles: Vec<_> = (0..16)
            .map(|_| {
                let p = p.clone();
                let locks = d.join("locks");
                std::thread::spawn(move || {
                    update_tickets_locked_in(&locks, &p, "T", |tf| {
                        tf.counter += 1;
                        Ok(())
                    })
                    .unwrap()
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        // A fresh file starts at counter 1.
        assert_eq!(load_ticket_file(&p, "T").unwrap().counter, 17);
        std::fs::remove_dir_all(d).unwrap();
    }
}
