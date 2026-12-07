use super::{MAX_SUMMARY_CHARS, Memory, file_for_in, truncate_chars};
use crate::config;
use serde_json::{Value, json};
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

struct Store {
    path: PathBuf,
    doc: Value,
    _lock: File,
}

impl Store {
    fn open(root: &Path) -> io::Result<Self> {
        let dir = config::memory_dir()
            .ok_or_else(|| io::Error::other("user config directory is unavailable"))?;
        fs::create_dir_all(&dir)?;
        let path = file_for_in(&dir, root);
        let lock = lock(&path.with_extension("lock"))?;
        let doc = match read(&path)? {
            Some(raw) => {
                let doc: Value = serde_json::from_str(&raw)?;
                if !doc.is_object() {
                    return Err(io::Error::new(
                        ErrorKind::InvalidData,
                        "invalid folder memory",
                    ));
                }
                doc
            }
            None => json!({}),
        };
        Ok(Self {
            path,
            doc,
            _lock: lock,
        })
    }

    fn memory(&self) -> Memory {
        let mut mem = Memory::default();
        if let Some(notes) = self.doc["notes"].as_array() {
            for note in notes.iter().filter_map(Value::as_str) {
                mem.remember(note);
            }
        }
        if let Some(summary) = self.doc["summary"].as_str() {
            mem.summary = truncate_chars(summary.trim(), MAX_SUMMARY_CHARS);
        }
        mem.revision = self.doc["revision"].as_u64().unwrap_or_default();
        mem
    }

    fn write_memory(&mut self, root: &Path, mem: &Memory) -> io::Result<()> {
        let doc = json!({
            "folder": root.display().to_string(),
            "notes": mem.notes,
            "summary": mem.summary,
            "revision": mem.revision,
        });
        replace(&self.path, &doc.to_string())?;
        self.doc = doc;
        Ok(())
    }
}

pub fn load(root: &Path) -> io::Result<Memory> {
    Ok(Store::open(root)?.memory())
}

fn bump(mem: &mut Memory) -> io::Result<()> {
    mem.revision = mem
        .revision
        .checked_add(1)
        .ok_or_else(|| io::Error::other("folder memory revision limit reached"))?;
    Ok(())
}

/// Mutate the latest shared memory under the repository's lock.
pub fn update<T>(
    root: &Path,
    invalidate: bool,
    change: impl FnOnce(&mut Memory) -> T,
) -> io::Result<(Memory, T)> {
    let mut store = Store::open(root)?;
    let before = store.memory();
    let mut next = before.clone();
    let result = change(&mut next);
    if invalidate || next != before {
        bump(&mut next)?;
        store.write_memory(root, &next)?;
    }
    Ok((next, result))
}

/// Persist a background update only if memory is still at the same revision.
pub fn save(root: &Path, proposed: &Memory) -> io::Result<Memory> {
    let mut store = Store::open(root)?;
    let mut next = proposed.clone();
    let current = store.memory();
    if next != current {
        if next.revision != current.revision {
            return Err(io::Error::other(
                "folder memory changed in another window. Retry the request",
            ));
        }
        bump(&mut next)?;
        store.write_memory(root, &next)?;
    }
    Ok(next)
}

fn read(path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(raw) => Ok(Some(raw)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn options() -> OpenOptions {
    let mut opts = OpenOptions::new();
    opts.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts
}

#[cfg(unix)]
fn lock(path: &Path) -> io::Result<File> {
    use std::os::fd::AsRawFd;
    let file = options().create(true).truncate(false).open(path)?;
    // The kernel releases the lock when the file closes, including on process exit.
    loop {
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
            return Ok(file);
        }
        let error = io::Error::last_os_error();
        if error.kind() != ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

#[cfg(windows)]
fn lock(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;
    let mut opts = options();
    opts.create(true).truncate(false).share_mode(0);
    let start = std::time::Instant::now();
    loop {
        match opts.open(path) {
            Err(e)
                if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32)
                    && start.elapsed() < std::time::Duration::from_secs(3) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            other => return other,
        }
    }
}

fn replace(path: &Path, data: &str) -> io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    let result = (|| {
        match fs::remove_file(&tmp) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let mut file = options().create_new(true).open(&tmp)?;
        file.write_all(data.as_bytes())?;
        file.sync_all()?;
        drop(file);
        rename(&tmp, path)?;
        sync_parent(path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(unix)]
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

#[cfg(windows)]
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let from = wide(&from.canonicalize()?);
    let to_parent = to
        .parent()
        .expect("state file has a parent")
        .canonicalize()?;
    let to = wide(&to_parent.join(to.file_name().expect("state file has a name")));
    if unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
fn sync_parent(path: &Path) -> io::Result<()> {
    File::open(path.parent().expect("state file has a parent"))?.sync_all()
}

#[cfg(windows)]
fn sync_parent(_path: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git;

    struct Repo(PathBuf);

    impl Repo {
        fn new(name: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("ezcode-memory-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir(&root).unwrap();
            assert!(git::git(&root, &["init", "-q"]).is_some());
            Self(root)
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn concurrent_worktrees_update_the_same_memory_without_reviving_forgotten_notes() {
        let repo = Repo::new("shared");
        let worktree = repo.0.join("linked");
        assert!(
            git::git(
                &repo.0,
                &[
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.com",
                    "commit",
                    "--no-gpg-sign",
                    "-qm",
                    "initial",
                    "--allow-empty",
                ]
            )
            .is_some()
        );
        assert!(git::git(&repo.0, &["worktree", "add", "-q", "--detach", "linked"]).is_some());

        std::thread::scope(|threads| {
            for (root, note) in [(&repo.0, "one"), (&worktree, "two")] {
                threads.spawn(move || update(root, false, |mem| mem.remember(note)).unwrap());
            }
        });
        let mut stale = load(&worktree).unwrap();
        assert_eq!(stale.notes.len(), 2);
        stale.summary = "obsolete compacted turn".into();
        update(&repo.0, true, |mem| mem.forget("all")).unwrap();

        assert!(save(&worktree, &stale).is_err());
        assert!(load(&worktree).unwrap().is_empty());
    }
}
