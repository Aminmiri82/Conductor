//! Keep one string and a byte offset per line. Only visible rows need styled text,
//! and a second index is needed only for a wrapped or folded document.
use std::{collections::BTreeMap, ops::Range};

pub(super) type Folds = BTreeMap<usize, usize>;

pub(super) struct Document {
    pub text: String,
    starts: Vec<usize>,
    widest: usize,
    long_lines: BTreeMap<usize, Tokens>,
}

impl Document {
    pub fn new(text: String) -> Self {
        let mut starts = vec![0];
        let mut widest = 0;
        for (i, _) in text.match_indices('\n') {
            widest = widest.max(i - starts.last().unwrap());
            starts.push(i + 1);
        }
        widest = widest.max(text.len() - starts.last().unwrap());
        let mut doc = Self {
            text,
            starts,
            widest,
            long_lines: BTreeMap::new(),
        };
        // A whole response can be a single, multi-megabyte JSON string.
        // Never rescan that string for every soft wrap on every frame.
        const LONG_LINE: usize = 2048;
        if widest > LONG_LINE {
            for line in 0..doc.starts.len() {
                let text = doc.line(line);
                if text.len() > LONG_LINE {
                    doc.long_lines.insert(line, tokenize(text));
                }
            }
        }
        doc
    }

    pub fn tokens(&self, line: usize) -> impl Iterator<Item = (Range<usize>, Token)> {
        self.long_lines
            .get(&line)
            .cloned()
            .unwrap_or_else(|| tokenize(self.line(line)))
            .into_iter()
            .flatten()
    }

    pub fn line_at(&self, byte: usize) -> usize {
        self.starts.partition_point(|&start| start <= byte) - 1
    }

    pub fn line(&self, line: usize) -> &str {
        let end = self
            .starts
            .get(line + 1)
            .copied()
            .unwrap_or(self.text.len());
        let text = &self.text[self.starts[line]..end];
        let text = text.strip_suffix('\n').unwrap_or(text);
        text.strip_suffix('\r').unwrap_or(text)
    }

    pub fn line_range(&self, line: usize) -> Range<usize> {
        let start = self.starts[line];
        start..start + self.line(line).len()
    }

    // The backend writes exactly one item per line and puts a non-empty
    // container's closing delimiter on its own line at the opening indentation.
    pub fn closing_line(&self, line: usize) -> Option<usize> {
        let open = self.line(line);
        let indent = open.len() - open.trim_start().len();
        let close = if open.ends_with('{') { b'}' } else { b']' };
        (line + 1..self.starts.len()).find(|&i| self.line(i).as_bytes().get(indent) == Some(&close))
    }

    // Pretty JSON has delimiters at predictable boundaries. Look up a pair
    // only on click, avoiding a second per-line index for large responses.
    pub fn bracket_pair(&self, cursor: usize) -> Option<[usize; 2]> {
        let line = self.line_at(cursor);
        let source = self.line(line);
        let value = source.trim_end_matches(',');
        let start = self.starts[line];
        let end = start + value.len();
        if (value.ends_with("{}") || value.ends_with("[]")) && cursor >= end - 2 && cursor <= end {
            return Some([end - 2, end - 1]);
        }
        let indent = source.len() - source.trim_start().len();
        if value.ends_with(['{', '[']) && (end - 1..=end).contains(&cursor) {
            let close = self.closing_line(line)?;
            return Some([end - 1, self.starts[close] + indent]);
        }
        if value.trim_start().starts_with(['}', ']']) && (end - 1..=end).contains(&cursor) {
            let open = (0..line).rev().find(|&index| {
                let text = self.line(index);
                text.ends_with(['{', '[']) && text.len() - text.trim_start().len() == indent
            })?;
            return Some([self.line_range(open).end - 1, end - 1]);
        }
        None
    }

    pub fn rows(&self, columns: usize, folds: &Folds) -> Rows {
        if folds.is_empty() && self.widest <= columns {
            return Rows::default();
        }
        let mut starts = Vec::with_capacity(self.starts.len());
        let mut line = 0;
        while line < self.starts.len() {
            let mut start = self.starts[line];
            starts.push(start);
            let end = self.line_range(line).end;
            while end - start > columns {
                // A byte budget is conservative for wide characters. Never send
                // a megabyte-long single line to the font shaper.
                start = self.text.floor_char_boundary(start + columns);
                starts.push(start);
            }
            line = folds.get(&line).copied().unwrap_or(line) + 1;
        }
        Rows { starts }
    }
}

#[derive(Default)]
pub(super) struct Rows {
    starts: Vec<usize>,
}

impl Rows {
    fn starts<'a>(&'a self, doc: &'a Document) -> &'a [usize] {
        if self.starts.is_empty() {
            &doc.starts
        } else {
            &self.starts
        }
    }

