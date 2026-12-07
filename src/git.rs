use ratatui::style::Color;
use std::path::Path;
use std::process::Command;

pub type Seg = (Color, String);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Ctx,
    Add,
    Del,
}

#[derive(Clone, Debug)]
pub struct DLine {
    pub kind: Kind,
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
    /// char range that differs from the paired line (intra-line highlight)
    pub emph: Option<(usize, usize)>,
    pub hl: Vec<Seg>,
}

#[derive(Clone, Debug)]
pub struct Hunk {
    pub header: String,
    pub lines: Vec<DLine>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
}

impl Status {
    pub fn letter(self) -> char {
        match self {
            Status::Modified => 'M',
            Status::Added => 'A',
            Status::Deleted => 'D',
            Status::Renamed => 'R',
            Status::Untracked => '?',
        }
    }
}

#[derive(Clone, Debug)]
pub struct FileDiff {
    pub path: String,
    pub old_path: Option<String>,
    pub status: Status,
    pub hunks: Vec<Hunk>,
    pub adds: usize,
    pub dels: usize,
    pub binary: bool,
    pub hash: u64,
}

impl FileDiff {
    fn new(path: String) -> Self {
        FileDiff {
            path,
            old_path: None,
            status: Status::Modified,
            hunks: vec![],
            adds: 0,
            dels: 0,
            binary: false,
            hash: 0,
        }
    }

    fn finish(&mut self) {
        let mut h = crate::config::FNV_OFFSET;
        h = crate::config::fnv64_step(h, self.path.as_bytes());
        h = crate::config::fnv64_step(h, &[0xff, self.status as u8, u8::from(self.binary)]);
        if let Some(old) = &self.old_path {
            h = crate::config::fnv64_step(h, old.as_bytes());
            h = crate::config::fnv64_step(h, &[0xfe]);
        }
        for hunk in &mut self.hunks {
            mark_emph(&mut hunk.lines);
            for l in &hunk.lines {
                match l.kind {
                    Kind::Add => self.adds += 1,
                    Kind::Del => self.dels += 1,
                    Kind::Ctx => {}
                }
                h = crate::config::fnv64_step(h, &[l.kind as u8]);
                h = crate::config::fnv64_step(h, l.text.as_bytes());
                h = crate::config::fnv64_step(h, &[0]);
            }
        }
        self.hash = h;
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Base {
    /// working tree vs HEAD (staged + unstaged + untracked): what an agent changed
    Worktree,
    Staged,
    Unstaged,
    LastCommit,
    /// working tree vs merge-base with main/master
    Branch,
    /// any `git diff` range, such as `main...HEAD` or `a..b` (read-only)
    Compare(String),
}

impl Base {
    pub const ALL: [Base; 5] = [
        Base::Worktree,
        Base::Staged,
        Base::Unstaged,
        Base::LastCommit,
        Base::Branch,
    ];

    pub fn label(&self) -> String {
        match self {
            Base::Worktree => "all changes vs HEAD".into(),
            Base::Staged => "staged".into(),
            Base::Unstaged => "unstaged".into(),
            Base::LastCommit => "last commit".into(),
            Base::Branch => "branch vs main".into(),
            Base::Compare(spec) => format!("compare {spec}"),
        }
    }

    pub fn has_untracked(&self) -> bool {
        matches!(self, Base::Worktree | Base::Unstaged | Base::Branch)
    }
}

const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

pub fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["-c", "core.quotepath=off", "-c", "color.ui=never"])
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn toplevel(dir: &Path) -> Option<std::path::PathBuf> {
    git(dir, &["rev-parse", "--show-toplevel"]).map(|s| s.trim().into())
}

/// File inside the git dir (for ezcode state), so it never shows up as a change.
pub fn git_dir_file(root: &Path, name: &str) -> Option<std::path::PathBuf> {
    // git prints `C:/Users/...` on Windows; rebuilding the path from its parts gives
    // the platform's separator, so messages show one style of slash.
    git(root, &["rev-parse", "--absolute-git-dir"]).map(|s| {
        Path::new(s.trim())
            .components()
            .collect::<std::path::PathBuf>()
            .join(name)
    })
}

/// Shared git directory across worktrees of the same repository.
pub fn common_git_dir(root: &Path) -> Option<std::path::PathBuf> {
    git(root, &["rev-parse", "--git-common-dir"]).map(|s| {
        let raw = Path::new(s.trim())
            .components()
            .collect::<std::path::PathBuf>();
        let joined = if raw.is_absolute() {
            raw
        } else {
            root.join(raw)
        };
        joined.canonicalize().unwrap_or(joined)
    })
}

fn viewed_file(root: &Path) -> Option<std::path::PathBuf> {
    git_dir_file(root, "ezcode-viewed")
}

/// Load reviewed marks saved as `<hash> <path>` lines. Missing or bad lines are skipped.
pub fn load_viewed(root: &Path) -> std::collections::HashMap<String, u64> {
    let Some(text) = viewed_file(root).and_then(|f| std::fs::read_to_string(f).ok()) else {
        return Default::default();
    };
    text.lines()
        .filter_map(|l| {
            let (h, p) = l.trim_end_matches('\r').split_once(' ')?;
            Some((p.to_string(), h.parse().ok()?))
        })
        .filter(|(p, _): &(String, u64)| !p.is_empty())
        .collect()
}

pub fn save_viewed(
    root: &Path,
    viewed: &std::collections::HashMap<String, u64>,
) -> std::io::Result<()> {
    let file = viewed_file(root).ok_or_else(|| std::io::Error::other("no git dir"))?;
    let mut lines: Vec<String> = viewed.iter().map(|(p, h)| format!("{h} {p}")).collect();
    lines.sort();
    let mut text = lines.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    std::fs::write(file, text)
}

pub fn branch_name(root: &Path) -> String {
    git(root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "(no commits)".into())
}

fn has_rev(root: &Path, rev: &str) -> bool {
    git(root, &["rev-parse", "--verify", "--quiet", rev]).is_some()
}

fn merge_base(root: &Path) -> Option<String> {
    for b in ["origin/main", "origin/master", "main", "master"] {
        if has_rev(root, b)
            && let Some(mb) = git(root, &["merge-base", "HEAD", b])
        {
            return Some(mb.trim().to_string());
        }
    }
    None
}

/// Raw diff text for the given base (empty when nothing to show).
pub fn raw_diff(root: &Path, base: &Base) -> String {
    raw_diff_opts(root, base, false)
}

/// Raw diff text for `base`, optionally ignoring whitespace changes (`-w`).
pub fn raw_diff_opts(root: &Path, base: &Base, ignore_ws: bool) -> String {
    let mut common = vec!["diff", "--no-color", "--no-ext-diff", "-M", "-U4"];
    if ignore_ws {
        common.push("-w");
    }
    let run_with = |extra: &[&str]| {
        let mut args = common.clone();
        args.extend_from_slice(extra);
        git(root, &args)
    };
    match base {
        Base::Worktree => run_with(&["HEAD"])
            .or_else(|| {
                (!has_rev(root, "HEAD")).then(|| run_with(&[EMPTY_TREE]).unwrap_or_default())
            })
            .unwrap_or_default(),
        Base::Staged => run_with(&["--cached"])
            .or_else(|| {
                (!has_rev(root, "HEAD"))
                    .then(|| run_with(&["--cached", EMPTY_TREE]).unwrap_or_default())
            })
            .unwrap_or_default(),
        Base::Unstaged => run_with(&[]).unwrap_or_default(),
        Base::LastCommit => run_with(&["HEAD~1", "HEAD"])
            .or_else(|| {
                has_rev(root, "HEAD").then(|| run_with(&[EMPTY_TREE, "HEAD"]).unwrap_or_default())
            })
            .unwrap_or_default(),
        Base::Branch => {
            let mb = merge_base(root).unwrap_or_else(|| "HEAD".into());
            run_with(&[&mb]).unwrap_or_default()
        }
        Base::Compare(spec) => run_with(&[spec]).unwrap_or_default(),
    }
}

pub struct DiffSection<'a> {
    pub old_path: &'a str,
    pub new_path: &'a str,
    pub raw: &'a str,
}

