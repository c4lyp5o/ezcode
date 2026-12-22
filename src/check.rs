//! `check_edits`: try the AI's proposed edits in a temporary copy of the repository and
//! run one check command there, so it can see whether they work before it proposes them.
//! The user's files are never written: the copy lives in the system temp folder and is
//! deleted when the check ends. The command goes through the same policy and approval as
//! `run_command` (`llm::check_edits`).

use crate::propose::Proposal;
use crate::tools;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Copies larger than this are refused: copying would take longer than the check.
const MAX_FILES: usize = 20_000;
const MAX_BYTES: u64 = 300 * 1024 * 1024;
/// Ignored dependency folders linked into the copy, so tests find installed packages.
const DEP_DIRS: &[&str] = &["node_modules", ".venv", "venv"];

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// A temporary copy of the repository, deleted when dropped.
pub struct Copy {
    pub dir: PathBuf,
    /// environment for commands run in the copy (such as Cargo's build folder)
    pub env: Vec<(String, String)>,
    /// what the copy lacks, for the AI to read with the result
    pub notes: Vec<String>,
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Copy {
    /// Copy the files git tracks plus untracked ones it does not ignore, as they are on
    /// disk now. Secret-looking files stay out unless `read_secrets`, as for the AI's tools.
    pub fn new(root: &Path, read_secrets: bool) -> Result<Self, String> {
        let out = Command::new("git")
            .arg("-C")
            .arg(root)
            .args([
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map_err(|e| format!("could not list the repository's files: {e}"))?;
        if !out.status.success() {
            return Err("could not list the repository's files (git ls-files failed)".into());
        }
        let list = String::from_utf8_lossy(&out.stdout).into_owned();
        let mut files: Vec<&str> = list.split('\0').filter(|p| !p.is_empty()).collect();
        files.sort_unstable();
        files.dedup();
        if files.len() > MAX_FILES {
            return Err(format!(
                "the repository has {} files, more than the {MAX_FILES} a check copies",
                files.len()
            ));
        }
        let dir = std::env::temp_dir().join(format!(
            "ezcode-check-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("could not create a temporary copy: {e}"))?;
        // from here on, dropping `copy` removes the folder, even on an early return
        let mut copy = Copy {
            dir,
            env: vec![],
            notes: vec![],
        };
        let (mut bytes, mut skipped) = (0u64, 0usize);
        for rel in files {
            if !read_secrets && tools::looks_secret(rel) {
                skipped += 1;
                continue;
            }
            let from = root.join(rel);
            // deleted files, submodules and links to folders are not copied
            if !from.is_file() {
                continue;
            }
            bytes += from.metadata().map(|m| m.len()).unwrap_or(0);
            if bytes > MAX_BYTES {
                return Err(format!(
                    "the repository's files add up to more than {} MB, too much to copy for a check",
                    MAX_BYTES / 1024 / 1024
                ));
            }
            let to = copy.dir.join(rel);
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("could not copy {rel}: {e}"))?;
            }
            std::fs::copy(&from, &to).map_err(|e| format!("could not copy {rel}: {e}"))?;
        }
        if skipped > 0 {
            copy.notes.push(format!(
                "{skipped} secret-looking file(s) were left out of the copy"
            ));
        }
        for name in DEP_DIRS {
            let from = root.join(name);
            let to = copy.dir.join(name);
            if from.is_dir() && !to.exists() && link_dir(&from, &to).is_err() {
                copy.notes
                    .push(format!("{name} could not be linked into the copy"));
            }
        }
        // build into the repository's own Cargo folder, so a check does not rebuild
        // every dependency from scratch
        if root.join("Cargo.toml").is_file() && std::env::var_os("CARGO_TARGET_DIR").is_none() {
            copy.env.push((
                "CARGO_TARGET_DIR".into(),
                root.join("target").to_string_lossy().into_owned(),
            ));
        }
        Ok(copy)
    }

    /// Apply each edit as ezcode does when the user presses `y`, but in the copy, and
    /// without the formatter. One line per edit; `false` when any failed.
    pub fn apply(&self, edits: &[Proposal]) -> (Vec<String>, bool) {
        let mut lines = vec![];
        let mut ok = true;
        for p in edits {
            match self.apply_one(p) {
                Ok(()) if p.is_new_file() => lines.push(format!("created {}", p.path)),
                Ok(()) => lines.push(format!("applied edit to {}", p.path)),
                Err(e) => {
                    ok = false;
                    // apply_to's reasons already start with the path
                    let why = e.strip_prefix(&format!("{}: ", p.path)).unwrap_or(&e);
                    lines.push(format!("could not apply the edit to {}: {why}", p.path));
                }
            }
        }
        (lines, ok)
    }

    fn apply_one(&self, p: &Proposal) -> Result<(), String> {
        if p.is_new_file() {
            let full = tools::new_file_path(&self.dir, &p.path)?;
            let mut text = p.new.clone();
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            if let Some(parent) = full.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            return std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&full)
                .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()))
                .map_err(|e| e.to_string());
        }
        let full = tools::safe_path(&self.dir, &p.path)?;
        let bytes = std::fs::read(&full).map_err(|_| "file not found".to_string())?;
        let content = String::from_utf8(bytes).map_err(|_| "not UTF-8".to_string())?;
        let updated = crate::propose::apply_to(&content, p)?;
        std::fs::write(&full, updated).map_err(|e| e.to_string())
    }
}