    pub fn len(&self, doc: &Document) -> usize {
        self.starts(doc).len()
    }

    pub fn row_at(&self, doc: &Document, byte: usize) -> usize {
        self.starts(doc).partition_point(|&start| start <= byte) - 1
    }

    pub fn row(&self, doc: &Document, index: usize) -> (usize, Range<usize>) {
        let starts = self.starts(doc);
        let start = starts[index];
        let line = if self.starts.is_empty() {
            index
        } else {
            doc.line_at(start)
        };
        let end = doc
            .line_range(line)
            .end
            .min(starts.get(index + 1).copied().unwrap_or(usize::MAX));
        (line, start..end)
    }
}

type Tokens = [Option<(Range<usize>, Token)>; 2];

#[derive(PartialEq, Eq, Debug, Clone)]
pub(super) enum Token {
    Key,
    String,
    Number,
    Keyword,
}

/// Each pretty-printed line has at most one key and one scalar. Punctuation
/// stays in the default color. Offsets are relative to the complete line.
fn tokenize(line: &str) -> Tokens {
    let mut tokens = [None, None];
    let trimmed = line.trim_start().trim_end_matches(',');
    let mut start = line.len() - line.trim_start().len();
    let end = start + trimmed.len();
    if trimmed.starts_with('"') {
        let bytes = trimmed.as_bytes();
        let mut i = 1;
        while i < bytes.len() {
            match bytes[i] {
                b'\\' => i += 2,
                b'"' => {
                    if bytes.get(i + 1) == Some(&b':') {
                        tokens[0] = Some((start..start + i + 1, Token::Key));
                        start += i + 3;
                    }
                    break;
                }
                _ => i += 1,
            }
        }
    }
    let kind = match line.as_bytes().get(start) {
        Some(b'"') => Some(Token::String),
        Some(b'0'..=b'9' | b'-') => Some(Token::Number),
        Some(b't' | b'f' | b'n') => Some(Token::Keyword),
        _ => None,
    };
    if let Some(kind) = kind {
        tokens[1] = Some((start..end, kind));
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_skips_an_entire_nested_object_without_hiding_its_sibling() {
        let doc = Document::new("[\n  {\n    \"a\": [\n      \"}\"\n    ]\n  },\n  {}\n]".into());
        let end = doc.closing_line(1).unwrap();
        let rows = doc.rows(80, &Folds::from([(1, end)]));
        assert_eq!(rows.len(&doc), 4);
        let (line, bytes) = rows.row(&doc, 2);
        assert_eq!(line, 6);
        assert_eq!(&doc.text[bytes], "  {}");
        assert_eq!(rows.row_at(&doc, doc.text.find("{}").unwrap()), 2);
    }

    #[test]
    fn matching_from_either_side_skips_brackets_in_strings() {
        let doc = Document::new("[\n  {\n    \"a\": [\n      \"]\"\n    ]\n  },\n  {}\n]".into());
        let open = doc.text.find(": [").unwrap() + 2;
        let close = doc.text.find("    ]").unwrap() + 4;
        assert_eq!(doc.bracket_pair(open), Some([open, close]));
        assert_eq!(doc.bracket_pair(close + 1), Some([open, close]));
        assert_eq!(doc.bracket_pair(doc.text.find(']').unwrap()), None);
        let empty = doc.text.find("{}").unwrap();
        assert_eq!(doc.bracket_pair(empty), Some([empty, empty + 1]));
    }

    #[test]
    fn wrapping_preserves_utf8_and_the_source_offsets_used_for_copy_and_find() {
        let text = "é 🌍三 🟢⅓".repeat(4096);
        let doc = Document::new(format!("{text}\r\nnext\n"));
        let rows = doc.rows(17, &Folds::new());
        let mut copy = String::new();
        for row in 0..rows.len(&doc) {
            let (line, bytes) = rows.row(&doc, row);
            assert!(bytes.len() <= 17);
            assert_eq!(rows.row_at(&doc, bytes.start), row);
            if line == 0 {
                copy.push_str(&doc.text[bytes]);
            }
        }
        assert_eq!(copy, text);
        assert_eq!(rows.row(&doc, rows.len(&doc) - 1).0, 2);
    }

    #[test]
    fn an_escaped_quote_in_a_key_does_not_color_the_value_as_part_of_the_key() {
        let line = r#"  "foo\": bar": -1.50e+08,"#;
        let doc = Document::new(line.into());
        let styled: Vec<_> = doc.tokens(0).map(|(r, t)| (&line[r], t)).collect();
        assert_eq!(
            styled,
            [
                (r#""foo\": bar""#, Token::Key),
                ("-1.50e+08", Token::Number)
            ]
        );
    }
}
