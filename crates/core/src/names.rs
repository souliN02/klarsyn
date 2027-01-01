//! Names for new files and for second copies.

/// How long a name can be on a Windows drive, in UTF-16 units.
const LONGEST: usize = 255;

/// The name for another file beside one with this name, so `Budget.xlsx` becomes `Budget (2).xlsx`.
pub fn next_name(name: &str, is_folder: bool) -> String {
    let (stem, extension) = match is_folder {
        true => (name, ""),
        false => name.split_at(extension_at(name)),
    };
    let (stem, number) = numbered(stem).unwrap_or((stem, 1));
    let end = format!(" ({}){extension}", number + 1);
    if length(&end) < LONGEST {
        return start_of(stem, LONGEST - length(&end)).to_owned() + &end;
    }
    // What is after the dot takes all the room, so that is no extension
    next_name(name, true)
}

/// Where the extension begins, with its dot. `.gitignore` and `notes.` have none.
fn extension_at(name: &str) -> usize {
    let dot = name.rfind('.');
    dot.filter(|dot| (1..name.len() - 1).contains(dot))
        .unwrap_or(name.len())
}

/// Takes `Budget (2)` apart. Longer numbers say something themselves, and a copy of `Taxes (2024)`
/// may not become `Taxes (2025)`.
fn numbered(stem: &str) -> Option<(&str, u16)> {
    let (stem, number) = stem.strip_suffix(')')?.rsplit_once(" (")?;
    let is_ours = number.len() <= 3
        && !number.starts_with('0')
        && number.bytes().all(|digit| digit.is_ascii_digit());
    let number = number.parse().ok()?;
    is_ours.then_some((stem, number))
}

fn length(name: &str) -> usize {
    name.encode_utf16().count()
}

/// As much of it as fits in this many UTF-16 units.
fn start_of(name: &str, mut room: usize) -> &str {
    let end = name.char_indices().find(|(_, letter)| {
        let fits = letter.len_utf16() <= room;
        room -= if fits { letter.len_utf16() } else { 0 };
        !fits
    });
    &name[..end.map_or(name.len(), |(at, _)| at)]
}

/// Whether Windows and the programs on it can work with a file that has this name.
pub fn is_allowed(name: &str) -> bool {
    let is_bad = |letter: char| letter.is_control() || r#"<>:"/\|?*"#.contains(letter);
    !name.is_empty()
        && !name.contains(is_bad)
        && !name.ends_with(['.', ' '])
        && length(name) <= LONGEST
        && !is_device(name)
}

