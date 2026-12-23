//! The text and the edits to it. No I/O and no layout here, so it can be
//! tested on any computer.

use crate::markdown::{block, is_fence, Block, Kind};

/// One line of the file. On screen it can wrap over several.
struct Para {
    text: String,
    words: usize,
}

/// A place in the text: which line of the file, and the byte in it.
pub type Pos = (usize, usize);

pub struct Doc {
    paras: Vec<Para>,
    cursor: Pos,
    words: usize,
    /// Goes up with every edit
    pub edits: u64,
    /// The file came with these, so it is saved with them.
    crlf: bool,
    bom: bool,
}

fn count_words(text: &str) -> usize {
    text[block(text, false).start..].split_whitespace().filter(|w| w.contains(char::is_alphanumeric)).count()
}

impl Doc {
    pub fn new(text: &str) -> Doc {
        let bom = text.starts_with('\u{FEFF}');
        let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
        let breaks = text.matches('\n').count();
        let crlf = breaks > 0 && text.matches("\r\n").count() == breaks;
        let paras: Vec<Para> = text
            .split(if crlf { "\r\n" } else { "\n" })
            .map(|t| Para { text: t.to_string(), words: count_words(t) })
            .collect();
        let words = paras.iter().map(|p| p.words).sum();
        let mut doc = Doc { cursor: (paras.len() - 1, 0), paras, words, edits: 0, crlf, bom };
        doc.set_cursor((doc.cursor.0, usize::MAX));
        doc
    }

    /// The file's contents. Without edits, exactly what it was made from.
    pub fn to_text(&self) -> String {
        let mut out = String::with_capacity(self.paras.iter().map(|p| p.text.len() + 2).sum());
        if self.bom {
            out.push('\u{FEFF}');
        }
        for (i, p) in self.paras.iter().enumerate() {
            if i > 0 {
                out.push_str(if self.crlf { "\r\n" } else { "\n" });
            }
            out.push_str(&p.text);
        }
        out
    }

    pub fn len(&self) -> usize {
        self.paras.len()
    }

    pub fn text(&self, p: usize) -> &str {
        &self.paras[p].text
    }

    pub fn words(&self) -> usize {
        self.words
    }

    pub fn cursor(&self) -> Pos {
        self.cursor
    }

    /// Whether line `p` comes after an opening fence.
    pub fn in_code(&self, p: usize) -> bool {
        self.paras[..p].iter().filter(|p| is_fence(&p.text)).count() % 2 == 1
    }

    pub fn block(&self, p: usize) -> Block {
        block(self.text(p), self.in_code(p))
    }

    /// Moves to the nearest place where text can be typed.
    pub fn set_cursor(&mut self, (p, at): Pos) {
        let p = p.min(self.paras.len() - 1);
        let text = self.text(p);
        let mut at = at.clamp(self.block(p).start, text.len());
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        self.cursor = (p, at);
    }

    fn edited(&mut self, p: usize) {
        let words = count_words(&self.paras[p].text);
        self.words = self.words + words - self.paras[p].words;
        self.paras[p].words = words;
        self.edits += 1;
    }

    fn add_para(&mut self, p: usize, text: String) {
        self.paras.insert(p, Para { text, words: 0 });
        self.edited(p);
    }

    fn remove_para(&mut self, p: usize) -> String {
        let para = self.paras.remove(p);
        self.words -= para.words;
        para.text
    }

    pub fn insert(&mut self, c: char) {
        if c == '\n' {
            return self.new_line();
        }
        let (p, at) = self.cursor;
        self.paras[p].text.insert(at, c);
        self.edited(p);
        self.set_cursor((p, at + c.len_utf8()));
    }

    /// Lists and quotes continue on the next line, and end at an empty one.
    fn new_line(&mut self) {
        let (p, at) = self.cursor;
        let block = self.block(p);
        let text = &self.paras[p].text;
        let continues = block.is_list() || block.kind == Kind::Quote;
        if continues && text[block.start..].trim().is_empty() {
            self.paras[p].text.clear();
            self.edited(p);
            return self.set_cursor((p, 0));
        }
        if at == block.start && matches!(block.kind, Kind::Heading(_)) {
            // Push the heading down whole.
            self.add_para(p, String::new());
            return self.set_cursor((p + 1, at));
        }
        let marker = &text[..block.start];
        let marker = match block.kind {
            Kind::Bullet | Kind::Quote => marker.to_string(),
            Kind::Task(_) => format!("{}[ ] ", &marker[..block.indent + 2]),
            Kind::Number => {
                let end = block.start - 2;
                let n: u32 = marker[block.indent..end].parse().unwrap_or(0);
                format!("{}{}{}", &marker[..block.indent], n + 1, &marker[end..])
            }
            _ => String::new(),
        };
        let start = marker.len();
        let rest = self.paras[p].text.split_off(at);
        self.edited(p);
        self.add_para(p + 1, marker + &rest);
        self.set_cursor((p + 1, start));
    }

