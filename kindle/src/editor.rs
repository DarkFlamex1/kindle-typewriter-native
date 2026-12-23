//! One open note: how its text is laid out, and what is on screen.

use crate::canvas::{Ink, Item, Row, CARET_H, CHECK_SIZE};
use crate::doc::{Doc, Pos};
use crate::font::{glyph, width, Face};
use crate::markdown::{self, Kind, BOLD, CODE, ITALIC, MARK, STRIKE};

pub const MARGIN: i32 = 84;
/// Height and baseline of a line of text
const LINE: (i32, i32) = (62, 44);

/// A character that can be seen or that the cursor can stop at
struct Letter {
    at: usize,
    x: i32,
    c: char,
    face: Face,
    advance: i32,
    strike: bool,
}

/// One line on screen, part of one line of the file
struct Line {
    start: usize,
    end: usize,
    h: i32,
    base: i32,
    left: i32,
    letters: Vec<Letter>,
    marker: Vec<Item>,
}

impl Line {
    fn end_x(&self) -> i32 {
        self.letters.last().map_or(self.left, |l| l.x + l.advance)
    }

    fn x_of(&self, at: usize) -> i32 {
        self.letters.iter().find(|l| l.at >= at).map_or(self.end_x(), |l| l.x)
    }

    /// The place between letters nearest to `x`.
    fn at_x(&self, x: i32, last: bool) -> usize {
        match self.letters.iter().find(|l| x < l.x + l.advance / 2) {
            Some(l) => l.at,
            None if last => self.end,
            // The end of this line is the start of the next one.
            None => self.letters.last().map_or(self.end, |l| l.at),
        }
    }

    fn row(&self, y: i32) -> Row {
        let mut row = Row::new(y, self.h, self.base);
        row.items.clone_from(&self.marker);
        for l in self.letters.iter().filter(|l| l.c != ' ' && l.c != '\t' && l.c != '\r') {
            row.items.push(Item { x: l.x, ink: Ink::Glyph(l.face, l.c) });
        }
        for l in self.letters.iter().filter(|l| l.strike) {
            row.bar(l.x, l.advance, 3, 13);
        }
        row
    }
}

