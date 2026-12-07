use super::{MAX_SUMMARY_CHARS, Memory, file_for_in, truncate_chars};
use crate::{config, git};
use serde_json::{Value, json};
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

struct Store {
    path: PathBuf,
    chat_path: Option<PathBuf>,
    doc: Value,
    _lock: File,
}

impl Store {
    fn open(root: &Path) -> io::Result<Self> {
        let dir = config::memory_dir()
            .ok_or_else(|| io::Error::other("user config directory is unavailable"))?;
        fs::create_dir_all(&dir)?;
        let path = file_for_in(&dir, root);
        let chat_path = git::git_dir_file(root, "ezcode-chat.json");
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
        let mut store = Self {
            path,
            chat_path,
            doc,
            _lock: lock,
        };
        store.recover()?;
        Ok(store)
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

    fn chat(&self) -> io::Result<Option<String>> {
        match &self.chat_path {
            Some(path) => read(path),
            None => Ok(None),
        }
    }

    fn check_chat(&self, expected: Option<u64>) -> io::Result<()> {
        let current = self.chat()?.as_deref().map(chat_revision);
        if current != expected {
            return Err(io::Error::other(
                "chat changed in another window. Reopen ezcode to load it",
            ));
        }
        Ok(())
    }

    fn write_memory(&mut self, root: &Path, mem: &Memory, pending: Value) -> io::Result<()> {
        let doc = json!({
            "folder": root.display().to_string(),
            "notes": mem.notes,
            "summary": mem.summary,
            "revision": mem.revision,
            "pending_chat": pending,
        });
        replace(&self.path, &doc.to_string())?;
        self.doc = doc;
        Ok(())
    }

    // The checkpoint is committed once memory and the pending chat land in one
    // atomic write. Replaying the chat can then be repeated after any interruption.
    fn recover(&mut self) -> io::Result<()> {
        let pending = &self.doc["pending_chat"];
        if pending.is_null() {
            return Ok(());
        }
        let path = pending["path"]
            .as_str()
            .map(Path::new)
            .filter(|p| p.is_absolute() && p.file_name().is_some_and(|f| f == "ezcode-chat.json"))
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "invalid pending chat path"))?;
        let chat = pending["chat"]
            .as_str()
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "invalid pending chat"))?;
        // A worktree may have been removed since the checkpoint. Keep the
        // committed memory and let the missing git directory stay removed.
        if path
            .parent()
            .expect("absolute chat file has a parent")
            .try_exists()?
        {
            replace(path, chat)?;
        }
        self.doc
            .as_object_mut()
            .expect("store is an object")
            .remove("pending_chat");
        replace(&self.path, &self.doc.to_string())
    }
}

pub fn load(root: &Path) -> io::Result<Memory> {
    Ok(Store::open(root)?.memory())
}

pub fn load_chat(root: &Path) -> io::Result<(Memory, Option<String>)> {
    let store = Store::open(root)?;
    Ok((store.memory(), store.chat()?))
}

pub fn chat_revision(raw: &str) -> u64 {
    config::fnv64(raw.as_bytes())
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
        store.write_memory(root, &next, Value::Null)?;
    }
    Ok((next, result))
}

pub struct SavedChat {
    pub memory: Memory,
    pub revision: Option<u64>,
    pub memory_conflict: bool,
    pub deferred: Option<io::Error>,
}

/// Commit the successful chat with its memory, or save the supplied chat without
/// the proposed memory when another window has already changed it.
pub fn commit_chat(
    root: &Path,
    expected_chat: Option<u64>,
    chat: &str,
    proposed: Option<Memory>,
    fallback: impl FnOnce() -> Option<String>,
) -> io::Result<SavedChat> {
    let mut store = Store::open(root)?;
    store.check_chat(expected_chat)?;
    let current = store.memory();
    let memory_conflict = proposed
        .as_ref()
        .is_some_and(|next| next.revision != current.revision);
    let alternate;
    let chat = if memory_conflict {
        alternate = fallback()
            .ok_or_else(|| io::Error::other("folder memory changed in another window"))?;
        &alternate
    } else {
        chat
    };
    let revision = store.chat_path.as_ref().map(|_| chat_revision(chat));
    if let Some(mut next) = proposed.filter(|next| !memory_conflict && next != &current) {
        bump(&mut next)?;
        let pending = match &store.chat_path {
            Some(path) => {
                json!({"path": path.to_str().ok_or_else(|| io::Error::other("invalid chat path"))?, "chat": chat})
            }
            None => Value::Null,
        };
        store.write_memory(root, &next, pending)?;
        return Ok(SavedChat {
            memory: next,
            revision,
            memory_conflict,
            deferred: store.recover().err(),
        });
    }
    if let Some(path) = &store.chat_path {
        replace(path, chat)?;
    }
    Ok(SavedChat {
        memory: current,
        revision,
        memory_conflict,
        deferred: None,
    })
}

/// Remove the saved chat and the summary of its earlier turns. Notes stay.
/// Returns the folder memory as it is now.
pub fn clear_chat(root: &Path, expected: Option<u64>) -> io::Result<Memory> {
    let mut store = Store::open(root)?;
    store.check_chat(expected)?;
    let mut mem = store.memory();
    if !mem.summary.is_empty() {
        mem.summary.clear();
        bump(&mut mem)?;
        store.write_memory(root, &mem, Value::Null)?;
    }
    if let Some(path) = &store.chat_path {
        match fs::remove_file(path) {
            Ok(()) => sync_parent(path)?,
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(mem)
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

        assert!(commit_chat(&worktree, None, "{}", Some(stale), || None).is_err());
        let (current, chat) = load_chat(&worktree).unwrap();
        assert!(current.is_empty());
        assert!(chat.is_none());
    }

    #[test]
    fn a_committed_checkpoint_recovers_after_a_failed_chat_write() {
        let repo = Repo::new("recovery");
        let before = commit_chat(&repo.0, None, r#"{"msgs":[1]}"#, None, || None)
            .unwrap()
            .revision;
        let mut next = load(&repo.0).unwrap();
        next.remember("confirmed preference");
        next.summary = "compacted context".into();

        let chat_path = git::git_dir_file(&repo.0, "ezcode-chat.json").unwrap();
        let blocker = chat_path.with_extension("json.tmp");
        fs::create_dir(&blocker).unwrap();
        let saved = commit_chat(&repo.0, before, r#"{"msgs":[2]}"#, Some(next), || None).unwrap();
        assert!(saved.deferred.is_some());
        assert_eq!(fs::read_to_string(&chat_path).unwrap(), r#"{"msgs":[1]}"#);
        assert!(load_chat(&repo.0).is_err());
        fs::remove_dir(&blocker).unwrap();

        for _ in 0..2 {
            let (memory, chat) = load_chat(&repo.0).unwrap();
            assert_eq!(memory, saved.memory);
            assert_eq!(chat.as_deref(), Some(r#"{"msgs":[2]}"#));
        }
        assert!(commit_chat(&repo.0, before, "{}", None, || None).is_err());
        assert!(clear_chat(&repo.0, before).is_err());
        let cleared = clear_chat(&repo.0, saved.revision).unwrap();
        let (memory, chat) = load_chat(&repo.0).unwrap();
        assert_eq!(memory, cleared);
        assert_eq!(memory.notes, saved.memory.notes, "notes survive /clear");
        assert!(memory.summary.is_empty(), "the chat's summary goes with it");
        assert!(chat.is_none());
    }
}
