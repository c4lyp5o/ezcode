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
        let (path, note) = match head.rsplit_once(" #") {
            Some((p, n)) => (p.trim(), n.trim().parse::<usize>().ok()),
            None => (head.trim(), None),
        };
        let path = path.trim_matches('`').trim_start_matches("./");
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
        if done && !path.is_empty() && !old.iter().all(|l| l.trim().is_empty()) {
            out.push(Proposal {
                path: path.to_string(),
                note: note.and_then(|n| n.checked_sub(1)),
                old: old.join("\n"),
                new: new.join("\n"),
            });
        }
    }
    out
}

/// Apply one proposal to file content. The old text must appear exactly once.
/// Line endings follow the file, so CRLF files stay CRLF.
pub fn apply_to(content: &str, p: &Proposal) -> Result<String, String> {
    let fix = |s: &str| {
        let s = s.replace("\r\n", "\n");
        if content.contains("\r\n") {
            s.replace('\n', "\r\n")
        } else {
            s
        }
    };
    let (old, new) = (fix(&p.old), fix(&p.new));
    match content.matches(&old).count() {
        1 => Ok(content.replacen(&old, &new, 1)),
        0 => Err(format!("{}: the lines to replace were not found", p.path)),
        n => Err(format!("{}: the lines to replace appear {n} times", p.path)),
    }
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
}
