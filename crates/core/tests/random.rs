//! The index must give the same answers as looking at every name one by one, for random names,
//! random changes and random queries. The rules are written here a second time, as simply as
//! possible, so that a mistake in the index can't hide in the test.
// Clippy's own exception for tests skips the helper functions in this file
#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};

use klarsyn_core::{
    Details, Index, Query, ROOT, ascii_spellings, fold_name, is_in_system_folder, search,
};
use proptest::{collection::vec, prelude::*, sample::select};

const FOLDER: u32 = 0x10;
const FILES: u64 = 30;

/// A drive as plain lists: for every file its names, each with the folder it is in.
#[derive(Default)]
struct Plain(BTreeMap<u64, File>);

struct File {
    names: Vec<(u64, String)>,
    is_folder: bool,
    modified: u32,
}

#[derive(Clone, Debug)]
enum Change {
    /// Makes a file, or gives an existing one a new name, folder and date.
    Put {
        file: u64,
        folder: u64,
        name: String,
        modified: u32,
    },
    /// Gives a file one more name.
    Link {
        file: u64,
        folder: u64,
        name: String,
    },
    Delete {
        file: u64,
    },
    SaveAndLoad,
}

/// The first third of the files are folders. The first few numbers are used again after a delete.
fn is_folder(file: u64) -> bool {
    file < FILES / 3
}

/// File ids as NTFS makes them: a place, and how often the place was used.
fn id(file: u64, used: u64) -> u64 {
    (used + 1) << 48 | (file + 24)
}

fn name() -> impl Strategy<Value = String> {
    let piece = select(vec![
        "a",
        "b",
        "B",
        "ab",
        "o",
        "e",
        "oe",
        "aa",
        "ae",
        "ø",
        "Ø",
        "å",
        "Å",
        "A\u{30a}",
        "a\u{30a}",
        "æ",
        "é",
        "e\u{301}",
        "ö",
        "ß",
        "İ",
        "日",
        "😀",
        " ",
        ".",
        "-",
        "_",
        "(2)",
        ".txt",
        ".PDF",
        "node_modules",
        "windows",
        "\u{301}",
    ]);
    vec(piece, 1..5).prop_map(|pieces| pieces.concat())
}

fn change() -> impl Strategy<Value = Change> {
    let file = 0..FILES;
    prop_oneof![
        8 => (file.clone(), 0..FILES / 3 + 3, name(), 0..9u32)
            .prop_map(|(file, folder, name, modified)| Change::Put { file, folder, name, modified }),
        2 => (FILES / 3..FILES, 0..FILES / 3, name())
            .prop_map(|(file, folder, name)| Change::Link { file, folder, name }),
        2 => file.prop_map(|file| Change::Delete { file }),
        1 => Just(Change::SaveAndLoad),
    ]
}

fn query() -> impl Strategy<Value = String> {
    let piece = select(vec![
        "a",
        "B",
        "ab",
        "o",
        "oe",
        "aa",
        "ae",
        "ø",
        "Å",
        "A\u{30a}",
        "é",
        "e",
        "日",
        "*",
        "?",
        " ",
        " ",
        "\"",
        ".",
        ".txt",
        "-",
        "(2)",
        "\\",
        "/",
        "ext:txt",
        " ext:pdf,txt ",
        " kind:folder ",
        " kind:file ",
        " not:",
        " in:",
        "c:\\",
        "node",
        "\u{301}",
        ":",
    ]);
    let wildcards = select(vec!["a", "b", "o", "*", "*", "?", "\\", " "]);
    prop_oneof![2 => vec(piece, 1..6), 1 => vec(wildcards, 2..9)].prop_map(|pieces| pieces.concat())
}

impl Plain {
    fn is_in(&self, mut folder: u64, wanted: u64) -> bool {
        while let Some(file) = self.0.get(&folder).filter(|_| folder != wanted) {
            folder = file.names[0].0;
        }
        folder == wanted
    }

    /// Windows only deletes empty folders, so everything in them goes first. A file that also has
    /// a name somewhere else stays there.
    fn delete(&mut self, index: &mut Index, file: u64) {
        let ids: Vec<u64> = self.0.keys().copied().collect();
        for inside in ids {
            let Some(inner) = self.0.get_mut(&inside) else {
                continue;
            };
            let count = inner.names.len();
            inner.names.retain(|(folder, _)| *folder != file);
            if inner.names.len() == count {
                continue;
            }
            if inner.names.is_empty() {
                self.delete(index, inside);
            } else {
                let details = index.details(inside).unwrap();
                index.set_names(inside, &inner.names, details).unwrap();
            }
        }
        index.remove(file);
        self.0.remove(&file);
    }

    /// All full paths of a file, with whether each is below a system folder. Files whose folder is
    /// gone, or that are in a loop of folders, have none.
    fn paths(&self, file: u64) -> Vec<(String, String, bool)> {
        self.0[&file]
            .names
            .iter()
            .filter_map(|(folder, name)| self.path(file, *folder, name))
            .collect()
    }

