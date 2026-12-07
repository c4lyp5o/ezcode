//! Round-trip tests for hunk, line and file actions against real temporary repos.
//! Each test checks the exact bytes left in the index and the working tree.

use super::*;
use std::collections::HashSet;
use std::path::PathBuf;

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    fn new(name: &str) -> Repo {
        let d = std::env::temp_dir().join(format!("ezcode-ops-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let r = Repo(d);
        r.run(&["init", "-q"]);
        r.run(&["config", "core.autocrlf", "false"]);
        r.run(&["config", "user.name", "t"]);
        r.run(&["config", "user.email", "t@t"]);
        r
    }

    fn run(&self, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.0)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn write(&self, path: &str, text: &str) {
        std::fs::write(self.0.join(path), text).unwrap();
    }

    fn commit(&self, files: &[(&str, &str)]) {
        for (p, t) in files {
            self.write(p, t);
        }
        self.run(&["add", "-A"]);
        self.run(&["commit", "-q", "-m", "c"]);
    }

    fn worktree(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.0.join(path)).ok()
    }

    fn index(&self, path: &str) -> Option<String> {
        git(&self.0, &["show", &format!(":{path}")])
    }

    fn patch(&self, base: &Base, path: &str, idx: usize) -> String {
        hunk_patch(&raw_diff(&self.0, base), path, idx)
            .unwrap_or_else(|| panic!("no hunk {idx} for {path}"))
            .0
    }
}

fn lines(n: usize, eol: &str) -> String {
    (1..=n).map(|i| format!("line {i}{eol}")).collect()
}

fn pick(idx: &[usize]) -> HashSet<usize> {
    idx.iter().copied().collect()
}

#[test]
fn stages_unstages_and_discards_one_of_two_hunks() {
    let r = Repo::new("two");
    let orig = lines(20, "\n");
    r.commit(&[("a.txt", &orig)]);
    let edited = orig
        .replace("line 2\n", "line two\n")
        .replace("line 18\n", "line eighteen\n");
    r.write("a.txt", &edited);

    let p = r.patch(&Base::Worktree, "a.txt", 1);
    apply(&r.0, &p, &["--cached"]).unwrap();
    assert_eq!(
        r.index("a.txt").unwrap(),
        orig.replace("line 18\n", "line eighteen\n")
    );
    assert_eq!(r.worktree("a.txt").unwrap(), edited);

    let p = r.patch(&Base::Staged, "a.txt", 0);
    apply(&r.0, &p, &["--cached", "-R"]).unwrap();
    assert_eq!(r.index("a.txt").unwrap(), orig);

    let p = r.patch(&Base::Unstaged, "a.txt", 0);
    discard_patch(&r.0, &p, false).unwrap();
    assert_eq!(
        r.worktree("a.txt").unwrap(),
        orig.replace("line 18\n", "line eighteen\n")
    );
}

#[test]
fn crlf_bytes_survive_stage_and_discard() {
    let r = Repo::new("crlf");
    let orig = lines(6, "\r\n");
    r.commit(&[("w.txt", &orig)]);
    let edited = orig.replace("line 3\r\n", "line THREE\r\n");
    r.write("w.txt", &edited);

    let p = r.patch(&Base::Worktree, "w.txt", 0);
    apply(&r.0, &p, &["--cached"]).unwrap();
    assert_eq!(r.index("w.txt").unwrap(), edited);

    let p = r.patch(&Base::Worktree, "w.txt", 0);
    discard_patch(&r.0, &p, true).unwrap();
    assert_eq!(r.worktree("w.txt").unwrap(), orig);
    assert_eq!(r.index("w.txt").unwrap(), orig);
}

#[test]
fn no_final_newline_whole_and_partial_hunks() {
    let r = Repo::new("nonl");
    r.commit(&[("n.txt", "a\nb")]);
    r.write("n.txt", "a\nc");

    let p = r.patch(&Base::Worktree, "n.txt", 0);
    apply(&r.0, &p, &["--cached"]).unwrap();
    assert_eq!(r.index("n.txt").unwrap(), "a\nc");
    r.run(&["reset", "-q"]);

    // Lines: 0 " a", 1 "-b", 2 "+c". Stage only the removal of `b`.
    let p = r.patch(&Base::Worktree, "n.txt", 0);
    let part = partial_hunk(&p, &pick(&[1]), false).unwrap();
    apply(&r.0, &part, &["--cached"]).unwrap();
    assert_eq!(r.index("n.txt").unwrap(), "a\n");
    r.run(&["reset", "-q"]);

    // Stage only the addition of `c`: `b` stays as context.
    let p = r.patch(&Base::Worktree, "n.txt", 0);
    let part = partial_hunk(&p, &pick(&[2]), false).unwrap();
    apply(&r.0, &part, &["--cached"]).unwrap();
    assert_eq!(r.index("n.txt").unwrap(), "a\nb\nc");
    r.run(&["reset", "-q"]);

    // Discard only the addition of `c` from the working tree.
    let p = r.patch(&Base::Unstaged, "n.txt", 0);
    let part = partial_hunk(&p, &pick(&[2]), true).unwrap();
    discard_patch(&r.0, &part, false).unwrap();
    assert_eq!(r.worktree("n.txt").unwrap(), "a\n");
}

