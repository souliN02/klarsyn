//! What was typed, split into parts and filters.

use crate::fold::{ascii_spellings, fold_name};

/// A search, ready to be compared with names.
#[derive(Debug, Default)]
pub struct Query {
    /// Every one of these must fit.
    pub(crate) parts: Vec<Part>,
    /// None of these may fit (`not:`).
    pub(crate) without: Vec<Part>,
    /// One of these must be the extension (`ext:`). Empty means any.
    pub(crate) extensions: Vec<String>,
    /// Only folders, or only files (`kind:`).
    pub(crate) folders: Option<bool>,
    /// Folders the file must be in (`in:`).
    pub(crate) inside: Vec<String>,
    /// The parts of the name the way they were typed, to see if a name is exactly that.
    typed: String,
}

impl Query {
    pub fn parse(typed: &str) -> Self {
        let mut query = Self::default();
        for word in words(&fold_name(typed)) {
            query.add(&word);
        }
        let names = query.parts.iter().filter(|part| !part.whole_path);
        query.typed = names.map(|part| &*part.text).collect::<Vec<_>>().join(" ");
        query
    }

    /// True when nothing was asked for, such as an empty field or a lone `ext:`.
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
            && self.without.is_empty()
            && self.extensions.is_empty()
            && self.folders.is_none()
            && self.inside.is_empty()
    }

    /// A filter without a value is skipped, because the rest of it is still being typed.
    fn add(&mut self, word: &str) {
        match word.split_once(':') {
            Some(("ext", list)) => {
                let extensions = list.split(',').map(|item| item.trim_start_matches('.'));
                let extensions = extensions.filter(|item| !item.is_empty());
                self.extensions.extend(extensions.map(String::from));
            }
            Some(("kind", "folder")) => self.folders = Some(true),
            Some(("kind", "file")) => self.folders = Some(false),
            Some(("in", folder)) => {
                let folder = folder.replace('/', "\\");
                let folder = folder.trim_end_matches('\\');
                if !folder.is_empty() {
                    self.inside.push(folder.to_owned());
                }
            }
            Some(("not" | "kind", "")) => {}
            Some(("not", rest)) => self.without.push(Part::new(rest)),
            _ => self.parts.push(Part::new(word)),
        }
    }

    pub(crate) fn has_extension(&self, folded: &str) -> bool {
        self.extensions.iter().any(|extension| {
            let stem = folded.strip_suffix(&**extension);
            stem.is_some_and(|stem| stem.ends_with('.'))
        })
    }

    /// The name is what was typed, with or without its extension.
    pub(crate) fn is_exactly(&self, folded: &str) -> bool {
        !self.typed.is_empty()
            && any_form(folded, self.typed.is_ascii(), |form| {
                let stem = form.rsplit_once('.').map(|(stem, _)| stem);
                form == self.typed || stem == Some(&*self.typed)
            })
    }
}

/// Splits at spaces, but not between quotes. The quotes themselves are dropped.
fn words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            ' ' if !quoted => words.push(std::mem::take(&mut word)),
            _ => word.push(c),
        }
    }
    words.push(word);
    words.retain(|word| !word.is_empty());
    words
}

/// Tries the folded text, and for plain letters also its plain-letter spellings.
pub(crate) fn any_form(folded: &str, plain: bool, fits: impl Fn(&str) -> bool) -> bool {
    fits(folded) || (plain && ascii_spellings(folded).iter().any(|form| fits(form)))
}

/// Where in a name a part was found, best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Fit {
    NameStart,
    WordStart,
    Inside,
}

/// One part of what was typed. `*` in it is any text and `?` is any one character.
#[derive(Debug)]
pub(crate) struct Part {
    text: String,
    /// What stands between the stars.
    pieces: Vec<String>,
    /// A part with a `\` in it is looked for in the whole path.
    pub whole_path: bool,
}

impl Part {
    fn new(text: &str) -> Self {
        let text = text.replace('/', "\\");
        let pieces = text.split('*').filter(|piece| !piece.is_empty());
        Self {
            pieces: pieces.map(String::from).collect(),
            whole_path: text.contains('\\'),
            text,
        }
    }

    /// Plain letters also find the Danish ones.
    pub fn is_plain(&self) -> bool {
        self.text.is_ascii()
    }

    /// The longest run of ordinary characters. Every name that fits has it.
    pub fn longest_literal(&self) -> &str {
        let runs = self.pieces.iter().flat_map(|piece| piece.split('?'));
        runs.max_by_key(|run| run.len()).unwrap_or_default()
    }

    /// The best place where this part fits in the name, or in the path for a part with a `\`.
    pub fn fit(&self, folded: &str) -> Option<Fit> {
        let best = self.fit_form(folded);
        if folded.is_ascii() || !self.is_plain() {
            return best;
        }
        let spellings = ascii_spellings(folded);
        let others = spellings.iter().filter_map(|form| self.fit_form(form));
        others.chain(best).min()
    }

    pub fn fits(&self, folded: &str) -> bool {
        self.fit(folded).is_some()
    }

    fn fit_form(&self, text: &str) -> Option<Fit> {
        let Some((first, rest)) = self.pieces.split_first() else {
            return Some(Fit::NameStart); // only stars
        };
        let mut best = None;
        let mut from = 0;
        while let Some((start, end)) = find_piece(text, first, from) {
            // Further on there is even less text left for the other pieces
            if !fit_in_order(text, rest, end) {
                break;
            }
            if start == 0 {
                return Some(Fit::NameStart);
            }
            // Only a letter or digit can start a word. Otherwise "a (1).pdf" would come before
            // "a.pdf" for everybody who looks for ".pdf"
            let is_letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
            let here = text[start..].chars().next();
            if is_letter(here) && !is_letter(text[..start].chars().next_back()) {
                return Some(Fit::WordStart);
            }
            best = Some(Fit::Inside);
            from = start + here.map_or(1, char::len_utf8);
        }
        best
    }

    /// A quick test for parts with a `\`. When a path fits and the folder above it doesn't, the end
    /// of the part is in the last name of the path. After a wildcard nothing is certain, because it
    /// can also stand for a `\`.
    pub fn may_end_in(&self, folded: &str) -> bool {
        let text = self.text.trim_end_matches('*');
        let text = text.strip_suffix('\\').unwrap_or(text);
        let end = text.rsplit(['\\', '*', '?']).next().unwrap_or_default();
        any_form(folded, self.is_plain(), |form| form.contains(end))
    }
}

/// Where `piece` first fits, looking from `from`. A `?` in it fits any one character.
fn find_piece(text: &str, piece: &str, from: usize) -> Option<(usize, usize)> {
    let tail = &text[from..];
    if !piece.contains('?') {
        return tail
            .find(piece)
            .map(|at| (from + at, from + at + piece.len()));
    }
    tail.char_indices().find_map(|(at, _)| {
        let mut rest = tail[at..].chars();
        let fits = piece
            .chars()
            .all(|p| rest.next().is_some_and(|c| p == '?' || p == c));
        fits.then(|| (from + at, text.len() - rest.as_str().len()))
    })
}

fn fit_in_order(text: &str, pieces: &[String], mut from: usize) -> bool {
    pieces
        .iter()
        .all(|piece| match find_piece(text, piece, from) {
            Some((_, end)) => {
                from = end;
                true
            }
            None => false,
        })
}
