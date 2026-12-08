//! LanguageTool reports positions in UTF-16 code units (Java strings). Rust strings are UTF-8,
//! so every offset must be converted before slicing. Example: in "😀 Ths", the server puts
//! "Ths" at offset 3 (emoji = 2 units, space = 1), which is byte 5 and char 2.

/// Byte range in the Rust string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

/// Convert a UTF-16 offset into a byte index of `text`. An offset past the end clamps to
/// `text.len()`; an offset inside a surrogate pair rounds down to the char boundary.
pub fn utf16_to_byte(text: &str, utf16_offset: usize) -> usize {
    let _ = (text, utf16_offset);
    todo!("step 2")
}

/// Byte span of a match given its UTF-16 `offset` and `length`.
pub fn span(text: &str, offset: usize, length: usize) -> Span {
    let _ = (text, offset, length);
    todo!("step 2")
}

/// 0-based (row, column-in-chars) of a byte index, for cursor jumps in the editor
/// (`ratatui-textarea` counts columns in chars).
pub fn row_col(text: &str, byte: usize) -> (usize, usize) {
    let _ = (text, byte);
    todo!("step 2")
}
