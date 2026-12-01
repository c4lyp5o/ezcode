use std::path::Path;

const MAX_UNDO: usize = 100;

#[derive(Clone)]
struct Snapshot {
    lines: Vec<String>,
    row: usize,
    col: usize,
}

pub struct EditorBuf {
    pub lines: Vec<String>,
    pub crlf: bool,
    pub trailing_nl: bool,
    pub row: usize,
    pub col: usize,
    pub dirty: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
}

impl EditorBuf {
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let text = String::from_utf8_lossy(bytes);
        let crlf = text.contains("\r\n");
        let trailing_nl = text.ends_with('\n');
        let mut lines: Vec<String> = text
            .split('\n')
            .map(|l| l.trim_end_matches('\r').to_string())
            .collect();
        if trailing_nl && lines.len() > 1 && lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        if lines.is_empty() {
            lines.push(String::new());
        }
        Self {
            lines,
            crlf,
            trailing_nl,
            row: 0,
            col: 0,
            dirty: false,
            undo: vec![],
            redo: vec![],
        }
    }

    pub fn to_text(&self) -> String {
        let eol = if self.crlf { "\r\n" } else { "\n" };
        let mut s = self.lines.join(eol);
        if self.trailing_nl {
            s.push_str(eol);
        }
        s
    }

    pub fn save(&mut self, path: &Path) -> std::io::Result<()> {
        std::fs::write(path, self.to_text())?;
        self.dirty = false;
        Ok(())
    }

    fn snapshot(&mut self) {
        if self.undo.len() >= MAX_UNDO {
            self.undo.remove(0);
        }
        self.undo.push(Snapshot {
            lines: self.lines.clone(),
            row: self.row,
            col: self.col,
        });
        self.redo.clear();
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop() else {
            return false;
        };
        self.redo.push(Snapshot {
            lines: std::mem::replace(&mut self.lines, prev.lines),
            row: self.row,
            col: self.col,
        });
        self.row = prev.row;
        self.col = prev.col;
        self.dirty = true;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push(Snapshot {
            lines: std::mem::replace(&mut self.lines, next.lines),
            row: self.row,
            col: self.col,
        });
        self.row = next.row;
        self.col = next.col;
        self.dirty = true;
        true
    }

    fn line_len(&self, row: usize) -> usize {
        self.lines.get(row).map_or(0, |l| l.chars().count())
    }

    fn byte_idx(s: &str, char_col: usize) -> usize {
        s.char_indices().nth(char_col).map_or(s.len(), |(i, _)| i)
    }

    pub fn clamp_cursor(&mut self) {
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        self.row = self.row.min(self.lines.len() - 1);
        self.col = self.col.min(self.line_len(self.row));
    }

    pub fn insert_char(&mut self, c: char) {
        self.snapshot();
        self.clamp_cursor();
        let idx = Self::byte_idx(&self.lines[self.row], self.col);
        self.lines[self.row].insert(idx, c);
        self.col += 1;
        self.dirty = true;
    }

    pub fn insert_tab(&mut self, tab_width: usize) {
        self.snapshot();
        self.clamp_cursor();
        let spaces = " ".repeat(tab_width);
        let idx = Self::byte_idx(&self.lines[self.row], self.col);
        self.lines[self.row].insert_str(idx, &spaces);
        self.col += tab_width;
        self.dirty = true;
    }

    pub fn insert_str(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        self.snapshot();
        self.clamp_cursor();
        let normalized = s.replace("\r\n", "\n").replace('\r', "\n");
        let parts: Vec<&str> = normalized.split('\n').collect();
        let idx = Self::byte_idx(&self.lines[self.row], self.col);
        let tail = self.lines[self.row].split_off(idx);
        self.lines[self.row].push_str(parts[0]);
        if parts.len() == 1 {
            self.col += parts[0].chars().count();
            self.lines[self.row].push_str(&tail);
        } else {
            for (i, part) in parts.iter().enumerate().skip(1) {
                let mut line = (*part).to_string();
                if i == parts.len() - 1 {
                    self.col = line.chars().count();
                    line.push_str(&tail);
                }
                self.row += 1;
                self.lines.insert(self.row, line);
            }
        }
        self.dirty = true;
    }

    pub fn newline(&mut self) {
        self.snapshot();
        self.clamp_cursor();
        let indent: String = self.lines[self.row]
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        let idx = Self::byte_idx(&self.lines[self.row], self.col);
        let tail = self.lines[self.row].split_off(idx);
        let indent_len = indent.chars().count();
        self.row += 1;
        self.lines.insert(self.row, format!("{indent}{tail}"));
        self.col = indent_len;
        self.dirty = true;
    }

    pub fn backspace(&mut self) {
        self.clamp_cursor();
        if self.col == 0 && self.row == 0 {
            return;
        }
        self.snapshot();
        if self.col > 0 {
            let start = Self::byte_idx(&self.lines[self.row], self.col - 1);
            let end = Self::byte_idx(&self.lines[self.row], self.col);
            self.lines[self.row].replace_range(start..end, "");
            self.col -= 1;
        } else {
            let cur = self.lines.remove(self.row);
            self.row -= 1;
            self.col = self.line_len(self.row);
            self.lines[self.row].push_str(&cur);
        }
        self.dirty = true;
    }

    pub fn delete(&mut self) {
        self.clamp_cursor();
        let len = self.line_len(self.row);
        if self.col == len && self.row + 1 >= self.lines.len() {
            return;
        }
        self.snapshot();
        if self.col < len {
            let start = Self::byte_idx(&self.lines[self.row], self.col);
            let end = Self::byte_idx(&self.lines[self.row], self.col + 1);
            self.lines[self.row].replace_range(start..end, "");
        } else {
            let next = self.lines.remove(self.row + 1);
            self.lines[self.row].push_str(&next);
        }
        self.dirty = true;
    }

    pub fn replace_all(&mut self, text: &str) {
        let new_buf = Self::from_bytes(text.as_bytes());
        if new_buf.lines == self.lines {
            return;
        }
        self.snapshot();
        self.lines = new_buf.lines;
        self.clamp_cursor();
        self.dirty = true;
    }

    pub fn move_up(&mut self, n: usize) {
        self.row = self.row.saturating_sub(n);
        self.clamp_cursor();
    }

    pub fn move_down(&mut self, n: usize) {
        self.row = (self.row + n).min(self.lines.len().saturating_sub(1));
        self.clamp_cursor();
    }

    pub fn move_left(&mut self) {
        if self.col > 0 {
            self.col -= 1;
        } else if self.row > 0 {
            self.row -= 1;
            self.col = self.line_len(self.row);
        }
    }

    pub fn move_right(&mut self) {
        if self.col < self.line_len(self.row) {
            self.col += 1;
        } else if self.row + 1 < self.lines.len() {
            self.row += 1;
            self.col = 0;
        }
    }

    pub fn move_home(&mut self) {
        self.col = 0;
    }

    pub fn move_end(&mut self) {
        self.col = self.line_len(self.row);
    }

    pub fn move_word_left(&mut self) {
        let chars: Vec<char> = self.lines[self.row].chars().collect();
        let mut c = self.col.min(chars.len());
        while c > 0 && !chars[c - 1].is_alphanumeric() && chars[c - 1] != '_' {
            c -= 1;
        }
        while c > 0 && (chars[c - 1].is_alphanumeric() || chars[c - 1] == '_') {
            c -= 1;
        }
        self.col = c;
    }

    pub fn move_word_right(&mut self) {
        let chars: Vec<char> = self.lines[self.row].chars().collect();
        let mut c = self.col.min(chars.len());
        while c < chars.len() && (chars[c].is_alphanumeric() || chars[c] == '_') {
            c += 1;
        }
        while c < chars.len() && !chars[c].is_alphanumeric() && chars[c] != '_' {
            c += 1;
        }
        self.col = c;
    }

    /// Visual column (expanding `\t` to 4 spaces, matching `git::clean`).
    pub fn visual_col(&self) -> usize {
        self.lines
            .get(self.row)
            .map(|l| {
                l.chars()
                    .take(self.col)
                    .map(|c| if c == '\t' { 4 } else { 1 })
                    .sum()
            })
            .unwrap_or(0)
    }

    /// Convert a visual column back to a char index on `row`.
    pub fn char_col_from_visual(&self, row: usize, vis: usize) -> usize {
        let Some(l) = self.lines.get(row) else {
            return 0;
        };
        let mut acc = 0;
        for (i, c) in l.chars().enumerate() {
            if acc >= vis {
                return i;
            }
            acc += if c == '\t' { 4 } else { 1 };
        }
        l.chars().count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_crlf_and_edits_with_undo() {
        let mut buf = EditorBuf::from_bytes(b"fn main() {\r\n    let x = 1;\r\n}\r\n");
        assert!(buf.crlf);
        assert!(buf.trailing_nl);
        buf.row = 1;
        buf.col = 13;
        buf.backspace();
        buf.insert_char('2');
        assert_eq!(buf.lines[1], "    let x = 2;");
        assert!(buf.dirty);
        assert_eq!(buf.to_text(), "fn main() {\r\n    let x = 2;\r\n}\r\n");
        assert!(buf.undo());
        assert_eq!(buf.lines[1], "    let x = ;");
        assert!(buf.undo());
        assert_eq!(buf.lines[1], "    let x = 1;");
        assert!(buf.redo());
        assert!(buf.redo());
        assert_eq!(buf.lines[1], "    let x = 2;");
    }

    #[test]
    fn newline_autoindents_and_paste_multiline() {
        let mut buf = EditorBuf::from_bytes(b"    let a = 1;\n");
        buf.col = 14;
        buf.newline();
        assert_eq!(buf.row, 1);
        assert_eq!(buf.col, 4);
        assert_eq!(buf.lines[1], "    ");
        buf.insert_str("let b = 2;\n    let c = 3;");
        assert_eq!(buf.lines.len(), 3);
        assert_eq!(buf.lines[1], "    let b = 2;");
        assert_eq!(buf.lines[2], "    let c = 3;");
    }

    #[test]
    fn round_trips_without_trailing_newline_and_empty() {
        let buf = EditorBuf::from_bytes(b"a\nb");
        assert!(!buf.crlf && !buf.trailing_nl);
        assert_eq!(buf.to_text(), "a\nb");
        let empty = EditorBuf::from_bytes(b"");
        assert_eq!(empty.lines, vec![String::new()]);
        assert_eq!(empty.to_text(), "");
    }

    #[test]
    fn backspace_and_delete_join_lines_and_respect_multibyte() {
        let mut buf = EditorBuf::from_bytes("héllo\nworld\n".as_bytes());
        buf.col = 2;
        buf.backspace();
        assert_eq!(buf.lines[0], "hllo");
        buf.row = 1;
        buf.col = 0;
        buf.backspace();
        assert_eq!(buf.lines, vec!["hlloworld".to_string()]);
        assert_eq!((buf.row, buf.col), (0, 4));
        buf.move_end();
        buf.delete();
        assert_eq!(buf.lines, vec!["hlloworld".to_string()]);
        buf.move_home();
        buf.backspace();
        assert_eq!(buf.lines[0], "hlloworld");
    }

    #[test]
    fn word_motion_and_tab_columns() {
        let mut buf = EditorBuf::from_bytes(b"foo_bar  baz");
        buf.move_end();
        buf.move_word_left();
        assert_eq!(buf.col, 9);
        buf.move_word_left();
        assert_eq!(buf.col, 0);
        buf.move_word_right();
        assert_eq!(buf.col, 9);

        let mut tabbed = EditorBuf::from_bytes(b"\tx");
        tabbed.col = 2;
        assert_eq!(tabbed.visual_col(), 5);
        assert_eq!(tabbed.char_col_from_visual(0, 4), 1);
        assert_eq!(tabbed.char_col_from_visual(0, 99), 2);
    }

    #[test]
    fn replace_all_is_undoable_and_skips_no_ops() {
        let mut buf = EditorBuf::from_bytes(b"x = 1\n");
        buf.replace_all("x = 1\n");
        assert!(!buf.dirty);
        assert!(!buf.undo());
        buf.replace_all("x = 1\ny = 2\n");
        assert!(buf.dirty);
        assert_eq!(buf.lines.len(), 2);
        assert!(buf.undo());
        assert_eq!(buf.lines, vec!["x = 1".to_string()]);
    }
}
