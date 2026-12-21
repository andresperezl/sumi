//! Where `svg.wrap` may end a line: UAX #14 (ICU4X, with its Thai, Lao, Khmer and Burmese
//! models), strict about small kana.

use icu_segmenter::LineSegmenter;
use icu_segmenter::options::{LineBreakOptions, LineBreakStrictness};

fn hangul(c: char) -> bool {
    matches!(c as u32, 0x1100..=0x11ff | 0x3130..=0x318f | 0xac00..=0xd7af)
}

/// `text` cut at every break opportunity; white space stays at the end of its piece.
pub(crate) fn pieces(text: &str) -> Vec<String> {
    let mut options = LineBreakOptions::default();
    options.strictness = Some(LineBreakStrictness::Strict);
    let segmenter = LineSegmenter::new_lstm(options);
    let mut out: Vec<String> = Vec::new();
    let mut last = 0;
    for at in segmenter.segment_str(text) {
        if at <= last {
            continue;
        }
        let piece = &text[last..at];
        last = at;
        // Korean is wrapped between words, though UAX #14 allows any syllable.
        match out.last_mut() {
            Some(prev) if prev.ends_with(hangul) && piece.starts_with(hangul) => {
                prev.push_str(piece);
            }
            _ => out.push(piece.to_string()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::pieces;

    #[test]
    fn brackets_marks_and_southeast_asian_words() {
        let ja = pieces("春の川。「舟」、百（ひゃく）の声！ちょっと");
        assert!(ja.iter().all(|p| !p.ends_with(['「', '（'])), "{ja:?}");
        assert!(
            ja.iter().all(|p| !p.starts_with(['ゃ', 'っ', '。', '」'])),
            "{ja:?}"
        );
        assert_eq!(
            pieces("a\u{200b}b co\u{ad}op"),
            ["a\u{200b}", "b ", "co\u{ad}", "op"]
        );
        assert_eq!(pieces("10\u{a0}km x"), ["10\u{a0}km ", "x"]);
        assert_eq!(pieces("한국어 텍스트"), ["한국어 ", "텍스트"]);
        for text in ["บทกวีคือแม่น้ำ", "ສະບາຍດີຊາວໂລກ", "ភាសាខ្មែរស្អាត", "မြန်မာဘာသာစကား"]
        {
            assert!(pieces(text).len() > 2, "{text}");
        }
    }
}