    fn join_next(&mut self, p: usize) {
        let start = self.block(p + 1).start;
        let next = self.remove_para(p + 1);
        self.paras[p].text.push_str(&next[start..]);
        self.edited(p);
    }

    pub fn backspace(&mut self) {
        let (p, at) = self.cursor;
        let start = self.block(p).start;
        if at <= start && start > 0 {
            // The marker is one thing on screen, so it goes in one step.
            self.paras[p].text.drain(..start);
            self.edited(p);
            self.set_cursor((p, 0));
        } else if at > 0 {
            let from = self.before(at);
            self.paras[p].text.drain(from..at);
            self.edited(p);
            self.set_cursor((p, from));
        } else if p > 0 {
            let end = self.text(p - 1).len();
            self.join_next(p - 1);
            self.set_cursor((p - 1, end));
        }
    }

    pub fn delete(&mut self) {
        let (p, at) = self.cursor;
        if let Some(c) = self.text(p)[at..].chars().next() {
            self.paras[p].text.drain(at..at + c.len_utf8());
            self.edited(p);
        } else if p + 1 < self.paras.len() {
            self.join_next(p);
        }
        self.set_cursor((p, at));
    }

    pub fn delete_word(&mut self) {
        let (p, at) = self.cursor;
        let from = self.word_before();
        if from == at {
            return self.backspace();
        }
        self.paras[p].text.drain(from..at);
        self.edited(p);
        self.set_cursor((p, from));
    }

    fn before(&self, at: usize) -> usize {
        self.text(self.cursor.0)[..at].char_indices().next_back().map_or(0, |(i, _)| i)
    }

    fn word_before(&self) -> usize {
        let (p, at) = self.cursor;
        let start = self.block(p).start.min(at);
        let word = self.text(p)[start..at].trim_end();
        start + word.rfind(char::is_whitespace).map_or(0, |i| i + word[i..].chars().next().unwrap().len_utf8())
    }

    pub fn left(&mut self, by_word: bool) {
        let (p, at) = self.cursor;
        if at > self.block(p).start {
            let to = if by_word { self.word_before() } else { self.before(at) };
            self.set_cursor((p, to));
        } else if p > 0 {
            self.set_cursor((p - 1, usize::MAX));
        }
    }

    pub fn right(&mut self, by_word: bool) {
        let (p, at) = self.cursor;
        let rest = &self.text(p)[at..];
        if rest.is_empty() {
            if p + 1 < self.paras.len() {
                self.set_cursor((p + 1, 0));
            }
        } else if by_word {
            let word = rest.len() - rest.trim_start().len();
            let len = rest[word..].find(char::is_whitespace).map_or(rest.len(), |i| word + i);
            self.set_cursor((p, at + len));
        } else {
            self.set_cursor((p, at + rest.chars().next().unwrap().len_utf8()));
        }
    }

    /// Check a task off, or back on. False if line `p` isn't a task.
    pub fn toggle_task(&mut self, p: usize) -> bool {
        let block = self.block(p);
        let Kind::Task(done) = block.kind else { return false };
        let at = block.start - 3;
        self.paras[p].text.replace_range(at..at + 1, if done { " " } else { "x" });
        self.edited(p);
        true
    }

    pub fn tab(&mut self) {
        let (p, at) = self.cursor;
        let block = self.block(p);
        if !block.is_list() {
            return (0..4).for_each(|_| self.insert(' '));
        }
        let by = if block.kind == Kind::Number { 3 } else { 2 };
        self.paras[p].text.insert_str(0, &" ".repeat(by));
        self.edited(p);
        self.set_cursor((p, at + by));
    }