#[cfg(unix)]
fn link_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(from, to)
}

/// Windows allows folder links only with Developer Mode or admin rights; without them
/// the copy goes on without the folder, and the result says so.
#[cfg(windows)]
fn link_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_dir(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .is_ok_and(|o| o.status.success());
        assert!(ok, "git {args:?}");
    }

    fn repo(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ezcode-copy-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("src")).unwrap();
        git(&d, &["init", "-q"]);
        d
    }

    #[test]
    fn copy_holds_what_the_ai_may_see_and_is_removed_after() {
        let d = repo("see");
        std::fs::write(d.join(".gitignore"), "build/\n").unwrap();
        std::fs::write(d.join("src/a.py"), "x = 1\n").unwrap();
        std::fs::write(d.join(".env"), "TOKEN=secret\n").unwrap();
        std::fs::create_dir_all(d.join("build")).unwrap();
        std::fs::write(d.join("build/out.txt"), "big\n").unwrap();
        std::fs::create_dir_all(d.join("node_modules/pkg")).unwrap();
        std::fs::write(d.join("node_modules/pkg/index.js"), "\n").unwrap();
        git(&d, &["add", "src/a.py", ".gitignore"]);
        git(&d, &["commit", "-qm", "init"]);
        std::fs::write(d.join("src/new.py"), "y = 2\n").unwrap();

        let copy = Copy::new(&d, false).unwrap();
        let dir = copy.dir.clone();
        assert!(dir.starts_with(std::env::temp_dir()));
        assert_eq!(
            std::fs::read_to_string(dir.join("src/a.py")).unwrap(),
            "x = 1\n"
        );
        assert!(
            dir.join("src/new.py").is_file(),
            "untracked files are copied"
        );
        assert!(!dir.join(".env").exists(), "secrets stay out");
        assert!(!dir.join("build").exists(), "ignored files stay out");
        assert!(!dir.join(".git").exists());
        assert!(copy.notes.iter().any(|n| n.contains("secret-looking")));
        #[cfg(unix)]
        assert!(
            dir.join("node_modules/pkg/index.js").is_file(),
            "dependencies linked"
        );
        drop(copy);
        assert!(!dir.exists(), "the copy is deleted");
        assert!(
            d.join("node_modules/pkg/index.js").is_file(),
            "the linked folder stays"
        );

        let with = Copy::new(&d, true).unwrap();
        assert!(
            with.dir.join(".env").is_file(),
            "ai_read_secrets copies them too"
        );
        drop(with);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn edits_apply_in_the_copy_only() {
        let d = repo("edit");
        std::fs::write(d.join("src/a.py"), "def f():\n    return 1\n").unwrap();
        git(&d, &["add", "."]);
        git(&d, &["commit", "-qm", "init"]);
        let copy = Copy::new(&d, false).unwrap();
        let edits = crate::propose::parse(
            "@@@ EDIT src/a.py\n    return 1\n@@@ WITH\n    return 2\n@@@ END\n\
             @@@ EDIT src/b.py\n@@@ WITH\nz = 3\n@@@ END\n\
             @@@ EDIT src/a.py\n    return 9\n@@@ WITH\n    return 0\n@@@ END\n",
        );
        let (lines, ok) = copy.apply(&edits);
        assert!(!ok);
        assert_eq!(lines[0], "applied edit to src/a.py");
        assert_eq!(lines[1], "created src/b.py");
        assert!(lines[2].starts_with("could not apply the edit to src/a.py"));
        assert!(
            std::fs::read_to_string(copy.dir.join("src/a.py"))
                .unwrap()
                .contains("return 2")
        );
        assert_eq!(
            std::fs::read_to_string(d.join("src/a.py")).unwrap(),
            "def f():\n    return 1\n",
            "the user's file is untouched"
        );
        assert!(!d.join("src/b.py").exists());
        // an edit cannot reach outside the copy
        let out = crate::propose::parse("@@@ EDIT ../escape.py\n@@@ WITH\nx\n@@@ END\n");
        let (lines, ok) = copy.apply(&out);
        assert!(!ok, "{lines:?}");
        drop(copy);
        std::fs::remove_dir_all(&d).ok();
    }
}