    fn path(&self, file: u64, folder: u64, name: &str) -> Option<(String, String, bool)> {
        let mut path = name.to_owned();
        let mut folder = folder;
        let mut names = vec![(name.to_owned(), self.0[&file].is_folder)];
        while folder != ROOT {
            let above = self.0.get(&folder)?;
            let (next, name) = &above.names[0];
            names.push((name.clone(), true));
            path = format!("{name}\\{path}");
            folder = *next;
            if names.len() > 100 {
                return None;
            }
        }
        let system = names
            .iter()
            .rev()
            .enumerate()
            .any(|(depth, (name, is_folder))| {
                let name = fold_name(name);
                *is_folder && (name == "node_modules" || depth == 0 && name == "windows")
            });
        Some((name.to_owned(), format!("C:\\{path}"), system))
    }
}

/// `*` is any text and `?` any one character, and the pattern must cover all of the text.
fn covers(pattern: &[char], text: &[char]) -> bool {
    match pattern {
        [] => text.is_empty(),
        ['*', rest @ ..] => (0..=text.len()).any(|skip| covers(rest, &text[skip..])),
        [p, rest @ ..] => text
            .split_first()
            .is_some_and(|(c, text)| (*p == '?' || p == c) && covers(rest, text)),
    }
}

fn is_in(part: &str, folded: &str) -> bool {
    let pattern: Vec<char> = format!("*{part}*").chars().collect();
    let mut forms = vec![folded.to_owned()];
    if part.is_ascii() {
        forms.extend(ascii_spellings(folded));
    }
    forms
        .iter()
        .any(|form| covers(&pattern, &form.chars().collect::<Vec<_>>()))
}

/// Section 6, word by word.
fn belongs(typed: &str, name: &str, path: &str, is_folder: bool) -> bool {
    let (name, path) = (fold_name(name), fold_name(path));
    let mut words = vec![String::new()];
    let mut quoted = false;
    for c in fold_name(typed).chars() {
        match c {
            '"' => quoted = !quoted,
            ' ' if !quoted => words.push(String::new()),
            c => words.last_mut().unwrap().push(c),
        }
    }
    let part_fits = |part: &str| {
        let part = part.replace('/', "\\");
        if part.contains('\\') {
            is_in(&part, &path)
        } else {
            is_in(&part, &name)
        }
    };
    let extensions: Vec<&str> = words
        .iter()
        .filter_map(|word| word.strip_prefix("ext:"))
        .flat_map(|list| list.split(',').map(|item| item.trim_start_matches('.')))
        .filter(|item| !item.is_empty())
        .collect();
    let kind = words
        .iter()
        .rfind(|word| *word == "kind:folder" || *word == "kind:file");
    let mut asked = !extensions.is_empty() || kind.is_some();
    let all = words
        .iter()
        .filter(|word| !word.is_empty())
        .all(|word| match word.split_once(':') {
            Some(("ext", _)) | Some(("kind", "folder" | "file" | "")) => true,
            Some(("not", "")) => true,
            Some(("not", part)) => {
                asked = true;
                !part_fits(part)
            }
            Some(("in", folder)) => {
                let folder = folder.replace('/', "\\");
                let folder = folder.trim_end_matches('\\');
                asked |= !folder.is_empty();
                let is_it = |above: &str| {
                    let mut forms = vec![above.to_owned()];
                    if folder.is_ascii() {
                        forms.extend(ascii_spellings(above));
                    }
                    forms
                        .iter()
                        .any(|form| format!("\\{form}").ends_with(&format!("\\{folder}")))
                };
                folder.is_empty() || path.match_indices('\\').any(|(end, _)| is_it(&path[..end]))
            }
            _ => {
                asked = true;
                part_fits(word)
            }
        });
    asked
        && all
        && kind.is_none_or(|kind| (kind == "kind:folder") == is_folder)
        && (extensions.is_empty()
            || !is_folder && extensions.iter().any(|e| name.ends_with(&format!(".{e}"))))
}

