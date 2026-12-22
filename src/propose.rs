use crate::notes::Note;

/// One edit the AI proposes. ezcode applies it only when the user presses `y`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    pub path: String,
    /// index into the notes that were sent (0-based)
    pub note: Option<usize>,
    pub old: String,
    pub new: String,
}

impl Proposal {
    /// No existing lines to replace: the AI wants a new file created.
    pub fn is_new_file(&self) -> bool {
        self.old.is_empty()
    }
}

const START: &str = "@@@ EDIT ";
const WITH: &str = "@@@ WITH";
const END: &str = "@@@ END";

/// Instructions plus the numbered notes. The AI reads code with its read-only tools
/// and answers with edit blocks that ezcode can parse.
pub fn prompt(notes: &[Note]) -> String {
    let mut s = String::from(
        "Address these review notes. Read the code first with your tools. \
For each note you can fix, reply with one or more edit blocks in exactly this format:\n\n\
@@@ EDIT <repo-relative path> #<note number>\n<exact existing lines to replace>\n@@@ WITH\n<replacement lines>\n@@@ END\n\n\
Rules: the existing lines must match the file exactly and appear only once, so include enough context. \
To create a new file, leave the existing lines empty. \
Keep edits small and only change what the note asks. You cannot write files; the user reviews every block and applies it. \
If a note needs no change or you are unsure, say why in one line instead of an edit block.\n\nNotes:\n",
    );
    for (i, n) in notes.iter().enumerate() {
        let side = match (n.old, n.stale) {
            (true, _) => " (removed line)",
            (_, true) => " (this line changed since; find it by the quoted code)",
            _ => "",
        };
        s.push_str(&format!(
            "#{} `{}:{}`{side}: {}\n",
            i + 1,
            n.path,
            n.line,
            n.text
        ));
        if !n.code.trim().is_empty() {
            s.push_str(&format!("   > {}\n", n.code.trim()));
        }
    }
    s
}

/// Pull every complete edit block out of the AI's answer. Broken blocks are skipped.
pub fn parse(text: &str) -> Vec<Proposal> {
    let mut out = vec![];
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let Some(head) = line.trim_end().strip_prefix(START) else {
            continue;
        };
        let head = head.trim().trim_matches('`');
        let (path, note) = match head.rsplit_once(" #") {
            Some((p, n)) => (
                p.trim(),
                n.trim().trim_end_matches('`').parse::<usize>().ok(),
            ),
            None => (head, None),
        };
        let norm_path = path.trim_matches('`').replace('\\', "/");
        let path = norm_path.trim_start_matches("./");
        let (mut old, mut new, mut in_new, mut done) = (vec![], vec![], false, false);
        for l in lines.by_ref() {
            match l.trim_end() {
                WITH if !in_new => in_new = true,
                END if in_new => {
                    done = true;
                    break;
                }
                _ if in_new => new.push(l),
                _ => old.push(l),
            }
        }
        if done && !path.is_empty() {
            let blank = old.iter().all(|l| l.trim().is_empty());
            out.push(Proposal {
                path: path.to_string(),
                note: note.and_then(|n| n.checked_sub(1)),
                old: if blank { String::new() } else { old.join("\n") },
                new: new.join("\n"),
            });
        }
    }
    out
}

/// Apply one proposal to file content. The old text must appear exactly once.
/// Line endings follow the file, so CRLF files stay CRLF.
pub fn apply_to(content: &str, p: &Proposal) -> Result<String, String> {
    let first = apply_as_written(content, p);
    // the AI reads files through `llm::escape_tool_result`, which shows a `<tool_result`
    // tag as `<\tool_result` (`</` as `<\/`); an edit copied from such a read names the
    // file's lines in that form, so look again with the tags as the file has them
    let (old, new) = (unescape_tool_tags(&p.old), unescape_tool_tags(&p.new));
    match first {
        Err(e) if old != p.old && e.contains("were not found") => apply_as_written(
            content,
            &Proposal {
                old,
                new,
                ..p.clone()
            },
        ),
        r => r,
    }
}