/// Lays out line `p` of the file. With `open`, its Markdown marks are shown.
fn lines(doc: &Doc, p: usize, open: bool, right: i32) -> Vec<Line> {
    let text = doc.text(p);
    let block = doc.block(p);
    let (h, base) = match block.kind {
        Kind::Heading(1) => (104, 74),
        Kind::Heading(2) => (88, 63),
        Kind::Heading(3) => (74, 53),
        _ => LINE,
    };
    let depth: i32 = text[..block.indent].chars().map(|c| if c == '\t' { 4 } else { 1 }).sum();
    let edge = MARGIN + if block.is_list() { (depth * 22).min(400) } else { 0 };
    let left = edge + match block.kind {
        Kind::Bullet => 40,
        Kind::Task(_) => CHECK_SIZE + 20,
        Kind::Number => (width(Face::Body, text[block.indent..block.start].trim_end()) + 14).max(54),
        Kind::Quote => 36,
        _ => 0,
    };
    let line = |start| Line { start, end: text.len(), h, base, left, letters: Vec::new(), marker: Vec::new() };
    if block.kind == Kind::Rule && !open {
        let mut rule = line(0);
        rule.marker.push(Item { x: MARGIN, ink: Ink::Bar(right - MARGIN, 3, 14) });
        return vec![rule];
    }

    let styles = match block.kind {
        Kind::Fence | Kind::Code => vec![CODE; text.len()],
        Kind::Rule => vec![0; text.len()],
        // Parsed without the marker, so the * of a list can't start a style.
        _ => {
            let mut styles = vec![0; block.start];
            styles.extend(markdown::styles(&text[block.start..]));
            styles
        }
    };
    let mut out = vec![line(block.start)];
    let mut x = left;
    // Where the current word starts, as an index into the line's letters
    let mut word = 0;
    for (i, c) in text[block.start..].char_indices() {
        let at = block.start + i;
        let style = styles[at];
        if style & MARK != 0 && !open {
            continue;
        }
        let face = match block.kind {
            Kind::Heading(1) => Face::H1,
            Kind::Heading(2) => Face::H2,
            Kind::Heading(3) => Face::H3,
            _ if style & CODE != 0 => Face::Mono,
            _ => match (style & BOLD != 0 || matches!(block.kind, Kind::Heading(_)), style & ITALIC != 0) {
                (false, false) => Face::Body,
                (true, false) => Face::Bold,
                (false, true) => Face::Italic,
                (true, true) => Face::BoldItalic,
            },
        };
        let advance = match c {
            '\t' => 4 * glyph(face, ' ').advance,
            '\r' => 0,
            _ => glyph(face, c).advance,
        };
        // A space past the edge hangs there instead of starting a line.
        if c != ' ' && x + advance > right {
            let full = out.last_mut().unwrap();
            let moved = full.letters.split_off(if word > 0 { word } else { full.letters.len() });
            let start = moved.first().map_or(at, |l| l.at);
            full.end = start;
            let shift = moved.first().map_or(x, |l| l.x) - left;
            let mut next = line(start);
            next.letters.extend(moved.into_iter().map(|l| Letter { x: l.x - shift, ..l }));
            out.push(next);
            x -= shift;
            word = 0;
        }
        let letters = &mut out.last_mut().unwrap().letters;
        letters.push(Letter { at, x, c, face, advance, strike: style & STRIKE != 0 });
        x += advance;
        if c == ' ' {
            word = letters.len();
        }
    }

    let marker = &mut out[0].marker;
    match block.kind {
        Kind::Bullet => marker.push(Item { x: edge + 8, ink: Ink::Glyph(Face::Body, '•') }),
        Kind::Task(done) => marker.push(Item { x: edge, ink: Ink::Check(done) }),
        Kind::Number => {
            let mut row = Row::new(0, 0, 0);
            row.text(edge, Face::Body, text[block.indent..block.start].trim_end());
            marker.extend(row.items);
        }
        _ => {}
    }
    if block.kind == Kind::Quote {
        for line in &mut out {
            line.marker.push(Item { x: MARGIN, ink: Ink::Bar(5, LINE.0, LINE.1) });
        }
    }
    out
}

struct Placed {
    p: usize,
    y: i32,
    last: bool,
    line: Line,
}

pub struct Editor {
    pub doc: Doc,
    /// First line on screen: which line of the file, and which part of it
    top: Pos,
    /// Where up and down try to stay
    goal: Option<i32>,
    right: i32,
    from_y: i32,
    to_y: i32,
    /// Space for a title above the first line. It scrolls away with the text.
    title_h: i32,
    /// False while the title is edited instead
    pub active: bool,
}

impl Editor {
    /// The text goes between `from_y` and `to_y`.
    pub fn new(text: &str, screen_width: i32, from_y: i32, to_y: i32, title_h: i32) -> Editor {
        let right = screen_width - MARGIN;
        let mut e =
            Editor { doc: Doc::new(text), top: (0, 0), goal: None, right, from_y, to_y, title_h, active: true };
        // Open at the end, with most of the page showing what came before.
        if e.follow() {
            let end = (e.doc.cursor().0, e.cursor_line().1);
            e.top = e.back(end, (to_y - from_y) * 2 / 3);
        }
        e
    }

    fn lines(&self, p: usize) -> Vec<Line> {
        lines(&self.doc, p, self.active && p == self.doc.cursor().0, self.right)
    }

    pub fn title_shown(&self) -> bool {
        self.top == (0, 0)
    }

    /// Scrolls to the start. Returns whether that moved anything.
    pub fn show_title(&mut self) -> bool {
        std::mem::replace(&mut self.top, (0, 0)) != (0, 0)
    }

    pub fn on_first_line(&self) -> bool {
        self.doc.cursor().0 == 0 && self.cursor_line().1 == 0
    }

    fn text_y(&self) -> i32 {
        self.from_y + if self.title_shown() { self.title_h } else { 0 }
    }