    pub fn untab(&mut self) {
        let (p, at) = self.cursor;
        let block = self.block(p);
        let most = if block.kind == Kind::Number { 3 } else { 2 };
        let by = if self.text(p).starts_with('\t') {
            1
        } else {
            self.text(p).bytes().take_while(|&c| c == b' ').count().min(most)
        };
        if block.is_list() && by > 0 {
            self.paras[p].text.drain(..by);
            self.edited(p);
            self.set_cursor((p, at - by));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(s: &str) -> Doc {
        let mut d = Doc::new("");
        s.chars().for_each(|c| d.insert(c));
        d
    }

    #[test]
    fn files_come_back_unchanged() {
        for text in ["", "a", "a\n", "\n\n", "a\r\nb\r\n", "a\r\nb\n", "\u{FEFF}# é\n", "  - x  \n\t漢字"] {
            assert_eq!(Doc::new(text).to_text(), text);
        }
        let mut d = Doc::new("a\r\nb");
        d.insert('\n');
        assert_eq!(d.to_text(), "a\r\nb\r\n");
    }

    #[test]
    fn lists_continue_and_end() {
        assert_eq!(typed("- one\ntwo\n\nend").to_text(), "- one\n- two\nend");
        assert_eq!(typed("- [ ] one\ntwo").to_text(), "- [ ] one\n- [ ] two");
        assert_eq!(typed("9. nine\nten").to_text(), "9. nine\n10. ten");
        assert_eq!(typed("> a\nb\n\nc").to_text(), "> a\n> b\nc");
        assert_eq!(typed("```\n- a\nb").to_text(), "```\n- a\nb");
    }

    #[test]
    fn a_done_task_continues_as_an_open_one() {
        let mut d = typed("- [x] one");
        d.insert('\n');
        assert_eq!(d.to_text(), "- [x] one\n- [ ] ");
    }

    #[test]
    fn enter_splits_a_line() {
        let mut d = Doc::new("# Title");
        d.set_cursor((0, 0));
        d.insert('\n');
        assert_eq!((d.to_text().as_str(), d.cursor()), ("\n# Title", (1, 2)));
        let mut d = Doc::new("- ab");
        d.left(false);
        d.insert('\n');
        assert_eq!((d.to_text().as_str(), d.cursor()), ("- a\n- b", (1, 2)));
    }

    #[test]
    fn backspace_takes_a_marker_whole_then_joins() {
        let mut d = Doc::new("one\n- [ ] two");
        d.set_cursor((1, 0));
        assert_eq!(d.cursor(), (1, 6));
        d.backspace();
        assert_eq!(d.to_text(), "one\ntwo");
        d.backspace();
        assert_eq!((d.to_text().as_str(), d.cursor()), ("onetwo", (0, 3)));
    }

    #[test]
    fn deletes_words_and_forward() {
        let mut d = typed("- one twö  ");
        d.delete_word();
        assert_eq!(d.to_text(), "- one ");
        d.delete_word();
        assert_eq!(d.to_text(), "- ");
        d.delete_word();
        d.delete_word();
        assert_eq!(d.to_text(), "");
        let mut d = Doc::new("é\n- b");
        d.set_cursor((0, 0));
        d.delete();
        d.delete();
        assert_eq!(d.to_text(), "b");
    }

    #[test]
    fn counts_words() {
        let mut d = typed("# My title\n- [ ] do it — now\n");
        assert_eq!(d.words(), 5);
        d.backspace();
        d.backspace();
        d.delete_word();
        assert_eq!(d.words(), 4);
        assert_eq!(Doc::new(&d.to_text()).words(), 4);
    }

    #[test]
    fn toggles_only_tasks() {
        let mut d = Doc::new("a\n  - [ ] b");
        assert!(!d.toggle_task(0));
        assert!(d.toggle_task(1));
        assert_eq!(d.to_text(), "a\n  - [x] b");
        assert!(d.toggle_task(1));
        assert_eq!(d.to_text(), "a\n  - [ ] b");
    }

    #[test]
    fn moves_over_words_lines_and_markers() {
        let mut d = Doc::new("one two\n- three");
        d.left(true);
        assert_eq!(d.cursor(), (1, 2));
        d.left(false);
        assert_eq!(d.cursor(), (0, 7));
        d.left(true);
        assert_eq!(d.cursor(), (0, 4));
        d.right(true);
        d.right(false);
        assert_eq!(d.cursor(), (1, 2));
    }

    #[test]
    fn tab_moves_a_list_item() {
        let mut d = typed("- a");
        d.tab();
        assert_eq!((d.to_text().as_str(), d.cursor()), ("  - a", (0, 5)));
        d.untab();
        d.untab();
        assert_eq!((d.to_text().as_str(), d.cursor()), ("- a", (0, 3)));
    }

    /// Random edits must never panic or lose count.
    #[test]
    fn survives_random_edits() {
        let mut seed = 7u32;
        let mut d = Doc::new("");
        for _ in 0..30_000 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            match seed % 24 {
                0 => d.backspace(),
                1 => d.delete(),
                2 => d.delete_word(),
                3 => d.left(seed & 32 != 0),
                4 => d.right(seed & 32 != 0),
                5 => d.tab(),
                6 => d.untab(),
                7 => drop(d.toggle_task(d.cursor().0)),
                8 => d.set_cursor((seed as usize >> 8 & 15, seed as usize >> 12 & 15)),
                n => d.insert(['-', ' ', '[', ']', 'x', '#', '1', '.', '`', '*', '>', '\n', 'é', '—', 'a'][n as usize % 15]),
            }
            let (p, at) = d.cursor();
            assert!(at >= d.block(p).start && d.text(p).is_char_boundary(at));
        }
        let again = Doc::new(&d.to_text());
        assert_eq!((again.to_text(), again.words()), (d.to_text(), d.words()));
    }
}