/// Extract `(old_path, new_path)` from the part of a `diff --git ` line after `"diff --git "`.
pub fn parse_diff_git_header(rest: &str) -> (&str, &str) {
    if let Some(after_a) = rest.strip_prefix("a/") {
        if after_a.len() >= 5 && (after_a.len() - 3).is_multiple_of(2) {
            let mid = (after_a.len() - 3) / 2;
            if after_a.is_char_boundary(mid)
                && after_a.is_char_boundary(mid + 3)
                && &after_a[mid..mid + 3] == " b/"
                && after_a[..mid] == after_a[mid + 3..]
            {
                return (&after_a[..mid], &after_a[..mid]);
            }
        }
        return after_a.rsplit_once(" b/").unwrap_or((after_a, after_a));
    }
    let (a, b) = rest.rsplit_once(" b/").unwrap_or((rest, rest));
    (a.strip_prefix("a/").unwrap_or(a), b)
}

fn section_from_slice(sec: &str) -> DiffSection<'_> {
    let mut old_path = "";
    let mut new_path = "";
    let mut renamed = false;
    for (i, raw_line) in sec.lines().enumerate() {
        if i == 0 {
            if let Some(rest) = raw_line.strip_prefix("diff --git ") {
                (old_path, new_path) = parse_diff_git_header(rest);
            }
            continue;
        }
        if raw_line.starts_with("@@") {
            break;
        }
        if let Some(p) = raw_line.strip_prefix("rename from ") {
            renamed = true;
            old_path = p;
        } else if let Some(p) = raw_line.strip_prefix("rename to ") {
            renamed = true;
            new_path = p;
        } else if let Some(p) = raw_line.strip_prefix("--- a/") {
            old_path = p.trim_end_matches('\t');
            if !renamed {
                new_path = old_path;
            }
        } else if let Some(p) = raw_line.strip_prefix("+++ b/") {
            new_path = p.trim_end_matches('\t');
        }
    }
    DiffSection {
        old_path,
        new_path,
        raw: sec,
    }
}

