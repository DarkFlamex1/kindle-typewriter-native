//! The Markdown that is shown while writing. The text itself is never changed
//! here, only read. No I/O, so it can be tested on any computer.

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Plain,
    Heading(u8),
    Bullet,
    Task(bool),
    Number,
    Quote,
    Rule,
    Fence,
    Code,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Block {
    pub kind: Kind,
    /// Bytes of space before the marker
    pub indent: usize,
    /// Where the content starts. The marker before it is drawn, not edited.
    pub start: usize,
}

impl Block {
    pub fn is_list(&self) -> bool {
        matches!(self.kind, Kind::Bullet | Kind::Task(_) | Kind::Number)
    }
}

pub fn is_fence(text: &str) -> bool {
    text.trim_start_matches(' ').starts_with("```")
}

/// What one line of the file is. `in_code` is true between two fences.
pub fn block(text: &str, in_code: bool) -> Block {
    let plain = |kind| Block { kind, indent: 0, start: 0 };
    if is_fence(text) {
        return plain(Kind::Fence);
    }
    if in_code {
        return plain(Kind::Code);
    }
    let b = text.as_bytes();
    let indent = b.iter().take_while(|&&c| c == b' ' || c == b'\t').count();
    let rest = &b[indent..];
    let marks = rest.trim_ascii_end();
    if marks.len() >= 3 && matches!(marks[0], b'-' | b'*' | b'_') && marks.iter().all(|&c| c == marks[0]) {
        return plain(Kind::Rule);
    }
    let found = |kind, len: usize| Block { kind, indent, start: indent + len };
    match rest {
        [b'-' | b'*' | b'+', b' ', b'[', c @ (b' ' | b'x' | b'X'), b']', b' ', ..] => return found(Kind::Task(*c != b' '), 6),
        [b'-' | b'*' | b'+', b' ', ..] => return found(Kind::Bullet, 2),
        [b'>', b' ', ..] => return found(Kind::Quote, 2),
        _ => {}
    }
    let digits = rest.iter().take_while(|c| c.is_ascii_digit()).count();
    if (1..=9).contains(&digits) && matches!(rest[digits..], [b'.' | b')', b' ', ..]) {
        return found(Kind::Number, digits + 2);
    }
    let level = rest.iter().take_while(|&&c| c == b'#').count();
    if indent == 0 && (1..=6).contains(&level) && rest.get(level) == Some(&b' ') {
        return found(Kind::Heading(level as u8), level + 1);
    }
    plain(Kind::Plain)
}

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const CODE: u8 = 4;
pub const STRIKE: u8 = 8;
/// Part of a marker such as `**`, hidden unless the cursor is on that line
pub const MARK: u8 = 16;

const MARKS: [(&str, u8); 7] = [
    ("`", CODE),
    ("***", BOLD | ITALIC),
    ("**", BOLD),
    ("__", BOLD),
    ("~~", STRIKE),
    ("*", ITALIC),
    ("_", ITALIC),
];

/// The style of every byte of `text`.
pub fn styles(text: &str) -> Vec<u8> {
    let mut out = vec![0; text.len()];
    span(text.as_bytes(), 0, text.len(), &mut out);
    out
}

fn span(b: &[u8], from: usize, to: usize, out: &mut [u8]) {
    let word = |i: usize| i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] >= 0x80);
    let mut i = from;
    'next: while i < to {
        if b[i] == b'\\' {
            i += 2;
            continue;
        }
        for (mark, style) in MARKS {
            let (m, n) = (mark.as_bytes(), mark.len());
            if !b[i..to].starts_with(m) {
                continue;
            }
            let inside = i + n;
            let opens = inside < to && !b[inside].is_ascii_whitespace() && b[inside] != m[0];
            // snake_case is not emphasis
            if opens && !(m[0] == b'_' && i > 0 && word(i - 1)) {
                let close = (inside + 1..(to + 1).saturating_sub(n)).find(|&j| {
                    b[j..].starts_with(m)
                        && !b[j - 1].is_ascii_whitespace()
                        && (style == CODE || b[j - 1] != b'\\')
                        && (n > 1 || (b[j - 1] != m[0] && b.get(j + 1) != Some(&m[0])))
                        && !(m[0] == b'_' && word(j + n))
                });
                if let Some(end) = close {
                    out[i..end + n].iter_mut().for_each(|s| *s |= style);
                    out[i..inside].iter_mut().for_each(|s| *s |= MARK);
                    out[end..end + n].iter_mut().for_each(|s| *s |= MARK);
                    if style != CODE {
                        span(b, inside, end, out);
                    }
                    i = end + n;
                    continue 'next;
                }
            }
            // A longer marker that isn't one must not be read as a shorter one.
            i += b[i..to].iter().take_while(|&&c| c == m[0]).count();
            continue 'next;
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(text: &str) -> (Kind, usize) {
        let b = block(text, false);
        (b.kind, b.start)
    }

    #[test]
    fn blocks() {
        assert_eq!(kind("hello"), (Kind::Plain, 0));
        assert_eq!(kind("# Title"), (Kind::Heading(1), 2));
        assert_eq!(kind("### Title"), (Kind::Heading(3), 4));
        assert_eq!(kind("#tag"), (Kind::Plain, 0));
        assert_eq!(kind("- item"), (Kind::Bullet, 2));
        assert_eq!(kind("-item"), (Kind::Plain, 0));
        assert_eq!(kind("  * item"), (Kind::Bullet, 4));
        assert_eq!(kind("- [ ] do"), (Kind::Task(false), 6));
        assert_eq!(kind("  - [X] did"), (Kind::Task(true), 8));
        assert_eq!(kind("- [ ]"), (Kind::Bullet, 2));
        assert_eq!(kind("12. twelve"), (Kind::Number, 4));
        assert_eq!(kind("1984 was"), (Kind::Plain, 0));
        assert_eq!(kind("> said"), (Kind::Quote, 2));
        assert_eq!(kind("---"), (Kind::Rule, 0));
        assert_eq!(kind("--"), (Kind::Plain, 0));
        assert_eq!(kind("```rust"), (Kind::Fence, 0));
        assert_eq!(block("# not a title", true).kind, Kind::Code);
    }

    /// Hidden markers removed, B/I/C/S for the style of each letter
    fn look(text: &str) -> String {
        text.bytes()
            .zip(styles(text))
            .filter(|(_, s)| s & MARK == 0)
            .map(|(c, s)| match s {
                0 => c as char,
                BOLD => 'B',
                ITALIC => 'I',
                CODE => 'C',
                STRIKE => 'S',
                _ => '#',
            })
            .collect()
    }

    #[test]
    fn inline_styles() {
        assert_eq!(look("a **bc** d"), "a BB d");
        assert_eq!(look("a *bc* d _e_"), "a II d I");
        assert_eq!(look("`a*b*`"), "CCCC");
        assert_eq!(look("~~no~~"), "SS");
        assert_eq!(look("***x***"), "#");
        assert_eq!(look("**a *b* c**"), "BB#BB");
    }

    #[test]
    fn not_styles() {
        for text in ["2 * 3 * 4", "snake_case_name", "**open", "a ** b", "\\*no\\*", "****", "*", "**", "_", "`"] {
            assert_eq!(look(text), text);
        }
    }
}
