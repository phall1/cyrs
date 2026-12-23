//! Byte offsets to lines and columns and back (spec 0001 §4.5).
//!
//! Everything inside the front end speaks byte offsets. A [`LineIndex`]
//! translates at the edge: to byte columns ([`LineCol`]) for people, to UTF-16
//! columns ([`WideLineCol`]) for the Language Server Protocol.

use text_size::TextSize;

/// A position whose column counts bytes. Both numbers start at 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LineCol {
    /// The line.
    pub line: u32,
    /// Bytes from the start of the line.
    pub col: u32,
}

/// A position whose column counts UTF-16 code units, as the Language Server
/// Protocol does. Both numbers start at 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WideLineCol {
    /// The line.
    pub line: u32,
    /// Code units from the start of the line.
    pub col: u32,
}

/// Where the lines of a text start.
#[derive(Debug, Clone)]
pub struct LineIndex {
    /// Offset of each line; the first is 0.
    lines: Vec<u32>,
    /// Offset and length of each character that is not ASCII.
    wide: Vec<(u32, u8)>,
    len: u32,
}

impl LineIndex {
    /// Indexes `text`.
    ///
    /// # Panics
    /// If the text is 4 GiB or longer.
    #[must_use]
    pub fn new(text: &str) -> Self {
        let len = u32::try_from(text.len()).expect("offsets are 32-bit");
        let mut lines = vec![0];
        let mut wide = Vec::new();
        for (at, byte) in (0..len).zip(text.bytes()) {
            match byte {
                b'\n' => lines.push(at + 1),
                0xC0..=0xDF => wide.push((at, 2)),
                0xE0..=0xEF => wide.push((at, 3)),
                0xF0.. => wide.push((at, 4)),
                _ => {}
            }
        }
        Self { lines, wide, len }
    }

    /// The position of a byte. An offset past the end is on the last line.
    #[must_use]
    pub fn line_col(&self, offset: TextSize) -> LineCol {
        let offset = u32::from(offset);
        let line = self.lines.partition_point(|&start| start <= offset) - 1;
        LineCol {
            line: u32::try_from(line).unwrap_or(u32::MAX),
            col: offset - self.lines[line],
        }
    }

    /// The position of a byte, in UTF-16.
    #[must_use]
    pub fn wide_line_col(&self, offset: TextSize) -> WideLineCol {
        let LineCol { line, col } = self.line_col(offset);
        let end = u32::from(offset);
        let saved = self.wide_from(end - col).take_while(|(at, _)| *at < end);
        let saved: u32 = saved.map(|(_, len)| len - units(len)).sum();
        WideLineCol {
            line,
            col: col.saturating_sub(saved),
        }
    }

    /// The offset of a UTF-16 position. A column past the end of its line is
    /// the end of the line, a line past the end is the end of the text, and a
    /// position inside a character is its start.
    #[must_use]
    pub fn offset(&self, position: WideLineCol) -> TextSize {
        let line = position.line as usize;
        let Some(&start) = self.lines.get(line) else {
            return self.len.into();
        };
        let end = self.lines.get(line + 1).map_or(self.len, |next| next - 1);
        let (mut at, mut left) = (start, position.col);
        for (wide, len) in self.wide_from(start).take_while(|(at, _)| *at < end) {
            let before = wide - at;
            if left < before + units(len) {
                return (at + left.min(before)).into();
            }
            left -= before + units(len);
            at = wide + len;
        }
        at.saturating_add(left).min(end).into()
    }

    /// How many lines there are; an empty text has one.
    #[must_use]
    pub fn line_count(&self) -> u32 {
        u32::try_from(self.lines.len()).unwrap_or(u32::MAX)
    }

    fn wide_from(&self, start: u32) -> impl Iterator<Item = (u32, u32)> {
        let first = self.wide.partition_point(|(at, _)| *at < start);
        self.wide[first..].iter().map(|&(at, len)| (at, len.into()))
    }
}

/// UTF-16 code units of a character that takes `len` bytes in UTF-8.
fn units(len: u32) -> u32 {
    if len == 4 { 2 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::{LineCol, LineIndex, TextSize, WideLineCol};

    /// Every character boundary maps to the position found by counting, and
    /// back.
    #[test]
    fn agrees_with_counting() {
        for text in [
            "",
            "abc",
            "ab\ncde\nf",
            "ab\n",
            "éé x\n→\u{1F600}b\u{1F600}\n\né",
        ] {
            let index = LineIndex::new(text);
            let boundaries = text.char_indices().map(|(at, _)| at).chain([text.len()]);
            for at in boundaries {
                let before = &text[..at];
                let line = u32::try_from(before.matches('\n').count()).unwrap();
                let last = before.rsplit('\n').next().unwrap();
                let bytes = u32::try_from(last.len()).unwrap();
                let units = u32::try_from(last.encode_utf16().count()).unwrap();
                let offset = TextSize::try_from(at).unwrap();
                let wide = WideLineCol { line, col: units };
                assert_eq!(index.line_col(offset), LineCol { line, col: bytes });
                assert_eq!(index.wide_line_col(offset), wide, "{text:?} at {at}");
                assert_eq!(index.offset(wide), offset, "{text:?} at {at}");
            }
        }
    }

    #[test]
    fn positions_outside_the_text_are_clamped() {
        let index = LineIndex::new("a\u{1F600}b\ncd");
        let offset = |line, col| u32::from(index.offset(WideLineCol { line, col }));
        assert_eq!(offset(0, 2), 1, "inside the emoji");
        assert_eq!(offset(0, 99), 6, "past the first line");
        assert_eq!(offset(1, 99), 9);
        assert_eq!(offset(7, 0), 9);
        assert_eq!(index.line_count(), 2);
    }
}