/// Undo `llm::escape_tool_result`'s change to `<tool_result` and `</tool_result` tags,
/// also when a model doubled the backslash (`<\\/tool_result`).
fn unescape_tool_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find("<\\") {
        out.push_str(&rest[..at + 1]);
        let after = rest[at + 1..].trim_start_matches('\\');
        let tag = after.strip_prefix('/').unwrap_or(after);
        if tag.starts_with("tool_result") {
            rest = after;
        } else {
            rest = &rest[at + 1..];
        }
    }
    out.push_str(rest);
    out
}

fn apply_as_written(content: &str, p: &Proposal) -> Result<String, String> {
    let crlf = content.contains("\r\n");
    let fix = |s: &str| {
        let s = s.replace("\r\n", "\n");
        if crlf { s.replace('\n', "\r\n") } else { s }
    };
    let (old, new) = (fix(&p.old), fix(&p.new));
    match content.matches(&old).count() {
        1 => return Ok(content.replacen(&old, &new, 1)),
        0 => {}
        n => return Err(format!("{}: the lines to replace appear {n} times", p.path)),
    }
    // models often get trailing spaces or indentation slightly wrong: match line by line,
    // first ignoring trailing whitespace, then indentation, still requiring one match
    let eol = if crlf { "\r\n" } else { "\n" };
    let lines: Vec<&str> = content
        .split('\n')
        .map(|l| l.trim_end_matches('\r'))
        .collect();
    fn split_lines(s: &str) -> Vec<&str> {
        if s.is_empty() {
            vec![]
        } else {
            s.split('\n').map(|l| l.trim_end_matches('\r')).collect()
        }
    }
    let want = split_lines(&p.old);
    let new_lines = split_lines(&p.new);
    if want.is_empty() {
        return Err(format!("{}: the lines to replace were not found", p.path));
    }
    for loose in [false, true] {
        let same = |a: &str, b: &str| {
            if loose {
                a.trim() == b.trim()
            } else {
                a.trim_end() == b.trim_end()
            }
        };
        let starts: Vec<usize> = (0..lines.len().saturating_sub(want.len() - 1))
            .filter(|&i| want.iter().enumerate().all(|(k, w)| same(lines[i + k], w)))
            .collect();
        match starts.as_slice() {
            [] => continue,
            [at] => {
                let indent = |l: &str| l.len() - l.trim_start().len();
                let first = want.iter().position(|w| !w.trim().is_empty()).unwrap_or(0);
                let have = &lines[at + first][..indent(lines[at + first])];
                let had = &want[first][..indent(want[first])];
                let body: Vec<String> = new_lines
                    .iter()
                    .map(|l| {
                        if l.trim().is_empty() {
                            String::new()
                        } else {
                            match (loose, l.strip_prefix(had)) {
                                (true, Some(rest)) => format!("{have}{rest}"),
                                _ => (*l).to_string(),
                            }
                        }
                    })
                    .collect();
                let mut out: Vec<String> = lines[..*at].iter().map(|l| l.to_string()).collect();
                out.extend(body);
                out.extend(lines[at + want.len()..].iter().map(|l| l.to_string()));
                return Ok(out.join(eol));
            }
            many => {
                return Err(format!(
                    "{}: the lines to replace appear {} times",
                    p.path,
                    many.len()
                ));
            }
        }
    }
    Err(format!(
        "{}: the lines to replace were not found{}",
        p.path,
        nearest(&lines, &want)
    ))
}