/// Windows' old names for devices, such as `nul`, also with an extension.
fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default();
    let stem = stem.trim_end_matches(' ').to_lowercase();
    match stem.strip_prefix("com").or(stem.strip_prefix("lpt")) {
        // For Windows the small digits are the same ones
        Some(number) => "123456789¹²³".contains(number) && number.chars().count() == 1,
        None => ["nul", "con", "aux", "prn"].contains(&&*stem),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use proptest::{collection::vec, prelude::*, sample::select};

    use super::*;

    #[test]
    fn a_second_copy_gets_the_next_number() {
        let files = [
            ("Budget.xlsx", "Budget (2).xlsx"),
            ("Budget (2).xlsx", "Budget (3).xlsx"),
            ("Budget (9).xlsx", "Budget (10).xlsx"),
            ("Budget(2).xlsx", "Budget(2) (2).xlsx"),
            ("Budget (a).xlsx", "Budget (a) (2).xlsx"),
            ("Budget ().xlsx", "Budget () (2).xlsx"),
            ("Budget (+3).xlsx", "Budget (+3) (2).xlsx"),
            ("Budget (07).xlsx", "Budget (07) (2).xlsx"),
            ("Taxes (2024).pdf", "Taxes (2024) (2).pdf"),
            ("Taxes (2024) (2).pdf", "Taxes (2024) (3).pdf"),
            ("archive.tar.gz", "archive.tar (2).gz"),
            (".gitignore", ".gitignore (2)"),
            (".gitignore (2)", ".gitignore (3)"),
            ("README", "README (2)"),
            ("ends with a dot.", "ends with a dot. (2)"),
            ("nul", "nul (2)"),
        ];
        for (name, next) in files {
            assert_eq!(next_name(name, false), next);
        }
        for (name, next) in [("v1.2", "v1.2 (2)"), ("v1.2 (2)", "v1.2 (3)")] {
            assert_eq!(next_name(name, true), next);
        }
    }

    #[test]
    fn a_long_name_loses_the_end_of_its_stem() {
        let next = next_name(&("a".repeat(251) + ".txt"), false);
        assert_eq!(next, "a".repeat(247) + " (2).txt");
        assert_eq!(next_name(&"a".repeat(255), true), "a".repeat(251) + " (2)");
        // An emoji is two units, and half of one is nothing
        let emoji = "a".to_owned() + &"😀".repeat(125) + ".txt";
        let shorter = "a".to_owned() + &"😀".repeat(123) + " (2).txt";
        assert_eq!(next_name(&emoji, false), shorter);
        let no_extension = "a.".to_owned() + &"b".repeat(253);
        let next = next_name(&no_extension, false);
        assert_eq!(next, "a.".to_owned() + &"b".repeat(249) + " (2)");
    }

    #[test]
    fn names_that_windows_cannot_work_with_are_not_allowed() {
        let long = "a".repeat(255);
        let good = [
            "Budget.xlsx",
            ".gitignore",
            " a",
            "a..b",
            "Ærø",
            "nul (2)",
            "null",
            "com",
            "com0",
            "com10",
            "com12",
            "a.nul",
            "console.log",
            &long,
        ];
        for name in good {
            assert!(is_allowed(name), "{name}");
        }
        let too_long = "a".repeat(256);
        let bad = [
            "",
            " ",
            ".",
            "..",
            "a.",
            "a ",
            "a<",
            "a>",
            "a:b",
            "\"",
            "a/b",
            r"a\b",
            "a|b",
            "a?",
            "*",
            "a\tb",
            "a\0",
            "nul",
            "NUL",
            "nul.txt",
            "Con.tar.gz",
            "aux",
            "prn",
            "com1",
            "COM9.log",
            "lpt1",
            "lpt9",
            "com²",
            "nul .txt",
            &too_long,
        ];
        for name in bad {
            assert!(!is_allowed(name), "{name}");
        }
    }

    fn name() -> impl Strategy<Value = String> {
        let piece = select(vec![
            "a", "B", "ø", "e\u{301}", "😀", "日", " ", ".", ".txt", "(", ")", " (2)", " (9)",
            " (99)", " (999)", " (2024)", "nul", "com1", "-",
        ]);
        let long = select(vec!["a", "😀", "."]);
        let long = (long, 1..300_usize).prop_map(|(letter, count)| letter.repeat(count));
        vec(
            prop_oneof![9 => piece.prop_map(str::to_owned), 1 => long],
            1..6,
        )
        .prop_map(|pieces| pieces.concat())
        .prop_filter("no drive has longer names", |name| length(name) <= LONGEST)
    }

    proptest! {
        #[test]
        fn every_next_name_is_a_new_one_that_windows_takes(name in name(), is_folder in any::<bool>()) {
            let mut seen = HashSet::from([name.clone()]);
            let mut last = name.clone();
            for _ in 0..20 {
                let next = next_name(&last, is_folder);
                prop_assert!(length(&next) <= LONGEST);
                // A name that is allowed never leads to one that isn't
                prop_assert!(is_allowed(&next) || !is_allowed(&last), "{} after {}", next, last);
                prop_assert!(seen.insert(next.clone()), "{} comes twice after {}", next, name);
                last = next;
            }
            // What opens a file is decided by its extension
            let file = name + ".txt";
            let next = next_name(&file, false);
            prop_assert!(length(&file) > LONGEST || next.ends_with(".txt"), "{} after {}", next, file);
        }
    }
}