/// Split raw `git diff` output into zero-copy per-file sections.
pub fn diff_sections(raw: &str) -> Vec<DiffSection<'_>> {
    let mut starts = vec![];
    let mut off = 0;
    for line in raw.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            starts.push(off);
        }
        off += line.len();
    }
    starts
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            let end = starts.get(i + 1).copied().unwrap_or(raw.len());
            section_from_slice(&raw[s..end])
        })
        .collect()
}

/// Build a patch holding only hunk `idx` of `path` from raw `git diff` output.
/// Line endings are kept exactly. Returns the patch and that hunk's `@@` header.
pub fn hunk_patch(raw: &str, path: &str, idx: usize) -> Option<(String, String)> {
    let sec = diff_sections(raw)
        .into_iter()
        .find(|s| s.new_path == path)?;
    let mut hunk_starts = vec![];
    let mut first_hunk = None;
    let mut off = 0;
    for line in sec.raw.split_inclusive('\n') {
        if line.starts_with("@@ ")
            || line.starts_with("@@\r")
            || line.starts_with("@@\n")
            || line == "@@"
        {
            if first_hunk.is_none() {
                first_hunk = Some(off);
            }
            hunk_starts.push(off);
        }
        off += line.len();
    }
    let header_end = first_hunk?;
    let hs = *hunk_starts.get(idx)?;
    let he = hunk_starts.get(idx + 1).copied().unwrap_or(sec.raw.len());
    let header = &sec.raw[..header_end];
    let hunk = &sec.raw[hs..he];
    let head = hunk.lines().next().unwrap_or("").trim_end().to_string();
    Some((format!("{header}{hunk}"), head))
}

fn line_ending(s: &str) -> &str {
    if s.ends_with("\r\n") {
        "\r\n"
    } else if s.ends_with('\n') {
        "\n"
    } else {
        ""
    }
}

/// When a partial hunk on an added/deleted file keeps context lines, the resulting file
/// is no longer `/dev/null`; rewrite the file header to an in-place modification.
fn rewrite_partial_header(head: &str, from_added: bool, from_deleted: bool) -> String {
    if !from_added && !from_deleted {
        return head.to_string();
    }
    let sec = section_from_slice(head);
    let path = if from_added {
        sec.new_path
    } else {
        sec.old_path
    };
    let mut out = String::with_capacity(head.len());
    for line in head.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if (from_added && trimmed.starts_with("new file mode"))
            || (from_deleted && trimmed.starts_with("deleted file mode"))
            || trimmed.starts_with("index ")
        {
            continue;
        }
        let eol = line_ending(line);
        if from_added && trimmed == "--- /dev/null" {
            out.push_str(&format!("--- a/{path}{eol}"));
        } else if from_deleted && trimmed == "+++ /dev/null" {
            out.push_str(&format!("+++ b/{path}{eol}"));
        } else {
            out.push_str(line);
        }
    }
    out
}

/// Keep only the picked lines of a one-hunk patch from `hunk_patch`. `picked` holds
/// indexes into the hunk's lines (as `parse_diff` numbers them).
///
/// For staging (`reverse == false`) an unpicked `-` line becomes context and an unpicked
/// `+` line is dropped. For discarding or unstaging, applied with `-R`, it is the other
/// way round. Line endings are kept. `None` if no picked line is a change.
pub fn partial_hunk(
    patch: &str,
    picked: &std::collections::HashSet<usize>,
    reverse: bool,
) -> Option<String> {
    let at = patch.find("\n@@ ").or_else(|| patch.find("\n@@"))? + 1;
    let (head, hunk) = patch.split_at(at);
    let mut lines = hunk.split_inclusive('\n');
    let header = lines.next()?;
    let (mut old_start, mut new_start) = parse_range(header);
    let tail = header.splitn(3, "@@").nth(2).unwrap_or("\n");
    // (kind, line text with its ending, the `\ No newline` marker that follows it)
    let mut kept: Vec<(char, &str, Option<&str>)> = vec![];
    let (mut old_n, mut new_n, mut changes) = (0u32, 0u32, 0);
    let (mut idx, mut kept_last) = (0usize, false);
    for l in lines {
        let (kind, rest) = match l.chars().next() {
            Some('\\') => {
                if kept_last && let Some(last) = kept.last_mut() {
                    last.2 = Some(l);
                }
                continue;
            }
            Some(c @ ('+' | '-' | ' ')) => (c, &l[1..]),
            Some('\r' | '\n') => (' ', l),
            _ => continue,
        };
        let pick = picked.contains(&idx);
        idx += 1;
        let out = match (kind, pick, reverse) {
            (' ', _, _) => Some(' '),
            ('+', true, _) | ('-', true, _) => {
                changes += 1;
                Some(kind)
            }
            ('-', false, false) | ('+', false, true) => Some(' '),
            _ => None,
        };
        kept_last = out.is_some();
        if let Some(c) = out {
            kept.push((c, rest, None));
            match c {
                '-' => old_n += 1,
                '+' => new_n += 1,
                _ => {
                    old_n += 1;
                    new_n += 1;
                }
            }
        }
    }
    if changes == 0 {
        return None;
    }
    // A context line without a final newline must be the last line on both sides. When
    // added lines now follow it, it gains a newline in the new file: write it as `-`/`+`.
    let eol = kept
        .iter()
        .map(|(_, t, _)| line_ending(t))
        .find(|e| !e.is_empty())
        .unwrap_or("\n");
    let mut body = String::new();
    for (i, &(c, text, marker)) in kept.iter().enumerate() {
        let added_after = kept[i + 1..].iter().any(|(k, _, _)| *k == '+');
        if let (' ', Some(m)) = (c, marker)
            && added_after
        {
            body.push('-');
            body.push_str(text);
            body.push_str(m);
            body.push('+');
            body.push_str(text.trim_end_matches(['\r', '\n']));
            body.push_str(eol);
            continue;
        }
        body.push(c);
        body.push_str(text);
        if let Some(m) = marker {
            body.push_str(m);
        }
    }
    let from_added = old_start == 0 && old_n > 0;
    let from_deleted = new_start == 0 && new_n > 0;
    if from_added {
        old_start = 1;
    }
    if from_deleted {
        new_start = 1;
    }
    let head = rewrite_partial_header(head, from_added, from_deleted);
    if old_n == 0 && old_start == 1 && !head.contains("--- /dev/null") {
        old_start = 0;
    }
    if new_n == 0 && new_start == 1 && !head.contains("+++ /dev/null") {
        new_start = 0;
    }
    Some(format!(
        "{head}@@ -{old_start},{old_n} +{new_start},{new_n} @@{tail}{body}"
    ))
}