    fn placed(&self) -> Vec<Placed> {
        let mut out = Vec::new();
        let mut y = self.text_y();
        for p in self.top.0..self.doc.len() {
            let lines = self.lines(p);
            let count = lines.len();
            // The first line can be gone after an edit above it.
            let skip = if p == self.top.0 { self.top.1.min(count - 1) } else { 0 };
            for (i, line) in lines.into_iter().enumerate().skip(skip) {
                if y + line.h > self.to_y {
                    return out;
                }
                let h = line.h;
                out.push(Placed { p, y, last: i + 1 == count, line });
                y += h;
            }
        }
        out
    }

    /// Rows that fill the whole height, except for the title.
    pub fn rows(&self) -> Vec<Row> {
        let placed = self.placed();
        let mut rows: Vec<Row> = placed.iter().map(|l| l.line.row(l.y)).collect();
        let end = placed.last().map_or(self.text_y(), |l| l.y + l.line.h);
        rows.push(Row::new(end, self.to_y - end, 0));
        rows
    }

    fn holds(placed: &Placed, (p, at): Pos) -> bool {
        placed.p == p && placed.line.start <= at && (at < placed.line.end || placed.last)
    }

    /// Where to draw the caret, if that is on screen.
    pub fn caret(&self) -> Option<(i32, i32)> {
        let cursor = self.doc.cursor();
        let placed = self.placed();
        let l = placed.iter().find(|l| Self::holds(l, cursor))?;
        // Spaces typed past the edge don't move it off the screen.
        let x = l.line.x_of(cursor.1).min(self.right);
        Some((x, l.y + l.line.h - CARET_H - 1))
    }

    fn cursor_line(&self) -> (Vec<Line>, usize) {
        let (p, at) = self.doc.cursor();
        let lines = self.lines(p);
        let i = lines.iter().rposition(|l| l.start <= at).unwrap_or(0);
        (lines, i)
    }

    /// Turns the page if the cursor isn't on it. Returns whether it did.
    /// Scrolling line by line would redraw the whole screen on every line.
    pub fn follow(&mut self) -> bool {
        let cursor = self.doc.cursor();
        if self.placed().iter().any(|l| Self::holds(l, cursor)) {
            return false;
        }
        let at = (cursor.0, self.cursor_line().1);
        // Keep some of the text that was just written or read in view.
        let height = self.to_y - self.from_y;
        let above = if at < self.top { height * 2 / 3 } else { height / 3 };
        self.top = self.back(at, above);
        true
    }

    /// The line that is at most `height` above `from`.
    fn back(&self, from: Pos, height: i32) -> Pos {
        let (mut top, mut left) = (from, height);
        for p in (0..=from.0).rev() {
            let lines = self.lines(p);
            let end = if p == from.0 { from.1.min(lines.len()) } else { lines.len() };
            for i in (0..end).rev() {
                left -= lines[i].h + if (p, i) == (0, 0) { self.title_h } else { 0 };
                if left < 0 {
                    return top;
                }
                top = (p, i);
            }
        }
        top
    }

    /// Shows the next or previous page without moving the cursor. One line
    /// stays on screen. Returns false at the end of the text.
    pub fn scroll(&mut self, forward: bool) -> bool {
        let placed = self.placed();
        let old = self.top;
        if forward {
            let Some(last) = placed.last() else { return false };
            if last.p + 1 == self.doc.len() && last.last {
                return false;
            }
            let part = self.lines(last.p).iter().position(|l| l.start == last.line.start).unwrap_or(0);
            if (last.p, part) == old {
                return false;
            }
            self.top = (last.p, part);
        } else {
            let first = placed.first().map_or(0, |l| l.line.h);
            self.top = self.back(old, self.to_y - self.from_y - first);
        }
        self.top != old
    }

    /// Like `scroll`, and takes the cursor along.
    pub fn page(&mut self, forward: bool) -> bool {
        self.goal = None;
        if self.scroll(forward) {
            let (p, part) = self.top;
            let start = self.lines(p).get(part).map_or(0, |l| l.start);
            self.doc.set_cursor((p, start));
            // Opening that line's marks can move it.
            self.follow();
            return true;
        }
        self.doc.set_cursor(if forward { (usize::MAX, usize::MAX) } else { (0, 0) });
        self.follow()
    }

