//! One form for names that a person would call the same.

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// Names: one form for "Å" typed as one letter or as "A" plus a ring, and no capitals.
pub fn fold_name(s: &str) -> String {
    s.nfc().flat_map(char::to_lowercase).nfc().collect()
}

/// Plain-letter spellings of an already folded name: "køkken" gives "kokken" and "koekken".
/// Empty for names that are plain ASCII, which is nearly all of them.
pub fn ascii_spellings(folded: &str) -> Vec<String> {
    if folded.is_ascii() {
        return Vec::new();
    }
    let spell = |danish_pairs: bool| -> String {
        let mut out = String::with_capacity(folded.len() + 4);
        for c in folded.chars() {
            match c {
                'æ' => out.push_str("ae"),
                'ø' => out.push_str(if danish_pairs { "oe" } else { "o" }),
                'å' if danish_pairs => out.push_str("aa"),
                _ => out.extend(c.nfd().filter(|c| !is_combining_mark(*c))),
            }
        }
        out
    };
    let mut forms = vec![spell(false), spell(true)];
    forms.dedup();
    forms.retain(|f| f != folded);
    forms
}
