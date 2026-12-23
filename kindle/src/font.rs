//! The built-in fonts, drawn by make_font.py.

static DATA: &[u8] = include_bytes!("font.bin");
const ENTRY: usize = 18;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Face {
    Body,
    Bold,
    Italic,
    BoldItalic,
    Mono,
    H1,
    H2,
    H3,
    Ui,
}

pub struct Glyph {
    pub advance: i32,
    pub left: i32,
    /// Of the first line of pixels, above the baseline
    pub top: i32,
    pub width: usize,
    pub height: usize,
    at: usize,
}

impl Glyph {
    pub fn ink(&self, x: usize, y: usize) -> bool {
        DATA[self.at + y * self.width.div_ceil(8) + x / 8] << (x % 8) & 0x80 != 0
    }
}

fn u16_at(at: usize) -> u16 {
    u16::from_le_bytes([DATA[at], DATA[at + 1]])
}

fn u32_at(at: usize) -> u32 {
    u32::from_le_bytes([DATA[at], DATA[at + 1], DATA[at + 2], DATA[at + 3]])
}

/// Characters without a glyph show as a box. They are still saved as they were.
pub fn glyph(face: Face, c: char) -> Glyph {
    // All faces have the same characters.
    let count = u32_at(4) as usize;
    let first = 8 + face as usize * (4 + count * ENTRY);
    let find = |code: u32| {
        // ASCII comes first and has no gaps.
        if (0x20..0x7F).contains(&code) {
            return Some(code as usize - 0x20);
        }
        let (mut low, mut high) = (0, count);
        while low < high {
            let mid = (low + high) / 2;
            match u32_at(first + mid * ENTRY).cmp(&code) {
                std::cmp::Ordering::Equal => return Some(mid),
                std::cmp::Ordering::Less => low = mid + 1,
                std::cmp::Ordering::Greater => high = mid,
            }
        }
        None
    };
    let at = first + find(c as u32).or_else(|| find(0x25A1)).unwrap_or(0) * ENTRY;
    Glyph {
        advance: u16_at(at + 4) as i16 as i32,
        left: u16_at(at + 6) as i16 as i32,
        top: u16_at(at + 8) as i16 as i32,
        width: u16_at(at + 10) as usize,
        height: u16_at(at + 12) as usize,
        at: u32_at(at + 14) as usize,
    }
}

pub fn width(face: Face, text: &str) -> i32 {
    text.chars().map(|c| glyph(face, c).advance).sum()
}

/// Cut off with an ellipsis if it is wider than `most`.
pub fn fit(text: &str, face: Face, most: i32) -> String {
    if width(face, text) <= most {
        return text.to_string();
    }
    let mut out = text.to_string();
    while !out.is_empty() && width(face, &out) + width(face, "…") > most {
        out.pop();
    }
    out + "…"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_glyphs_in_every_face() {
        for face in [Face::Body, Face::Mono, Face::H1, Face::Ui] {
            for c in ['A', 'é', '—', '•', '×', '‹'] {
                let g = glyph(face, c);
                assert!(g.advance > 0 && g.width > 0, "{face:?} {c}");
                assert!((0..g.height).any(|y| (0..g.width).any(|x| g.ink(x, y))), "{face:?} {c} is empty");
            }
            assert_eq!(glyph(face, ' ').height, 0);
            assert_eq!(glyph(face, '漢').at, glyph(face, '□').at);
        }
        assert_eq!(glyph(Face::Mono, 'i').advance, glyph(Face::Mono, 'M').advance);
    }
}