/// Where the old text comes closest to the file, so a model can copy the right text
/// instead of guessing: the window holding the most of its lines (ignoring indentation),
/// and the first line in it that differs.
fn nearest(lines: &[&str], want: &[&str]) -> String {
    let show = |l: &str| {
        let l = l.trim();
        match l.char_indices().nth(160) {
            Some((i, _)) => format!("{}…", &l[..i]),
            None => l.to_string(),
        }
    };
    let same = |a: &str, b: &str| a.trim() == b.trim();
    // models usually start right and go wrong partway: rank by the matching lines at the
    // start, then by matching lines in all
    let at_line = |i: usize, k: usize| lines.get(i + k).is_some_and(|l| same(l, want[k]));
    let best = (0..lines.len())
        .map(|i| {
            let lead = (0..want.len()).take_while(|&k| at_line(i, k)).count();
            let hits = (0..want.len())
                .filter(|&k| !want[k].trim().is_empty() && at_line(i, k))
                .count();
            (lead, hits, i)
        })
        .max_by_key(|&(lead, hits, i)| (lead, hits, std::cmp::Reverse(i)))
        .map(|(_, hits, i)| (hits, i));
    let Some((hits, at)) = best.filter(|&(hits, _)| hits > 0) else {
        return format!(
            "; no line of the file matches any of its lines. Its first line is `{}`: re-read the file and copy the lines exactly",
            show(want[0])
        );
    };
    let Some(k) = (0..want.len()).find(|&k| !at_line(at, k)) else {
        return String::new();
    };
    let have = match lines.get(at + k) {
        Some(l) => format!("the file has `{}`", show(l)),
        None => "the file ends".to_string(),
    };
    format!(
        "; the closest match starts at line {} ({hits} of {} lines the same), but at line {} {have} where the edit has `{}`. Copy the lines from the file exactly",
        at + 1,
        want.len(),
        at + k + 1,
        show(want[k])
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_blocks_and_skips_broken_ones() {
        let text = "Sure.\n@@@ EDIT `src/a.rs` #2\n    let tmp = 1;\n@@@ WITH\n    let count = 1;\n@@@ END\n\
#1 needs no change.\n@@@ EDIT b.rs\nold\n@@@ WITH\n\n@@@ END\n@@@ EDIT c.rs #1\nno end marker\n@@@ WITH\nx\n";
        let p = parse(text);
        assert_eq!(p.len(), 2, "{p:?}");
        assert_eq!(p[0].path, "src/a.rs");
        assert_eq!(p[0].note, Some(1));
        assert_eq!(p[0].old, "    let tmp = 1;");
        assert_eq!(p[0].new, "    let count = 1;");
        assert_eq!((p[1].path.as_str(), p[1].note), ("b.rs", None));
        assert_eq!(p[1].new, "");
    }

    #[test]
    fn a_block_with_no_existing_lines_is_a_new_file() {
        let p = parse("@@@ EDIT scripts/e2e.sh\n@@@ WITH\n#!/bin/sh\necho hi\n@@@ END\n");
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].is_new_file());
        assert_eq!(p[0].new, "#!/bin/sh\necho hi");
        let p = parse("@@@ EDIT a.txt\n  \n@@@ WITH\nx\n@@@ END\n");
        assert!(p[0].is_new_file(), "blank lines count as none");
        assert!(!parse("@@@ EDIT a.txt\nold\n@@@ WITH\nx\n@@@ END\n")[0].is_new_file());
    }

    // a read shows `</tool_result>` as `<\/tool_result>` (llm::escape_tool_result); an
    // edit copied from it still applies, with the file's own tags
    #[test]
    fn an_edit_copied_from_an_escaped_read_applies() {
        let p = Proposal {
            path: "src/a.rs".into(),
            note: None,
            old: "let s = text.ends_with(\"<\\/tool_result>\");".into(),
            new: "let s = text.trim().ends_with(\"<\\/tool_result>\") || x.starts_with(\"<\\tool_result\");".into(),
        };
        let file = "fn f() {\n    let s = text.ends_with(\"</tool_result>\");\n}\n";
        assert_eq!(
            apply_to(file, &p).unwrap(),
            "fn f() {\n    let s = text.trim().ends_with(\"</tool_result>\") || x.starts_with(\"<tool_result\");\n}\n"
        );
        let doubled = Proposal {
            old: "let s = text.ends_with(\"<\\\\/tool_result>\");".into(),
            new: "let s = 1; // a <\\b> stays".into(),
            ..p.clone()
        };
        assert_eq!(
            apply_to(file, &doubled).unwrap(),
            "fn f() {\n    let s = 1; // a <\\b> stays\n}\n"
        );
        // a file that really holds the escaped form is matched as written
        let escaped = "let s = text.ends_with(\"<\\/tool_result>\");\n";
        assert!(
            apply_to(escaped, &p)
                .unwrap()
                .contains("<\\/tool_result>\") ||")
        );
    }

    // a miss names the closest place and the first line that differs, so the model can
    // copy the file's text instead of guessing again
    #[test]
    fn a_miss_points_at_the_first_line_that_differs() {
        let edit = |old: &str| Proposal {
            path: "src/a.rs".into(),
            note: None,
            old: old.into(),
            new: "x".into(),
        };
        let file = "fn a() {}\nfn stub() {\n    let t = \"<tool_result>\";\n    t\n}\n";
        let e = apply_to(
            file,
            &edit("fn stub() {\n    let t = \"<tool-result>\";\n    t\n}"),
        )
        .unwrap_err();
        assert!(e.starts_with("src/a.rs: the lines to replace were not found; the closest match starts at line 2 (3 of 4 lines the same), but at line 3 the file has `let t = \"<tool_result>\";` where the edit has `let t = \"<tool-result>\";`"), "{e}");
        let e = apply_to(file, &edit("fn stub() {\n    t\n}\nfn b() {}")).unwrap_err();
        assert!(
            e.contains("starts at line 2 (1 of 4 lines the same), but at line 3 the file has"),
            "{e}"
        );
        let e = apply_to(file, &edit("nothing like it")).unwrap_err();
        assert!(
            e.contains(
                "no line of the file matches any of its lines. Its first line is `nothing like it`"
            ),
            "{e}"
        );
    }

    #[test]
    fn applies_once_and_keeps_crlf() {
        let p = Proposal {
            path: "a.txt".into(),
            note: None,
            old: "b\nc".into(),
            new: "B\nC".into(),
        };
        assert_eq!(apply_to("a\r\nb\r\nc\r\n", &p).unwrap(), "a\r\nB\r\nC\r\n");
        assert_eq!(apply_to("a\nb\nc\n", &p).unwrap(), "a\nB\nC\n");
        assert!(apply_to("x\n", &p).unwrap_err().contains("not found"));
        assert!(
            apply_to("b\nc\nb\nc\n", &p)
                .unwrap_err()
                .contains("2 times")
        );
    }

    #[test]
    fn prompt_numbers_notes() {
        let n = Note {
            path: "a.rs".into(),
            line: 3,
            old: false,
            code: "let x;".into(),
            text: "rename".into(),
            ai: false,
            stale: false,
        };
        let s = prompt(&[n.clone(), n]);
        assert!(s.contains("#1 `a.rs:3`: rename\n   > let x;\n#2 "), "{s}");
    }

    #[test]
    fn applies_despite_trailing_spaces_or_indentation() {
        let p = |old: &str, new: &str| Proposal {
            path: "a.rs".into(),
            note: None,
            old: old.into(),
            new: new.into(),
        };
        let file = "fn a() {\r\n\tlet x = 1;   \r\n\tx\r\n}\r\n";
        // trailing spaces differ
        let out = apply_to(file, &p("\tlet x = 1;\n\tx", "\tlet x = 2;\n\tx")).unwrap();
        assert_eq!(out, "fn a() {\r\n\tlet x = 2;\r\n\tx\r\n}\r\n");
        // indentation differs: the model used spaces, the file uses a tab
        let out = apply_to(file, &p("    let x = 1;\n    x", "    let y = 1;\n    y")).unwrap();
        assert_eq!(out, "fn a() {\r\n\tlet y = 1;\r\n\ty\r\n}\r\n");
        // still refuses when the loose match is not unique
        let twice = "a\n  b\na\n  b\n";
        assert!(
            apply_to(twice, &p("a\nb", "c"))
                .unwrap_err()
                .contains("2 times")
        );
        assert!(
            apply_to(file, &p("nothing like it", "x"))
                .unwrap_err()
                .contains("not found")
        );
        // loose re-indent preserves clean blank lines without trailing indent spaces,
        // and parses Windows-style paths
        let spaced = "fn f() {\n    let a = 1;\n    let b = 2;\n}\n";
        let out = apply_to(
            spaced,
            &p("let a = 1;\nlet b = 2;", "let a = 10;\n\nlet b = 20;"),
        )
        .unwrap();
        assert_eq!(out, "fn f() {\n    let a = 10;\n\n    let b = 20;\n}\n");
        let win = parse("@@@ EDIT `src\\sub\\a.rs` #1\nx\n@@@ WITH\ny\n@@@ END\n");
        assert_eq!(win[0].path, "src/sub/a.rs");
    }
}
