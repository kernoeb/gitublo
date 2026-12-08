//! JSON highlighting with keys apart from values. The built-in one colours
//! a key as a string, since its innermost scope is one.

use std::ops::Range;
use std::time::{Duration, Instant};

use nsh_base::editor::{
    EditorHighlighter, EditorText, EditorTextEdit, EditorToken, EditorTokens, register_highlighter,
};

/// Replaces the built-in highlighting of JSON in every diff view.
pub fn register() {
    register_highlighter("JSON", || Box::new(Json::default()));
}

/// A JSON string never spans lines, so each line is read on its own.
#[derive(Default)]
struct Json {
    /// The first line not highlighted yet, and where it starts.
    line: usize,
    offset: usize,
    buf: String,
}

impl EditorHighlighter for Json {
    fn edited(&mut self, edit: &EditorTextEdit) {
        if edit.first_line < self.line {
            self.line = 0;
            self.offset = 0;
        }
    }

    fn highlight(
        &mut self,
        text: &EditorText,
        last_line: usize,
        budget: Duration,
        tokens: &mut EditorTokens,
    ) -> bool {
        let started = Instant::now();
        while self.line <= last_line && self.offset < text.len() {
            let more = text.read_line(self.offset, &mut self.buf);
            tokens.line(self.line, scan(self.buf.trim_end_matches('\n')));
            self.offset += self.buf.len();
            self.line += 1;
            if !more {
                return true;
            }
            if started.elapsed() > budget {
                break;
            }
        }
        self.line > last_line || self.offset >= text.len()
    }

    fn frontier(&self) -> usize {
        self.line
    }
}

/// The tokens of one line: keys, strings, literals and `//` comments.
fn scan(line: &str) -> Vec<(Range<usize>, EditorToken)> {
    let b = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        match b[i] {
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i = (i + 1).min(b.len());
                let rest = line[i..].trim_start();
                // Keys take the blue of names: the yellow of keys is too close to
                // the orange of numbers.
                let kind = if rest.starts_with(':') {
                    EditorToken::Title
                } else {
                    EditorToken::String
                };
                out.push((start..i, kind));
            }
            b'-' | b'0'..=b'9' => {
                while i < b.len() && matches!(b[i], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')
                {
                    i += 1;
                }
                out.push((start..i, EditorToken::Number));
            }
            b'a'..=b'z' => {
                while i < b.len() && b[i].is_ascii_alphabetic() {
                    i += 1;
                }
                if matches!(&line[start..i], "true" | "false" | "null") {
                    out.push((start..i, EditorToken::Number));
                }
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                out.push((start..b.len(), EditorToken::Comment));
                break;
            }
            _ => i += 1,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(line: &str) -> Vec<(&str, EditorToken)> {
        scan(line).into_iter().map(|(r, k)| (&line[r], k)).collect()
    }

    #[test]
    fn keys_apart_from_values() {
        assert_eq!(
            kinds(r#"  "name": "demo", "n" : -1.5e3, "ok": true"#),
            [
                (r#""name""#, EditorToken::Title),
                (r#""demo""#, EditorToken::String),
                (r#""n""#, EditorToken::Title),
                ("-1.5e3", EditorToken::Number),
                (r#""ok""#, EditorToken::Title),
                ("true", EditorToken::Number),
            ]
        );
    }

    #[test]
    fn escapes_comments_and_open_strings() {
        assert_eq!(
            kinds(r#""a\"b": null // é"#),
            [
                (r#""a\"b""#, EditorToken::Title),
                ("null", EditorToken::Number),
                ("// é", EditorToken::Comment),
            ]
        );
        assert_eq!(kinds(r#""open \"#), [(r#""open \"#, EditorToken::String)]);
    }
}