proptest! {
    #[test]
    fn the_index_agrees_with_checking_every_name(
        changes in vec(change(), 1..80),
        queries in vec(query(), 12),
        ask_in_between in any::<bool>(),
        hide in 0..FILES,
    ) {
        let mut index = Index::new("C:");
        let mut plain = Plain::default();
        let mut used = [0; FILES as usize];
        for change in changes {
            match change {
                Change::Put { file, folder, name, modified } => {
                    // The numbers after the folders stand for the drive itself
                    let folder =
                        if is_folder(folder) { id(folder, used[folder as usize]) } else { ROOT };
                    let id = id(file, used[file as usize]);
                    if plain.is_in(folder, id) {
                        continue; // a folder can't be moved into itself
                    }
                    let is_folder = is_folder(file);
                    let attributes = if is_folder { FOLDER } else { 0 };
                    let details = Details { modified, attributes, ..Details::default() };
                    let names = vec![(folder, name)];
                    index.set_names(id, &names, details).unwrap();
                    plain.0.insert(id, File { names, is_folder, modified });
                }
                Change::Link { file, folder, name } => {
                    let folder = id(folder, used[folder as usize]);
                    let id = id(file, used[file as usize]);
                    if let Some(known) = plain.0.get_mut(&id) {
                        let details = index.details(id).unwrap();
                        index.add(id, folder, &name, details).unwrap();
                        known.names.push((folder, name));
                    }
                }
                Change::Delete { file } => {
                    let place = &mut used[file as usize];
                    plain.delete(&mut index, id(file, *place));
                    *place += 1;
                }
                Change::SaveAndLoad => {
                    let mut saved = Vec::new();
                    index.save(&mut saved).unwrap();
                    index = Index::load(&*saved, saved.len() as u64).unwrap();
                }
            }
            if ask_in_between {
                index.search(&Query::parse("a"), 1);
            }
        }
        prop_assert_eq!(index.len(), plain.0.values().map(|file| file.names.len()).sum::<usize>());

        // A third of the time there is a folder that belongs to somebody else
        let hide = plain.0.contains_key(&id(hide, used[hide as usize])).then_some(hide);
        let hide = hide.filter(|hide| is_folder(*hide)).map(|hide| id(hide, used[hide as usize]));
        let hidden = hide.and_then(|folder| Some(plain.paths(folder).pop()?.1));
        for typed in &queries {
            let mut query = Query::parse(typed);
            hidden.iter().for_each(|folder| query.hide(folder));
            let is_hidden = |path: &str| {
                let inside = hidden.as_ref().map(|folder| fold_name(folder) + "\\");
                inside.is_some_and(|inside| fold_name(path).starts_with(&inside))
            };
            let results = index.search(&query, usize::MAX);
            let mut expected = Vec::new();
            for (&id, file) in &plain.0 {
                for (name, path, system) in plain.paths(id) {
                    if belongs(typed, &name, &path, file.is_folder) && !is_hidden(&path) {
                        expected.push((path, id, system));
                    }
                }
            }
            let mut found: Vec<_> =
                results.rows.iter().map(|row| (row.path.clone(), row.id)).collect();
            found.sort_unstable();
            let mut names: Vec<_> =
                expected.iter().map(|(path, id, _)| (path.clone(), *id)).collect();
            names.sort_unstable();
            prop_assert_eq!(&found, &names, "typed: {:?}", typed);
            prop_assert_eq!(results.total, names.len());

            // Marks are whole letters of the name, one after the other
            for row in &results.rows {
                let name = row.path.rsplit('\\').next().unwrap();
                let mut end = 0;
                for mark in query.marks(name) {
                    prop_assert!(name.get(mark.clone()).is_some_and(|text| !text.is_empty()));
                    prop_assert!(mark.start >= end);
                    end = mark.end;
                }
            }

            // Page by page it is the same list
            let mut hits = search(&[&index], &query, || false).unwrap();
            let pages = [0..3, 3..4, 4..usize::MAX].map(|page| hits.rows(&[&index], page).unwrap());
            let pages: Vec<_> = pages.concat().into_iter().flatten().collect();
            prop_assert_eq!(&pages, &results.rows);
            prop_assert_eq!(hits.total(), results.total);

            // System folders come last, and all of those rows really are in one
            let system: BTreeSet<_> =
                expected.iter().filter(|(_, _, system)| *system).map(|(path, id, _)| (path, *id)).collect();
            let last = results.rows.iter().filter(|row| row.in_system_folder).count();
            prop_assert_eq!(last, results.in_system_folders);
            let (first, last) = results.rows.split_at(results.rows.len() - last);
            prop_assert!(last.iter().all(|row| system.contains(&(&row.path, row.id))));
            // Whoever only has the path comes to the same answer
            for row in &results.rows {
                let is_system = is_in_system_folder(&row.path, row.is_folder);
                prop_assert_eq!(is_system, system.contains(&(&row.path, row.id)), "{}", row.path);
            }
            // Only names that are exactly what was typed may be in front from a system folder
            let typed = fold_name(typed).replace('"', "");
            for row in first.iter().filter(|row| system.contains(&(&row.path, row.id))) {
                let name = fold_name(row.path.rsplit('\\').next().unwrap());
                let mut forms = ascii_spellings(&name);
                forms.push(name);
                let exact = forms.iter().any(|form| {
                    let stem = form.rsplit_once('.').map_or("", |(stem, _)| stem);
                    [&**form, stem].iter().any(|it| !it.is_empty() && typed.contains(it))
                });
                prop_assert!(exact, "{} for {:?}", row.path, typed);
            }
            let ages: BTreeMap<_, _> = plain.0.iter().map(|(id, file)| (*id, file.modified)).collect();
            prop_assert!(results.rows.iter().all(|row| ages[&row.id] == row.details.modified));
        }
    }
}
