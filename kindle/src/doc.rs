//! The text and its layout. No I/O here, so it can be tested on any computer.

pub const BLANK: u8 = b' ';

pub struct Doc {
    text: Vec<u8>,
    /// Start offset of each page visited so far. The last one is on screen.
    pages: Vec<usize>,
    pub cols: usize,
    pub rows: usize,
}

pub struct View {
    /// rows * cols characters
    pub cells: Vec<u8>,
    /// Where the next character goes, as (column, row)
    pub cursor: (usize, usize),
    /// The view moved to another page, so nearly every cell differs
    pub turned: bool,
}

impl Doc {
    pub fn new(cols: usize, rows: usize) -> Self {
        assert!(cols > 1 && rows > 3);
        Doc { text: Vec::new(), pages: vec![0], cols, rows }
    }

    pub fn insert(&mut self, c: u8) {
        self.text.push(c);
    }

    pub fn backspace(&mut self) {
        self.text.pop();
    }

    pub fn delete_word(&mut self) {
        while matches!(self.text.last(), Some(c) if c.is_ascii_whitespace()) {
            self.text.pop();
        }
        while matches!(self.text.last(), Some(c) if !c.is_ascii_whitespace()) {
            self.text.pop();
        }
    }

    /// Start offsets of the lines from `from`. Words wrap whole unless they are
    /// longer than a line.
    fn lines(&self, from: usize) -> Vec<usize> {
        let mut starts = vec![from];
        let (mut start, mut word) = (from, from);
        for i in from..self.text.len() {
            let c = self.text[i];
            if c == b'\n' {
                start = i + 1;
                word = start;
                starts.push(start);
                continue;
            }
            if c == b' ' {
                // A space past the edge hangs there instead of starting a line.
                word = i + 1;
                continue;
            }
            if i - start >= self.cols {
                start = if word > start { word } else { i };
                word = start;
                starts.push(start);
            }
        }
        starts
    }

    pub fn view(&mut self) -> View {
        let mut turned = false;
        while self.pages.len() > 1 && self.text.len() <= *self.pages.last().unwrap() {
            self.pages.pop();
            turned = true;
        }
        let mut lines = self.lines(*self.pages.last().unwrap());
        while lines.len() > self.rows {
            // Keep a third of the page for context. Scrolling line by line
            // would redraw the whole screen on every line.
            let keep = self.rows / 3;
            let next = lines[self.rows - keep];
            self.pages.push(next);
            turned = true;
            lines = self.lines(next);
        }

        let mut cells = vec![BLANK; self.cols * self.rows];
        for (row, &start) in lines.iter().enumerate() {
            let end = lines.get(row + 1).copied().unwrap_or(self.text.len());
            for (col, &c) in self.text[start..end].iter().take(self.cols).enumerate() {
                if c != b'\n' {
                    cells[row * self.cols + col] = c;
                }
            }
        }
        let row = lines.len() - 1;
        let col = (self.text.len() - lines[row]).min(self.cols - 1);
        View { cells, cursor: (col, row), turned }
    }
}

/// Runs of changed cells, as (row, first column, end column). Small gaps are
/// bridged, because one update is cheaper than two.
pub fn changed_runs(old: &[u8], new: &[u8], cols: usize) -> Vec<(usize, usize, usize)> {
    let mut runs: Vec<(usize, usize, usize)> = Vec::new();
    for (i, (a, b)) in old.iter().zip(new).enumerate() {
        if a == b {
            continue;
        }
        let (row, col) = (i / cols, i % cols);
        match runs.last_mut() {
            Some(r) if r.0 == row && col <= r.2 + 3 => r.2 = col + 1,
            _ => runs.push((row, col, col + 1)),
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(cols: usize, rows: usize, s: &str) -> Doc {
        let mut d = Doc::new(cols, rows);
        s.bytes().for_each(|c| d.insert(c));
        d
    }

    fn screen(d: &mut Doc) -> Vec<String> {
        let cols = d.cols;
        let v = d.view();
        v.cells.chunks(cols).map(|r| String::from_utf8_lossy(r).trim_end().to_string()).collect()
    }

    #[test]
    fn wraps_whole_words() {
        let mut d = typed(10, 4, "hello brave world");
        assert_eq!(screen(&mut d), ["hello", "brave", "world", ""]);
        assert_eq!(d.view().cursor, (5, 2));
    }

    #[test]
    fn splits_long_words() {
        assert_eq!(screen(&mut typed(5, 4, "abcdefgh")), ["abcde", "fgh", "", ""]);
    }

    #[test]
    fn space_at_the_edge_hangs() {
        let mut d = typed(5, 4, "abcde fg");
        assert_eq!(screen(&mut d), ["abcde", "fg", "", ""]);
    }

    #[test]
    fn typing_changes_one_cell() {
        let mut d = typed(20, 4, "hello");
        let a = d.view().cells;
        d.insert(b'!');
        assert_eq!(changed_runs(&a, &d.view().cells, 20), [(0, 5, 6)]);
    }

    #[test]
    fn turns_page_and_back() {
        let mut d = typed(10, 6, "1\n2\n3\n4\n5\n6");
        assert!(!d.view().turned);
        d.insert(b'\n');
        let v = d.view();
        assert!(v.turned);
        assert_eq!(v.cursor, (0, 2));
        assert_eq!(screen(&mut d)[..3], ["5", "6", ""]);
        for _ in 0..4 {
            d.backspace();
        }
        assert!(d.view().turned);
        assert_eq!(screen(&mut d)[..4], ["1", "2", "3", "4"]);
    }

    #[test]
    fn deletes_a_word() {
        let mut d = typed(20, 4, "one two  ");
        d.delete_word();
        assert_eq!(screen(&mut d)[0], "one");
        d.delete_word();
        d.delete_word();
        assert_eq!(d.view().cursor, (0, 0));
    }
}
