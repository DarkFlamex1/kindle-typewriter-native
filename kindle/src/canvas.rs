//! Draws the page as rows of items, and tells the panel only what changed.

use crate::font::{self, Face};
use crate::screen::{Rect, Screen, GC16};
use std::io;

#[derive(Clone, PartialEq, Debug)]
pub enum Ink {
    Glyph(Face, char),
    /// Width, height, and how far its top is above the baseline
    Bar(i32, i32, i32),
    /// A checkbox, checked or not
    Check(bool),
    /// The × that closes, centered on this height above the baseline
    Cross(i32),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub x: i32,
    pub ink: Ink,
}

/// A strip across the screen. The rows of a page cover all of it, in order.
#[derive(Clone, PartialEq, Debug)]
pub struct Row {
    pub y: i32,
    pub h: i32,
    /// From the top of the row
    pub base: i32,
    pub items: Vec<Item>,
}

impl Row {
    pub fn new(y: i32, h: i32, base: i32) -> Row {
        Row { y, h, base, items: Vec::new() }
    }

    /// Returns where the text ends.
    pub fn text(&mut self, mut x: i32, face: Face, text: &str) -> i32 {
        for c in text.chars() {
            self.items.push(Item { x, ink: Ink::Glyph(face, c) });
            x += font::glyph(face, c).advance;
        }
        x
    }

    pub fn bar(&mut self, x: i32, w: i32, h: i32, up: i32) {
        self.items.push(Item { x, ink: Ink::Bar(w, h, up) });
    }
}

pub const CHECK_SIZE: i32 = 34;
pub const CROSS_SIZE: i32 = 46;
pub const CARET_W: i32 = 22;
pub const CARET_H: i32 = 4;
/// Beyond this, one update of everything is cheaper than one for each row.
const MOST_UPDATES: usize = 6;

pub struct Canvas {
    pub screen: Screen,
    pub waveform: u32,
    /// What is on the screen, without the caret. Reading the real one is slow.
    page: Vec<u8>,
    rows: Vec<Row>,
    caret: Option<(i32, i32)>,
}

fn rect(left: i32, top: i32, width: i32, height: i32) -> Rect {
    Rect { top: top as u32, left: left as u32, width: width as u32, height: height as u32 }
}

fn union(a: Rect, b: Rect) -> Rect {
    let (left, top) = (a.left.min(b.left), a.top.min(b.top));
    let right = (a.left + a.width).max(b.left + b.width);
    let bottom = (a.top + a.height).max(b.top + b.height);
    Rect { top, left, width: right - left, height: bottom - top }
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.left < b.left + b.width && b.left < a.left + a.width && a.top < b.top + b.height && b.top < a.top + a.height
}

impl Canvas {
    pub fn new(screen: Screen, waveform: u32) -> Canvas {
        let page = vec![255; screen.width * screen.height];
        Canvas { screen, waveform, page, rows: Vec::new(), caret: None }
    }

    /// Draws a row over what was there, cut off at its edges.
    fn draw(&mut self, row: &Row) {
        let width = self.screen.width as i32;
        let (top, end) = (row.y.max(0), (row.y + row.h).min(self.screen.height as i32));
        self.page[(top * width) as usize..(end * width) as usize].fill(255);
        let page = &mut self.page;
        let mut dot = |x: i32, y: i32| {
            if (0..width).contains(&x) && (top..end).contains(&y) {
                page[(y * width + x) as usize] = 0;
            }
        };
        let base = row.y + row.base;
        for item in &row.items {
            match item.ink {
                Ink::Glyph(face, c) => {
                    let g = font::glyph(face, c);
                    for y in 0..g.height {
                        for x in (0..g.width).filter(|&x| g.ink(x, y)) {
                            dot(item.x + g.left + x as i32, base - g.top + y as i32);
                        }
                    }
                }
                Ink::Bar(w, h, up) => {
                    (0..h).for_each(|y| (0..w).for_each(|x| dot(item.x + x, base - up + y)));
                }
                Ink::Cross(up) => {
                    let n = CROSS_SIZE;
                    for (x, y) in (0..n).flat_map(|y| (0..n).map(move |x| (x, y))) {
                        if (x - y).abs() <= 3 || (x + y - (n - 1)).abs() <= 3 {
                            dot(item.x + x, base - up - n / 2 + y);
                        }
                    }
                }
                Ink::Check(done) => {
                    let (n, line) = (CHECK_SIZE, 3);
                    let edge = |v: i32| v < line || v >= n - line;
                    for (x, y) in (0..n).flat_map(|y| (0..n).map(move |x| (x, y))) {
                        // Two strokes that meet at (14, 25)
                        let up = if x < 14 { 25 - (14 - x) } else { 25 - (x - 14) * 5 / 4 };
                        let tick = done && (7..28).contains(&x) && (y - up).abs() <= 3;
                        if edge(x) || edge(y) || tick {
                            dot(item.x + x, base - n + 4 + y);
                        }
                    }
                }
            }
        }
    }