#[test]
fn adding_a_final_newline_stages_cleanly() {
    let r = Repo::new("addnl");
    r.commit(&[("e.txt", "x\ny")]);
    r.write("e.txt", "x\ny\nz\n");
    // Lines: 0 " x", 1 "-y", 2 "+y", 3 "+z". Stage only `+z`.
    let p = r.patch(&Base::Worktree, "e.txt", 0);
    let part = partial_hunk(&p, &pick(&[3]), false).unwrap();
    apply(&r.0, &part, &["--cached"]).unwrap();
    assert_eq!(r.index("e.txt").unwrap(), "x\ny\nz\n");
}

#[test]
fn partial_lines_of_a_staged_new_file_and_a_deleted_file() {
    let r = Repo::new("newdel");
    r.commit(&[("gone.txt", "one\ntwo\nthree\n")]);
    r.write("new.txt", "one\ntwo\nthree\n");
    r.run(&["add", "new.txt"]);

    // Discard only `two` from the staged new file (all-changes base).
    let p = r.patch(&Base::Worktree, "new.txt", 0);
    let part = partial_hunk(&p, &pick(&[1]), true).unwrap();
    discard_patch(&r.0, &part, true).unwrap();
    assert_eq!(r.worktree("new.txt").unwrap(), "one\nthree\n");
    assert_eq!(r.index("new.txt").unwrap(), "one\nthree\n");

    // Stage only the removal of `two` from a file deleted in the working tree.
    std::fs::remove_file(r.0.join("gone.txt")).unwrap();
    let p = r.patch(&Base::Unstaged, "gone.txt", 0);
    let part = partial_hunk(&p, &pick(&[1]), false).unwrap();
    apply(&r.0, &part, &["--cached"]).unwrap();
    assert_eq!(r.index("gone.txt").unwrap(), "one\nthree\n");
    assert_eq!(r.worktree("gone.txt"), None);
}

#[test]
fn worktree_discard_refuses_a_hunk_split_between_index_and_tree() {
    let r = Repo::new("split");
    let orig = lines(5, "\n");
    r.commit(&[("s.txt", &orig)]);
    let staged = orig.replace("line 3\n", "line 3 staged\n");
    r.write("s.txt", &staged);
    r.run(&["add", "s.txt"]);
    let tree = staged.replace("line 3 staged\n", "line 3 staged and edited\n");
    r.write("s.txt", &tree);

    let p = r.patch(&Base::Worktree, "s.txt", 0);
    let err = discard_patch(&r.0, &p, true).unwrap_err();
    assert!(err.contains("both staged and unstaged"), "{err}");
    assert_eq!(r.index("s.txt").unwrap(), staged);
    assert_eq!(r.worktree("s.txt").unwrap(), tree);

    // A staged-only hunk is removed from both index and tree.
    r.write("s.txt", &staged);
    let p = r.patch(&Base::Worktree, "s.txt", 0);
    discard_patch(&r.0, &p, true).unwrap();
    assert_eq!(r.index("s.txt").unwrap(), orig);
    assert_eq!(r.worktree("s.txt").unwrap(), orig);
}

#[test]
fn renamed_file_stages_unstages_and_discards_whole() {
    let r = Repo::new("ren");
    let body = lines(10, "\n");
    r.commit(&[("old.txt", &body)]);
    r.run(&["mv", "old.txt", "new.txt"]);
    r.write("new.txt", &body.replace("line 5\n", "line five\n"));

    unstage_file(&r.0, "new.txt", Some("old.txt")).unwrap();
    assert_eq!(r.index("old.txt").unwrap(), body);
    assert_eq!(r.index("new.txt"), None);

    stage_file(&r.0, "new.txt", Some("old.txt")).unwrap();
    assert_eq!(r.index("old.txt"), None);
    let f = parse_diff(&raw_diff(&r.0, &Base::Staged));
    assert_eq!(
        (f[0].status, f[0].old_path.as_deref()),
        (Status::Renamed, Some("old.txt"))
    );

    discard_worktree_file(&r.0, "new.txt", Some("old.txt"), Status::Renamed).unwrap();
    assert_eq!(r.worktree("new.txt"), None);
    assert_eq!(r.worktree("old.txt").unwrap(), body);
    assert_eq!(r.index("old.txt").unwrap(), body);
    assert!(raw_diff(&r.0, &Base::Worktree).is_empty());
}

#[test]
fn renamed_file_discard_reports_a_failed_removal() {
    let r = Repo::new("ren-fail");
    r.commit(&[("old.txt", "old\n")]);
    r.run(&["mv", "old.txt", "new.txt"]);
    std::fs::remove_file(r.0.join("new.txt")).unwrap();
    std::fs::create_dir(r.0.join("new.txt")).unwrap();
    std::fs::write(r.0.join("new.txt/child"), "keep").unwrap();

    let err = discard_worktree_file(&r.0, "new.txt", Some("old.txt"), Status::Renamed)
        .expect_err("removal must not be reported as success");
    assert!(!err.is_empty());
    assert!(r.0.join("new.txt/child").is_file());
    assert_eq!(r.index("old.txt"), None);
    assert_eq!(r.worktree("old.txt"), None);
}

#[test]
fn whole_file_actions_on_unborn_head() {
    let r = Repo::new("unborn");
    r.write("first.txt", "hello\n");
    stage_file(&r.0, "first.txt", None).unwrap();
    assert_eq!(r.index("first.txt").unwrap(), "hello\n");
    unstage_file(&r.0, "first.txt", None).unwrap();
    assert_eq!(r.index("first.txt"), None);
    assert_eq!(r.worktree("first.txt").unwrap(), "hello\n");
}