fn wait_with_stdin(
    mut child: std::process::Child,
    input: &[u8],
    err_prefix: &str,
) -> Result<std::process::Output, String> {
    use std::io::Write;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| format!("{err_prefix}: no stdin"))?;
    std::thread::scope(|s| {
        let writer = s.spawn(move || stdin.write_all(input));
        let out = child
            .wait_with_output()
            .map_err(|e| format!("{err_prefix}: {e}"))?;
        let write_res = writer
            .join()
            .map_err(|_| format!("{err_prefix}: stdin thread panicked"))?;
        if out.status.success() {
            write_res.map_err(|e| format!("{err_prefix}: {e}"))?;
        }
        Ok(out)
    })
}

/// Run `git apply` with `patch` on stdin.
pub fn apply(root: &Path, patch: &str, args: &[&str]) -> Result<(), String> {
    let child = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["apply", "--whitespace=nowarn"])
        .args(args)
        .arg("-")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("git apply failed: {e}"))?;
    let out = wait_with_stdin(child, patch.as_bytes(), "git apply failed")?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(err.lines().next().unwrap_or("git apply failed").to_string())
    }
}

/// True when `patch` would apply cleanly with `args`.
pub fn check_apply(root: &Path, patch: &str, args: &[&str]) -> bool {
    let mut full = vec!["--check"];
    full.extend_from_slice(args);
    apply(root, patch, &full).is_ok()
}

/// Throw away `patch` from the working tree. In the all-changes base (`worktree`), the
/// patch is HEAD → working tree, so a staged change is removed from the index too; a
/// change split between index and working tree is refused and nothing is touched.
pub fn discard_patch(root: &Path, patch: &str, worktree: bool) -> Result<(), String> {
    if !worktree {
        return apply(root, patch, &["-R"]);
    }
    // `apply --cached` (how a hunk is staged) leaves stale stat data in the index,
    // which makes `--index` think the working tree differs. Refresh it first.
    let _ = git(root, &["update-index", "-q", "--refresh"]);
    if check_apply(root, patch, &["--index", "-R"]) {
        apply(root, patch, &["--index", "-R"])
    } else if check_apply(root, patch, &["--cached"]) {
        apply(root, patch, &["-R"])
    } else {
        Err("hunk has both staged and unstaged changes — switch base with b first".into())
    }
}

/// Turn user input into a diff range. One ref `R` becomes `R...HEAD` (what a pull
/// request shows); `A..B` and `A...B` are kept. Every ref must exist.
pub fn compare_spec(root: &Path, input: &str) -> Result<String, String> {
    let input = input.trim();
    let (sides, spec) = if let Some((a, b)) = input.split_once("...") {
        (vec![a, b], input.to_string())
    } else if let Some((a, b)) = input.split_once("..") {
        (vec![a, b], input.to_string())
    } else {
        (vec![input], format!("{input}...HEAD"))
    };
    if sides.iter().all(|s| s.is_empty()) {
        return Err("type a branch, tag or commit".into());
    }
    for side in sides.iter().filter(|s| !s.is_empty()) {
        if side.starts_with('-') || side.chars().any(char::is_whitespace) {
            return Err(format!("invalid ref: {side}"));
        }
        if !has_rev(root, &format!("{side}^{{commit}}")) {
            return Err(format!("unknown ref: {side}"));
        }
    }
    Ok(spec)
}

/// Local branches, remote branches and tags, for completion.
pub fn refs(root: &Path) -> Vec<String> {
    git(
        root,
        &[
            "for-each-ref",
            "--format=%(refname:short)",
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ],
    )
    .map(|s| {
        s.lines()
            .filter(|l| !l.ends_with("/HEAD"))
            .map(String::from)
            .collect()
    })
    .unwrap_or_default()
}

#[derive(Clone, Debug)]
pub struct CommitEntry {
    pub hash: String,
    pub short: String,
    pub date: String,
    pub author: String,
    pub subject: String,
}