    /// Edits and sideways moves set a new column for up and down.
    pub fn forget_column(&mut self) {
        self.goal = None;
    }

    pub fn vertical(&mut self, down: bool) {
        let (lines, i) = self.cursor_line();
        let (p, at) = self.doc.cursor();
        let x = self.goal.unwrap_or_else(|| lines[i].x_of(at));
        let within = if down { i + 1 < lines.len() } else { i > 0 };
        let (p, lines, i) = if within {
            (p, lines, if down { i + 1 } else { i - 1 })
        } else {
            let next = if down { p + 1 } else { p.wrapping_sub(1) };
            if next >= self.doc.len() {
                self.doc.set_cursor((p, if down { usize::MAX } else { 0 }));
                return;
            }
            // As it will look with the cursor on it
            let lines = lines_open(&self.doc, next, self.right);
            let i = if down { 0 } else { lines.len() - 1 };
            (next, lines, i)
        };
        self.doc.set_cursor((p, lines[i].at_x(x, i + 1 == lines.len())));
        self.goal = Some(x);
    }

    pub fn line_edge(&mut self, end: bool) {
        let (lines, i) = self.cursor_line();
        let at = if end { lines[i].at_x(i32::MAX, i + 1 == lines.len()) } else { lines[i].start };
        self.doc.set_cursor((self.doc.cursor().0, at));
    }

    /// Checks off a task, or puts the cursor there.
    pub fn tap(&mut self, x: i32, y: i32) {
        self.goal = None;
        let placed = self.placed();
        let Some(l) = placed.iter().rfind(|l| l.y <= y) else { return };
        let below = y >= l.y + l.line.h;
        // The box is small, so everything left of the text counts as it.
        if !below && x < l.line.left && matches!(self.doc.block(l.p).kind, Kind::Task(_)) {
            self.doc.toggle_task(l.p);
            return;
        }
        let at = if below { l.line.end } else { l.line.at_x(x, l.last) };
        self.doc.set_cursor((l.p, at));
    }
}