    /// The part of the row that differs from `old`, the pixels it had before.
    fn changed(&self, row: &Row, old: &[u8]) -> Option<Rect> {
        let width = self.screen.width;
        let new = &self.page[row.y as usize * width..][..old.len()];
        let (mut left, mut right, mut top, mut bottom) = (width, 0, usize::MAX, 0);
        for (y, (a, b)) in old.chunks_exact(width).zip(new.chunks_exact(width)).enumerate() {
            if a == b {
                continue;
            }
            let differs = |x: &usize| a[*x] != b[*x];
            left = left.min((0..width).find(differs).unwrap_or(width));
            right = right.max((0..width).rev().find(differs).map_or(0, |x| x + 1));
            top = top.min(y);
            bottom = y + 1;
        }
        (right > left).then(|| rect(left as i32, row.y + top as i32, (right - left) as i32, (bottom - top) as i32))
    }

    /// Bring the panel in line with `rows`. Returns the markers of the updates.
    pub fn show(&mut self, rows: Vec<Row>, waveform: u32) -> io::Result<Vec<u32>> {
        if self.rows.is_empty() {
            return self.flash(rows);
        }
        let width = self.screen.width;
        let mut rects = Vec::new();
        for row in &rows {
            let same = self.rows.binary_search_by_key(&row.y, |r| r.y).is_ok_and(|i| &self.rows[i] == row);
            if same || row.h <= 0 {
                continue;
            }
            let old = self.page[row.y as usize * width..(row.y + row.h) as usize * width].to_vec();
            self.draw(row);
            rects.extend(self.changed(row, &old));
        }
        self.rows = rows;
        if rects.len() > MOST_UPDATES {
            rects = rects.into_iter().reduce(union).into_iter().collect();
        }
        let mut markers = Vec::new();
        for r in rects {
            self.screen.copy(&self.page, r);
            if self.caret.is_some_and(|(x, y)| overlap(r, rect(x, y, CARET_W, CARET_H))) {
                self.caret = None;
            }
            markers.push(self.screen.update(r, waveform, false)?);
        }
        Ok(markers)
    }

    /// Like `show`, but redraws every pixel, which removes ghosting.
    pub fn flash(&mut self, rows: Vec<Row>) -> io::Result<Vec<u32>> {
        self.caret = None;
        self.page.fill(255);
        for row in rows.iter().filter(|r| r.h > 0) {
            self.draw(row);
        }
        self.rows = rows;
        let all = self.screen.full();
        self.screen.copy(&self.page, all);
        Ok(vec![self.screen.update(all, GC16, true)?])
    }

    pub fn has_caret(&self) -> bool {
        self.caret.is_some()
    }

    /// The caret sits in the gap below the letters, so it shares no pixels with
    /// them and hiding it can't hold up a letter.
    pub fn set_caret(&mut self, at: Option<(i32, i32)>) -> io::Result<()> {
        if self.caret == at {
            return Ok(());
        }
        let area = |(x, y): (i32, i32)| rect(x, y, CARET_W, CARET_H);
        if let Some(old) = self.caret.map(area) {
            self.screen.copy(&self.page, old);
            self.screen.update(old, self.waveform, false)?;
        }
        if let Some(new) = at.map(area) {
            self.screen.fill(new, 0);
            self.screen.update(new, self.waveform, false)?;
        }
        self.caret = at;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::A2;

    fn page(text: &str) -> Vec<Row> {
        let mut row = Row::new(0, 60, 44);
        row.text(20, Face::Body, text);
        vec![row, Row::new(60, 140, 0)]
    }

    #[test]
    fn a_letter_updates_only_its_own_pixels() {
        let mut c = Canvas::new(Screen::simulated(400, 200), A2);
        c.show(page("hell"), A2).unwrap();
        let old = c.page[..60 * 400].to_vec();
        let rows = page("hello");
        assert_eq!(c.show(rows.clone(), A2).unwrap().len(), 1);
        let r = c.changed(&rows[0], &old).unwrap();
        assert!(r.left as i32 >= 20 + font::width(Face::Body, "hell"), "{r:?}");
        assert!(r.width < 30 && r.height < 40, "{r:?}");
        assert!(c.show(rows, A2).unwrap().is_empty());
    }

    #[test]
    fn small_changes_end_up_the_same_as_a_full_redraw() {
        let mut a = Canvas::new(Screen::simulated(400, 200), A2);
        for text in ["one", "one two", "o two", "", "x"] {
            a.show(page(text), A2).unwrap();
        }
        let mut b = Canvas::new(Screen::simulated(400, 200), A2);
        b.flash(page("x")).unwrap();
        assert!(a.page == b.page);
    }
}
