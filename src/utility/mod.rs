pub mod papers;
pub mod profile;
pub mod tags;

/// Truncates to at most `max_bytes` without splitting a UTF-8 character.
///
/// `&s[..n]` panics when `n` lands mid-character, which any message containing
/// CJK text, accents or emoji will eventually do. Discord chat is full of all
/// three, so every byte-indexed truncation in the bot routes through here.
pub fn truncate_chars(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

#[cfg(test)]
mod tests {
    use super::truncate_chars;

    #[test]
    fn short_input_is_untouched() {
        assert_eq!(truncate_chars("hello", 100), "hello");
    }

    #[test]
    fn multibyte_boundary_does_not_panic() {
        // The bug this replaced: &s[..n] with n mid-character.
        let s = "日本語のテキストです".repeat(20);
        for n in 1..64 {
            let out = truncate_chars(&s, n);
            assert!(out.len() <= n + 4, "n={n} produced {} bytes", out.len());
        }
    }

    #[test]
    fn emoji_are_not_split() {
        let s = "🎉🎊🎈".repeat(10);
        let out = truncate_chars(&s, 7);
        assert!(out.starts_with('🎉'));
        assert!(out.ends_with('…'));
    }

    #[test]
    fn truncation_marks_the_cut() {
        assert_eq!(truncate_chars("abcdefghij", 4), "abcd…");
    }
}