/// Recent commits from `HEAD`, newest first, for the `H` commit picker.
pub fn recent_commits(root: &Path, limit: usize) -> Vec<CommitEntry> {
    let n = format!("-n{limit}");
    git(
        root,
        &[
            "log",
            &n,
            "--date=short",
            "--pretty=format:%H\t%h\t%ad\t%an\t%s",
        ],
    )
    .map(|s| {
        s.lines()
            .filter_map(|line| {
                let mut parts = line.splitn(5, '\t');
                Some(CommitEntry {
                    hash: parts.next()?.to_string(),
                    short: parts.next()?.to_string(),
                    date: parts.next()?.to_string(),
                    author: parts.next()?.to_string(),
                    subject: parts.next()?.to_string(),
                })
            })
            .collect()
    })
    .unwrap_or_default()
}

/// Diff range showing what single commit `hash` changed (handles root commits too).
pub fn commit_diff_spec(root: &Path, hash: &str, short: &str) -> String {
    if has_rev(root, &format!("{hash}~1^{{commit}}")) {
        format!("{short}~1..{short}")
    } else {
        format!("{EMPTY_TREE}..{short}")
    }
}

/// True when the index differs from HEAD (there is something to commit).
pub fn has_staged(root: &Path) -> bool {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["diff", "--cached", "--quiet"])
        .stdin(std::process::Stdio::null())
        .status();
    out.is_ok_and(|s| s.code() == Some(1))
}