fn lines_open(doc: &Doc, p: usize, right: i32) -> Vec<Line> {
    lines(doc, p, true, right)
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: i32 = 700;

    fn editor(text: &str) -> Editor {
        Editor::new(text, W, 100, 720, 0)
    }

    fn shown(e: &Editor) -> Vec<String> {
        e.placed().iter().map(|l| l.line.letters.iter().map(|x| x.c).collect::<String>().trim_end().to_string()).collect()
    }

    #[test]
    fn wraps_whole_words_inside_the_margins() {
        let e = editor(&"several words of text ".repeat(6));
        let placed = e.placed();
        assert!(placed.len() > 2);
        for l in &placed {
            assert!(l.line.letters.iter().filter(|x| x.c != ' ').all(|x| x.x + x.advance <= W - MARGIN));
            assert_eq!(l.line.letters[0].x, MARGIN);
        }
        assert_eq!(shown(&e).join(" "), "several words of text ".repeat(6).trim_end());
        for pair in placed.windows(2) {
            assert_eq!(pair[0].line.end, pair[1].line.start);
        }
    }

    #[test]
    fn splits_words_longer_than_a_line() {
        let e = editor(&"x".repeat(100));
        assert!(shown(&e).len() > 2);
        assert_eq!(shown(&e).concat().len(), 100);
    }

    #[test]
    fn marks_show_only_on_the_cursor_line() {
        let mut e = editor("a **bold** word\n# Title\n---\nend");
        assert_eq!(shown(&e), ["a bold word", "Title", "", "end"]);
        e.doc.set_cursor((0, 0));
        assert_eq!(shown(&e)[0], "a **bold** word");
        e.doc.set_cursor((2, 0));
        assert_eq!(shown(&e)[2], "---");
    }

    #[test]
    fn rows_cover_the_page_without_gaps() {
        for text in ["", "# a\n- b\n\nc", &"line\n".repeat(50)] {
            let mut y = 100;
            for row in editor(text).rows() {
                assert_eq!(row.y, y);
                y += row.h;
            }
            assert_eq!(y, 720);
        }
    }

    #[test]
    fn typing_turns_the_page_and_deleting_turns_it_back() {
        let mut e = editor("1\n2\n3\n4\n5\n6\n7\n8\n9\n10");
        assert_eq!(shown(&e).len(), 10);
        e.doc.insert('\n');
        assert!(e.follow());
        assert_eq!(shown(&e), ["8", "9", "10", ""]);
        assert!(!e.follow());
        for _ in 0..8 {
            e.doc.backspace();
        }
        assert!(e.follow());
        assert_eq!(shown(&e).last().unwrap(), "7");
        assert!(shown(&e).len() > 5);
    }

    #[test]
    fn scrolling_leaves_the_cursor_and_loses_no_line() {
        let text: Vec<String> = (0..60).map(|i| format!("n{i}")).collect();
        let mut e = editor(&text.join("\n"));
        let cursor = e.doc.cursor();
        while e.scroll(false) {}
        let mut seen = shown(&e);
        assert_eq!(seen[0], "n0");
        assert!(e.caret().is_none());
        while e.scroll(true) {
            let page = shown(&e);
            assert_eq!(seen.last(), page.first());
            seen.extend_from_slice(&page[1..]);
        }
        assert_eq!(seen, text);
        assert_eq!(e.doc.cursor(), cursor);
        assert!(e.caret().is_some());
    }

    #[test]
    fn the_title_scrolls_with_the_text() {
        let text: Vec<String> = (0..40).map(|i| format!("n{i}")).collect();
        let mut e = Editor::new(&text.join("\n"), W, 100, 720, 120);
        assert!(!e.title_shown());
        assert_eq!(e.rows()[0].y, 100);
        while e.scroll(false) {}
        assert!(e.title_shown());
        assert_eq!(e.rows()[0].y, 220);
        let mut seen = shown(&e);
        while e.scroll(true) {
            let page = shown(&e);
            assert_eq!(seen.last(), page.first());
            seen.extend_from_slice(&page[1..]);
        }
        assert_eq!(seen, text);
    }

    #[test]
    fn taps_check_tasks_and_place_the_cursor() {
        let mut e = editor("- [ ] one\ntwo");
        e.tap(MARGIN + 10, 110);
        assert_eq!(e.doc.to_text(), "- [x] one\ntwo");
        assert_eq!(e.doc.cursor(), (1, 3));
        e.tap(W - 10, 110);
        assert_eq!(e.doc.cursor(), (0, 9));
        e.tap(0, 170);
        assert_eq!(e.doc.cursor(), (1, 0));
        e.tap(300, 700);
        assert_eq!(e.doc.cursor(), (1, 3));
    }

    #[test]
    fn up_and_down_keep_the_column() {
        let mut e = editor("a long line\nb\nanother line");
        e.vertical(false);
        assert_eq!(e.doc.cursor(), (1, 1));
        e.vertical(false);
        assert_eq!(e.doc.cursor(), (0, 11));
        e.vertical(false);
        assert_eq!(e.doc.cursor(), (0, 0));
    }

    #[test]
    fn moves_through_wrapped_lines() {
        let mut e = editor(&"several words of text ".repeat(4));
        e.doc.set_cursor((0, 0));
        let mut seen = 0;
        for _ in 0..10 {
            let at = e.doc.cursor().1;
            e.line_edge(true);
            assert!(e.doc.cursor().1 >= at);
            e.line_edge(false);
            assert_eq!(e.doc.cursor().1, at, "home and end stay on the same line");
            e.vertical(true);
            if e.doc.cursor().1 == e.doc.text(0).len() {
                break;
            }
            seen += 1;
        }
        assert!(seen > 1);
    }

    #[test]
    fn page_keys_reach_both_ends() {
        let mut e = editor(&"line\n".repeat(60));
        for _ in 0..12 {
            e.page(false);
        }
        assert_eq!(e.doc.cursor(), (0, 0));
        for _ in 0..12 {
            e.page(true);
            assert!(e.caret().is_some());
        }
        assert_eq!(e.doc.cursor(), (60, 0));
    }
}