/// One line such as "2 files changed, 5 insertions(+), 1 deletion(-)".
pub fn staged_stat(root: &Path) -> String {
    let base = if has_rev(root, "HEAD") {
        "HEAD"
    } else {
        EMPTY_TREE
    };
    git(root, &["diff", "--cached", "--shortstat", base])
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// `git commit -F -` with `message` on stdin. Hooks run as usual.
/// Returns "<short hash> <subject>" of the new commit.
pub fn commit(root: &Path, message: &str) -> Result<String, String> {
    let child = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["commit", "-q", "-F", "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("git commit failed: {e}"))?;
    let out = wait_with_stdin(child, message.as_bytes(), "git commit failed")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let out_s = String::from_utf8_lossy(&out.stdout);
        let line = err
            .lines()
            .chain(out_s.lines())
            .find(|l| !l.trim().is_empty())
            .unwrap_or("git commit failed");
        return Err(line.trim().to_string());
    }
    Ok(git(root, &["log", "-1", "--format=%h %s"])
        .map(|s| s.trim().to_string())
        .unwrap_or_default())
}

fn git_run(root: &Path, args: &[&str]) -> Result<(), String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("git failed: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let out_s = String::from_utf8_lossy(&out.stdout);
    let line = err
        .lines()
        .chain(out_s.lines())
        .find(|l| !l.trim().is_empty())
        .unwrap_or("git command failed");
    Err(line.trim().to_string())
}

/// Stage an entire file (including deletions, renames and untracked files).
pub fn stage_file(root: &Path, path: &str, old_path: Option<&str>) -> Result<(), String> {
    let mut args = vec!["add", "-A", "--", path];
    if let Some(old) = old_path.filter(|o| *o != path) {
        args.push(old);
    }
    git_run(root, &args)
}

/// Unstage an entire file back to `HEAD` (or remove from index if `HEAD` is unborn).
pub fn unstage_file(root: &Path, path: &str, old_path: Option<&str>) -> Result<(), String> {
    if has_rev(root, "HEAD") {
        let mut args = vec!["reset", "-q", "HEAD", "--", path];
        if let Some(old) = old_path.filter(|o| *o != path) {
            args.push(old);
        }
        git_run(root, &args)
    } else {
        let mut args = vec!["rm", "-q", "--cached", "-f", "--", path];
        if let Some(old) = old_path.filter(|o| *o != path) {
            args.push(old);
        }
        git_run(root, &args)
    }
}

/// Discard unstaged working-tree edits for a tracked file (restoring from the index).
pub fn discard_unstaged_file(
    root: &Path,
    path: &str,
    old_path: Option<&str>,
) -> Result<(), String> {
    let mut args = vec!["checkout", "-q", "--", path];
    if let Some(old) = old_path.filter(|o| *o != path) {
        args.push(old);
    }
    git_run(root, &args)
}

/// Discard all staged and unstaged changes for a file back to `HEAD`.
pub fn discard_worktree_file(
    root: &Path,
    path: &str,
    old_path: Option<&str>,
    status: Status,
) -> Result<(), String> {
    if !has_rev(root, "HEAD") || status == Status::Added {
        git_run(root, &["rm", "-q", "-f", "--", path])
    } else if status == Status::Renamed {
        git_run(root, &["rm", "-q", "-f", "--", path])?;
        if let Some(old) = old_path {
            git_run(root, &["checkout", "-q", "HEAD", "--", old])
        } else {
            Ok(())
        }
    } else {
        git_run(root, &["checkout", "-q", "HEAD", "--", path])
    }
}

pub fn untracked(root: &Path) -> Vec<String> {
    git(root, &["ls-files", "-z", "--others", "--exclude-standard"])
        .map(|s| {
            s.split('\0')
                .filter(|p| !p.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

pub fn all_files(root: &Path) -> Vec<String> {
    let deleted: std::collections::HashSet<String> = git(root, &["ls-files", "-z", "--deleted"])
        .map(|s| {
            s.split('\0')
                .filter(|p| !p.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    let mut v: Vec<String> = vec![];
    if let Some(staged) = git(root, &["ls-files", "-z", "--stage"]) {
        for entry in staged.split('\0').filter(|e| !e.is_empty()) {
            if let Some((meta, path)) = entry.split_once('\t')
                && !meta.starts_with("160000 ")
                && !deleted.contains(path)
            {
                v.push(path.to_string());
            }
        }
    }
    if let Some(others) = git(root, &["ls-files", "-z", "--others", "--exclude-standard"]) {
        for path in others.split('\0').filter(|p| !p.is_empty()) {
            v.push(path.to_string());
        }
    }
    v.sort();
    v.dedup();
    v
}

/// Load diffs if the fingerprint differs from `prev_fp` (pass `None` to force loading).
pub fn load_if_changed(
    root: &Path,
    base: &Base,
    ignore_ws: bool,
    prev_fp: Option<u64>,
) -> Option<(Vec<FileDiff>, u64)> {
    let raw = raw_diff_opts(root, base, ignore_ws);
    let mut fp = crate::config::fnv64(raw.as_bytes());
    fp = crate::config::fnv64_step(fp, &[u8::from(ignore_ws)]);
    let untracked_paths = if base.has_untracked() {
        untracked(root)
    } else {
        vec![]
    };
    for p in &untracked_paths {
        let meta = std::fs::metadata(root.join(p)).ok();
        let len = meta.as_ref().map_or(u64::MAX, |m| m.len());
        let mtime = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0u128, |d| d.as_nanos());
        fp = crate::config::fnv64_step(fp, p.as_bytes());
        fp = crate::config::fnv64_step(fp, &[0xff]);
        fp = crate::config::fnv64_step(fp, &len.to_le_bytes());
        fp = crate::config::fnv64_step(fp, &mtime.to_le_bytes());
    }
    if prev_fp == Some(fp) {
        return None;
    }
    let mut files = parse_diff(&raw);
    for p in untracked_paths {
        let full = root.join(&p);
        if let Some(f) = untracked_diff(&full, p) {
            files.push(f);
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Some((files, fp))
}

fn untracked_diff(full: &Path, path: String) -> Option<FileDiff> {
    let meta = std::fs::metadata(full).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut f = FileDiff::new(path);
    f.status = Status::Untracked;
    if meta.len() > 1_000_000 {
        f.binary = true;
    } else {
        let bytes = std::fs::read(full).ok()?;
        if bytes.contains(&0) {
            f.binary = true;
        } else {
            let text = String::from_utf8_lossy(&bytes);
            let lines: Vec<DLine> = text
                .lines()
                .enumerate()
                .map(|(i, l)| DLine {
                    kind: Kind::Add,
                    old: None,
                    new: Some(i as u32 + 1),
                    text: clean(l),
                    emph: None,
                    hl: vec![],
                })
                .collect();
            if !lines.is_empty() {
                f.hunks.push(Hunk {
                    header: format!("@@ -0,0 +1,{} @@ (untracked)", lines.len()),
                    lines,
                });
            }
        }
    }
    f.finish();
    Some(f)
}

pub fn clean(s: &str) -> String {
    s.trim_end_matches('\r').replace('\t', "    ")
}

fn parse_range(h: &str) -> (u32, u32) {
    // "@@ -a,b +c,d @@ ..."
    let mut old = 0;
    let mut new = 0;
    for tok in h.split_whitespace().skip(1).take(2) {
        let num = tok
            .get(1..)
            .unwrap_or("")
            .split(',')
            .next()
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        if tok.starts_with('-') {
            old = num;
        } else if tok.starts_with('+') {
            new = num;
        }
    }
    (old, new)
}

pub fn parse_diff(text: &str) -> Vec<FileDiff> {
    let mut files = vec![];
    let mut cur: Option<FileDiff> = None;
    let (mut old, mut new) = (0u32, 0u32);
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            if let Some(mut f) = cur.take() {
                f.finish();
                files.push(f);
            }
            let (_, path) = parse_diff_git_header(rest);
            cur = Some(FileDiff::new(path.to_string()));
            continue;
        }
        let Some(f) = cur.as_mut() else { continue };
        if f.hunks.is_empty() && !line.starts_with("@@") {
            if line.starts_with("new file mode") {
                f.status = Status::Added;
            } else if line.starts_with("deleted file mode") {
                f.status = Status::Deleted;
            } else if let Some(p) = line.strip_prefix("rename from ") {
                f.status = Status::Renamed;
                f.old_path = Some(p.to_string());
            } else if let Some(p) = line.strip_prefix("rename to ") {
                f.path = p.to_string();
            } else if line.starts_with("Binary files") || line.starts_with("GIT binary patch") {
                f.binary = true;
            } else if let Some(p) = line.strip_prefix("--- a/") {
                if f.status != Status::Renamed {
                    f.path = p.trim_end_matches('\t').to_string();
                }
            } else if let Some(p) = line.strip_prefix("+++ b/") {
                f.path = p.trim_end_matches('\t').to_string();
            }
            continue;
        }
        if line.starts_with("@@") {
            let (o, n) = parse_range(line);
            old = o;
            new = n;
            f.hunks.push(Hunk {
                header: line.to_string(),
                lines: vec![],
            });
            continue;
        }
        let Some(h) = f.hunks.last_mut() else {
            continue;
        };
        let (kind, body) = match line.chars().next() {
            Some('+') => (Kind::Add, &line[1..]),
            Some('-') => (Kind::Del, &line[1..]),
            Some(' ') => (Kind::Ctx, &line[1..]),
            None => (Kind::Ctx, ""),
            _ => continue, // "\ No newline at end of file"
        };
        let (o, n) = match kind {
            Kind::Add => (None, Some(new)),
            Kind::Del => (Some(old), None),
            Kind::Ctx => (Some(old), Some(new)),
        };
        if o.is_some() {
            old += 1;
        }
        if n.is_some() {
            new += 1;
        }
        h.lines.push(DLine {
            kind,
            old: o,
            new: n,
            text: clean(body),
            emph: None,
            hl: vec![],
        });
    }
    if let Some(mut f) = cur.take() {
        f.finish();
        files.push(f);
    }
    files
}

/// For runs of deletions followed by additions, mark the differing middle of paired lines.
fn mark_emph(lines: &mut [DLine]) {
    let mut i = 0;
    while i < lines.len() {
        if lines[i].kind != Kind::Del {
            i += 1;
            continue;
        }
        let ds = i;
        while i < lines.len() && lines[i].kind == Kind::Del {
            i += 1;
        }
        let as_ = i;
        while i < lines.len() && lines[i].kind == Kind::Add {
            i += 1;
        }
        let n = (as_ - ds).min(i - as_);
        for k in 0..n {
            let a: Vec<char> = lines[ds + k].text.chars().collect();
            let b: Vec<char> = lines[as_ + k].text.chars().collect();
            let p = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
            let s = a[p..]
                .iter()
                .rev()
                .zip(b[p..].iter().rev())
                .take_while(|(x, y)| x == y)
                .count();
            if p + s == 0 {
                continue; // fully rewritten, line colour is enough
            }
            lines[ds + k].emph = Some((p, a.len() - s));
            lines[as_ + k].emph = Some((p, b.len() - s));
        }
    }
}

#[cfg(test)]
mod ops_tests;

#[cfg(test)]
mod tests {
    use super::*;

    const D: &str = "diff --git a/src/a.rs b/src/a.rs\nindex 1..2 100644\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,3 +1,3 @@ fn x\n keep\n-let a = 1;\n+let a = 2;\n tail\ndiff --git a/new.txt b/new.txt\nnew file mode 100644\n--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1 @@\n+hi\n";

    #[test]
    fn parses() {
        let f = parse_diff(D);
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].path, "src/a.rs");
        assert_eq!((f[0].adds, f[0].dels), (1, 1));
        let l = &f[0].hunks[0].lines;
        assert_eq!(l[1].old, Some(2));
        assert_eq!(l[2].new, Some(2));
        assert_eq!(l[1].emph, Some((8, 9)));
        assert_eq!(f[1].status, Status::Added);
    }

    #[test]
    fn parses_rename_delete_and_binary() {
        let d = "diff --git a/old.rs b/new.rs\nsimilarity index 90%\nrename from old.rs\nrename to new.rs\n\
diff --git a/gone.txt b/gone.txt\ndeleted file mode 100644\n--- a/gone.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-bye\n\
diff --git a/img.png b/img.png\nBinary files a/img.png and b/img.png differ\n";
        let f = parse_diff(d);
        assert_eq!(f.len(), 3);
        assert_eq!(f[0].status, Status::Renamed);
        assert_eq!(f[0].path, "new.rs");
        assert_eq!(f[0].old_path.as_deref(), Some("old.rs"));
        assert_eq!(f[1].status, Status::Deleted);
        assert_eq!(f[1].path, "gone.txt");
        assert_eq!((f[1].adds, f[1].dels), (0, 1));
        assert!(f[2].binary);
        assert!(f[2].hunks.is_empty());
    }

    #[test]
    fn skips_no_newline_marker_and_expands_tabs() {
        let d = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -5 +5 @@\n-old\n\\ No newline at end of file\n+\tnew\r\n";
        let f = parse_diff(d);
        let l = &f[0].hunks[0].lines;
        assert_eq!(l.len(), 2);
        assert_eq!((l[0].old, l[1].new), (Some(5), Some(5)));
        assert_eq!(l[1].text, "    new");
        assert_eq!(l[0].emph, None, "fully rewritten lines get no emphasis");
    }

    #[test]
    fn hunk_patch_picks_one_hunk_and_keeps_crlf() {
        let raw = "diff --git a/x.txt b/x.txt\nindex 1..2 100644\n--- a/x.txt\n+++ b/x.txt\n@@ -1 +1 @@\n-a\r\n+b\r\n@@ -9 +9 @@\n-c\r\n+d\r\n\
diff --git a/y.txt b/y.txt\n--- a/y.txt\n+++ b/y.txt\n@@ -1 +1 @@\n-e\n+f\n";
        let (p, h) = hunk_patch(raw, "x.txt", 1).unwrap();
        assert_eq!(h, "@@ -9 +9 @@");
        assert_eq!(
            p,
            "diff --git a/x.txt b/x.txt\nindex 1..2 100644\n--- a/x.txt\n+++ b/x.txt\n@@ -9 +9 @@\n-c\r\n+d\r\n"
        );
        let (p, _) = hunk_patch(raw, "y.txt", 0).unwrap();
        assert!(p.starts_with("diff --git a/y.txt") && p.ends_with("+f\n"));
        assert!(hunk_patch(raw, "x.txt", 2).is_none());
        assert!(hunk_patch(raw, "z.txt", 0).is_none());
    }

    #[test]
    fn partial_hunk_keeps_only_picked_lines() {
        let p = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,3 +1,3 @@ fn\n-a\r\n+A\r\n b\r\n-c\r\n+C\r\n";
        let pick: std::collections::HashSet<usize> = [0, 1].into();
        assert_eq!(
            partial_hunk(p, &pick, false).unwrap(),
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,3 +1,3 @@ fn\n-a\r\n+A\r\n b\r\n c\r\n"
        );
        let pick: std::collections::HashSet<usize> = [3, 4].into();
        assert_eq!(
            partial_hunk(p, &pick, true).unwrap(),
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,3 +1,3 @@ fn\n A\r\n b\r\n-c\r\n+C\r\n"
        );
        let pick: std::collections::HashSet<usize> = [1].into();
        assert_eq!(
            partial_hunk(p, &pick, false).unwrap(),
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,3 +1,4 @@ fn\n a\r\n+A\r\n b\r\n c\r\n"
        );
        assert!(
            partial_hunk(p, &[2].into(), false).is_none(),
            "context only"
        );
    }

    #[test]
    fn git_dir_file_uses_one_kind_of_slash() {
        let d = std::env::temp_dir().join(format!("ezcode-gd-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        git(&d, &["init", "-q"]).unwrap();
        let f = git_dir_file(&d, "ezcode-review.md").unwrap();
        let shown = f.display().to_string();
        let wrong = if cfg!(windows) { '/' } else { '\\' };
        assert!(!shown.contains(wrong), "{shown}");
        assert!(
            shown.ends_with("ezcode-review.md") && f.parent().unwrap().is_dir(),
            "{shown}"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn hash_changes_with_content() {
        let a = parse_diff(D);
        let b = parse_diff(&D.replace("let a = 2;", "let a = 3;"));
        assert_ne!(a[0].hash, b[0].hash);
        assert_eq!(a[1].hash, b[1].hash);
        assert_eq!(
            a[0].hash,
            parse_diff(D)[0].hash,
            "FNV-1a hash is deterministic"
        );
    }

    #[test]
    fn diff_sections_handles_paths_containing_space_b_slash_and_deletions() {
        let raw = "diff --git a/dir b/sub.rs b/dir b/sub.rs\nBinary files a/dir b/sub.rs and b/dir b/sub.rs differ\n\
diff --git a/gone.txt b/gone.txt\ndeleted file mode 100644\n--- a/gone.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-bye\n";
        let secs = diff_sections(raw);
        assert_eq!(secs.len(), 2);
        assert_eq!(
            (secs[0].old_path, secs[0].new_path),
            ("dir b/sub.rs", "dir b/sub.rs")
        );
        assert_eq!(
            (secs[1].old_path, secs[1].new_path),
            ("gone.txt", "gone.txt")
        );
        let parsed = parse_diff(raw);
        assert_eq!(parsed[0].path, "dir b/sub.rs");
    }

    #[test]
    fn odd_hunk_header_does_not_panic() {
        assert_eq!(parse_range("@@ é +1 @@"), (0, 1));
        assert_eq!(
            parse_diff("diff --git a/x b/x\n@@ é\n+a\n")[0].hunks.len(),
            1
        );
    }

    #[test]
    fn partial_hunk_rewrites_dev_null_for_added_and_deleted_files() {
        let added = "diff --git a/new.txt b/new.txt\nnew file mode 100644\nindex 0000000..1234567\n--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1,3 @@\n+one\n+two\n+three\n";
        let rev = partial_hunk(added, &[1].into(), true).unwrap();
        assert!(
            rev.contains("--- a/new.txt\n+++ b/new.txt\n@@ -1,2 +1,3 @@\n one\n+two\n three\n"),
            "{rev}"
        );
        assert!(!rev.contains("new file mode"), "{rev}");

        let deleted = "diff --git a/gone.txt b/gone.txt\ndeleted file mode 100644\nindex 1234567..0000000\n--- a/gone.txt\n+++ /dev/null\n@@ -1,3 +0,0 @@\n-one\n-two\n-three\n";
        let fwd = partial_hunk(deleted, &[1].into(), false).unwrap();
        assert!(
            fwd.contains("--- a/gone.txt\n+++ b/gone.txt\n@@ -1,3 +1,2 @@\n one\n-two\n three\n"),
            "{fwd}"
        );
        assert!(!fwd.contains("deleted file mode"), "{fwd}");
    }
}
