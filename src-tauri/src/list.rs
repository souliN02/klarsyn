//! What is in one folder, and the rows in their order. The window only gets the rows that are on the
//! screen. It knows each of them by a number that stays the same, however the list is sorted.

use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    path::Path,
};

use klarsyn_core::fold_name;
use klarsyn_winfs::{Listed, sort_key};
use serde::{Deserialize, Serialize};

use crate::commands::Item;

const HIDDEN: u32 = 0x2; // FILE_ATTRIBUTE_HIDDEN
const SYSTEM: u32 = 0x4; // FILE_ATTRIBUTE_SYSTEM

/// Real names, each with what Windows calls that folder on the screen.
pub type ShownNames = HashMap<String, String>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum Column {
    #[default]
    Name,
    Modified,
    Size,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Sorting {
    pub by: Column,
    pub descending: bool,
}

/// Which files are shown, and in which order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Arrangement {
    pub sorting: Sorting,
    pub folders_first: bool,
    /// The ones that Windows protects, such as `desktop.ini`, are never shown.
    pub hidden_files: bool,
}

/// A row of a folder, the way the window draws it.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Entry {
    /// Goes up for every new row, and is never used again.
    pub id: u32,
    pub is_hidden: bool,
    #[serde(flatten)]
    pub item: Item,
}

struct File {
    listed: Listed,
    /// What Windows calls it on the screen, when that is something else.
    shown: Option<String>,
    /// Puts the name in Explorer's order.
    key: Vec<u8>,
    /// Only for a file that has a row.
    id: Option<u32>,
}

impl File {
    fn name(&self) -> &str {
        self.shown.as_ref().unwrap_or(&self.listed.name)
    }

    fn has(&self, attribute: u32) -> bool {
        self.listed.attributes & attribute != 0
    }

    fn is_shown(&self, hidden_files: bool) -> bool {
        !self.has(HIDDEN) || hidden_files && !self.has(SYSTEM)
    }
}

#[derive(Default)]
pub struct List {
    arrangement: Arrangement,
    /// Everything in the folder, in the order that Windows lists it.
    files: Vec<File>,
    /// The rows from top to bottom, each a position in `files`.
    rows: Vec<u32>,
    newest: u32,
}

impl List {
    pub fn new(arrangement: Arrangement) -> Self {
        Self {
            arrangement,
            ..Self::default()
        }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// How many files have no row, because they are hidden.
    pub fn left_out(&self) -> usize {
        self.files.len() - self.rows.len()
    }

    /// The highest id so far. Whatever comes later gets a higher one.
    pub fn newest(&self) -> u32 {
        self.newest
    }

    /// Takes over what is in the folder now. A file that was there before keeps its id. Gives back
    /// the ids of the rows that are gone, or `None` when everything is as it was.
    pub fn update(&mut self, listed: Vec<Listed>, shown: &ShownNames) -> Option<Vec<u32>> {
        let is_same = |(file, now): (&File, &Listed)| {
            file.listed == *now && file.shown.as_ref() == shown.get(&now.name)
        };
        if self.files.len() == listed.len() && self.files.iter().zip(&listed).all(is_same) {
            return None;
        }
        let known = self.files.drain(..);
        let mut known: HashMap<String, File> = known
            .map(|mut file| (std::mem::take(&mut file.listed.name), file))
            .collect();
        for listed in listed {
            let shown = shown.get(&listed.name).cloned();
            let before = known.remove(&listed.name);
            let id = before.as_ref().and_then(|file| file.id);
            // Making a key is a third of the work for a big folder
            let key = before.filter(|file| file.shown == shown);
            let key = key.map_or_else(
                || sort_key(shown.as_ref().unwrap_or(&listed.name)),
                |file| file.key,
            );
            self.files.push(File {
                listed,
                shown,
                key,
                id,
            });
        }
        let mut gone: Vec<u32> = known.into_values().filter_map(|file| file.id).collect();
        self.make_rows(&mut gone);
        Some(gone)
    }

    /// Gives back the ids of the rows that are gone.
    pub fn arrange(&mut self, arrangement: Arrangement) -> Vec<u32> {
        self.arrangement = arrangement;
        let mut gone = Vec::new();
        self.make_rows(&mut gone);
        gone
    }

    fn make_rows(&mut self, gone: &mut Vec<u32>) {
        let Arrangement {
            sorting,
            folders_first,
            hidden_files,
        } = self.arrangement;
        self.rows.clear();
        for (position, file) in self.files.iter_mut().enumerate() {
            if file.is_shown(hidden_files) {
                file.id.get_or_insert_with(|| {
                    self.newest += 1;
                    self.newest
                });
                self.rows.push(position as u32);
            } else {
                gone.extend(file.id.take());
            }
        }
        let files = &self.files;
        self.rows.sort_unstable_by(|a, b| {
            let (a, b) = (&files[*a as usize], &files[*b as usize]);
            let folders = match folders_first {
                true => b.listed.is_folder().cmp(&a.listed.is_folder()),
                false => Ordering::Equal,
            };
            let by = match sorting.by {
                Column::Name => a.key.cmp(&b.key),
                Column::Modified => a.listed.modified.cmp(&b.listed.modified),
                Column::Size => a.listed.size.cmp(&b.listed.size),
            };
            let by = if sorting.descending { by.reverse() } else { by };
            let names = || (&a.key, &a.listed.name).cmp(&(&b.key, &b.listed.name));
            folders.then(by).then_with(names)
        });
    }

    /// Up to `count` rows, from this place on.
    pub fn rows(&self, folder: &Path, start: usize, count: usize) -> Vec<Entry> {
        let rows = self.rows.iter().skip(start).take(count);
        rows.map(|position| self.entry(folder, *position)).collect()
    }

    fn entry(&self, folder: &Path, position: u32) -> Entry {
        let file = &self.files[position as usize];
        Entry {
            id: file.id.unwrap_or_default(),
            is_hidden: file.has(HIDDEN),
            item: Item {
                path: folder.join(&file.listed.name).display().to_string(),
                name: file.name().to_owned(),
                marks: Vec::new(),
                is_folder: file.listed.is_folder(),
                size: file.listed.size,
                modified: seconds(file.listed.modified),
            },
        }
    }

    /// In which row each of these is now, or nothing for the ones that are gone.
    pub fn places(&self, ids: &[u32]) -> Vec<Option<usize>> {
        let wanted: HashSet<u32> = ids.iter().copied().collect();
        let rows = self.ids().zip(0..).filter(|(id, _)| wanted.contains(id));
        let rows: HashMap<u32, usize> = rows.collect();
        ids.iter().map(|id| rows.get(id).copied()).collect()
    }

    /// The row of the file with this real name.
    pub fn place_of(&self, name: &str) -> Option<usize> {
        let is_wanted = |position: &u32| self.files[*position as usize].listed.name == name;
        self.rows.iter().position(is_wanted)
    }

    /// The ids from one row to another, whichever of the two comes first.
    pub fn ids_between(&self, one: u32, other: u32) -> Vec<u32> {
        let places = self.places(&[one, other]);
        let [Some(one), Some(other)] = places[..] else {
            return Vec::new();
        };
        let ids = self.ids().skip(one.min(other));
        ids.take(one.abs_diff(other) + 1).collect()
    }

    /// The next row from `start` on whose name starts with these letters. After the last row it goes
    /// on at the top.
    pub fn starting_with(&self, letters: &str, start: usize) -> Option<usize> {
        let letters = fold_name(letters);
        let rows = self.rows.len();
        let mut places = (start..start + rows).map(|place| place % rows);
        places.find(|place| {
            let name = self.files[self.rows[*place] as usize].name();
            fold_name(name).starts_with(&letters)
        })
    }

    fn ids(&self) -> impl Iterator<Item = u32> {
        let rows = self.rows.iter();
        rows.filter_map(|position| self.files[*position as usize].id)
    }
}

/// Windows' own steps since 1601 as seconds since 1970, or 0 for a date outside of that.
pub fn seconds(windows: u64) -> u32 {
    let seconds = (windows / 10_000_000).checked_sub(11_644_473_600);
    seconds
        .and_then(|seconds| seconds.try_into().ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, size: u64, modified: u64) -> Listed {
        Listed {
            name: name.into(),
            attributes: if name.ends_with('/') { 0x10 } else { 0 },
            is_link: false,
            size,
            modified,
        }
    }

    fn with(attributes: u32, name: &str) -> Listed {
        Listed {
            attributes,
            ..file(name, 0, 0)
        }
    }

    fn list(arrangement: Arrangement, files: Vec<Listed>) -> List {
        let mut list = List::new(arrangement);
        list.update(files, &ShownNames::new());
        list
    }

    fn rows(list: &List) -> Vec<(u32, String)> {
        let rows = list.rows(Path::new(r"C:\a"), 0, usize::MAX).into_iter();
        rows.map(|row| (row.id, row.item.name)).collect()
    }

    fn names(list: &List) -> Vec<String> {
        rows(list).into_iter().map(|(_, name)| name).collect()
    }

    fn sorted(by: Column, descending: bool) -> Arrangement {
        Arrangement {
            sorting: Sorting { by, descending },
            folders_first: true,
            hidden_files: true,
        }
    }

    #[test]
    fn every_column_sorts_in_both_directions() {
        let files = || {
            vec![
                file("Uge 10", 5, 3),
                file("uge 2", 7, 1),
                file("zoo/", 0, 2),
                file("Abe/", 0, 9),
                file("brev", 5, 2),
            ]
        };
        let order = |by, descending| names(&list(sorted(by, descending), files()));
        let name = Column::Name;
        assert_eq!(
            order(name, false),
            ["Abe/", "zoo/", "brev", "uge 2", "Uge 10"]
        );
        assert_eq!(
            order(name, true),
            ["zoo/", "Abe/", "Uge 10", "uge 2", "brev"]
        );
        let modified = order(Column::Modified, true);
        assert_eq!(modified, ["Abe/", "zoo/", "Uge 10", "brev", "uge 2"]);
        // Equal ones are always sorted by name
        let size = Column::Size;
        assert_eq!(
            order(size, false),
            ["Abe/", "zoo/", "brev", "Uge 10", "uge 2"]
        );
        assert_eq!(
            order(size, true),
            ["Abe/", "zoo/", "uge 2", "brev", "Uge 10"]
        );

        let mixed = Arrangement {
            folders_first: false,
            ..sorted(name, false)
        };
        let mixed = names(&list(mixed, files()));
        assert_eq!(mixed, ["Abe/", "brev", "uge 2", "Uge 10", "zoo/"]);
    }

    #[test]
    fn a_file_keeps_its_id_while_the_folder_changes() {
        let shown = ShownNames::new();
        let start = || vec![file("a", 1, 1), file("b", 1, 1), file("d", 1, 1)];
        let mut list = list(sorted(Column::Name, false), start());
        let row = |id, name: &str| (id, name.to_owned());
        assert_eq!(rows(&list), [row(1, "a"), row(2, "b"), row(3, "d")]);
        assert_eq!(list.update(start(), &shown), None);

        // One is gone, one is new and one has grown
        let now = vec![file("a", 1, 1), file("c", 1, 1), file("d", 2, 2)];
        assert_eq!(list.update(now, &shown), Some(vec![2]));
        assert_eq!(rows(&list), [row(1, "a"), row(4, "c"), row(3, "d")]);
        assert_eq!(list.places(&[3, 2, 1]), [Some(2), None, Some(0)]);
        assert_eq!(list.newest(), 4);

        assert!(list.arrange(sorted(Column::Name, true)).is_empty());
        assert_eq!(rows(&list), [row(3, "d"), row(4, "c"), row(1, "a")]);
        // The same name again is another file, and may not be selected because the first one was
        list.update(start(), &shown);
        assert_eq!(list.place_of("b"), Some(1));
        assert_eq!(rows(&list)[1], row(5, "b"));
    }

    #[test]
    fn hidden_files_are_counted_when_they_have_no_row() {
        let files = vec![
            with(HIDDEN, ".git"),
            with(HIDDEN | SYSTEM, "desktop.ini"),
            with(SYSTEM, "system"),
            file("a", 0, 0),
        ];
        let mut list = list(sorted(Column::Name, false), files);
        assert_eq!((names(&list).len(), list.left_out()), (3, 1));
        let git = list.rows(Path::new(r"C:\a"), 0, 1).remove(0);
        assert!(git.is_hidden && git.item.path == r"C:\a\.git");

        let without = Arrangement {
            hidden_files: false,
            ..sorted(Column::Name, false)
        };
        assert_eq!(list.arrange(without), [git.id]);
        assert_eq!((names(&list).len(), list.left_out()), (2, 2));
        // Files that show up count as new ones, so nothing is selected without being seen
        let newest = list.newest();
        assert!(list.arrange(sorted(Column::Name, false)).is_empty());
        assert_eq!(rows(&list)[0], (newest + 1, ".git".into()));
    }

    #[test]
    fn letters_lead_to_the_next_name_that_starts_with_them() {
        let files = ["Bil", "bus", "Ål", "øl", "Ørken"];
        let files = files.map(|name| file(name, 0, 0)).to_vec();
        let list = list(sorted(Column::Name, false), files);
        let find = |letters, start| Some(names(&list).remove(list.starting_with(letters, start)?));
        assert_eq!(find("b", 0), Some("Bil".into()));
        let bil = list.place_of("Bil").unwrap();
        assert_eq!(find("B", bil + 1), Some("bus".into()));
        assert_eq!(
            find("b", list.place_of("bus").unwrap() + 1),
            Some("Bil".into())
        );
        assert_eq!(find("BU", bil), Some("bus".into()));
        assert_eq!(find("ør", 0), Some("Ørken".into()));
        assert_eq!(find("å", 0), Some("Ål".into()));
        assert_eq!(find("x", 0), None);
        assert_eq!(List::default().starting_with("a", 0), None);
    }

    #[test]
    fn a_range_can_be_chosen_from_both_ends() {
        let files = ["a", "b", "c", "d", "e"].map(|name| file(name, 0, 0));
        let mut list = list(sorted(Column::Name, false), files.to_vec());
        list.arrange(sorted(Column::Name, true));
        assert_eq!(list.ids_between(4, 2), [4, 3, 2]);
        assert_eq!(list.ids_between(2, 4), [4, 3, 2]);
        assert_eq!(list.ids_between(5, 5), [5]);
        assert!(list.ids_between(1, 99).is_empty());
    }

    #[test]
    fn folders_are_shown_and_sorted_by_what_windows_calls_them() {
        let shown = ShownNames::from([("Documents".to_owned(), "Zebra".to_owned())]);
        let files = || vec![file("Documents", 0, 0), file("Music", 0, 0)];
        let mut list = list(sorted(Column::Name, false), files());
        assert_eq!(names(&list), ["Documents", "Music"]);
        // Windows takes a moment to say these names, so they can come later than the files
        assert_eq!(list.update(files(), &shown), Some(vec![]));
        assert_eq!(names(&list), ["Music", "Zebra"]);
        let row = list.rows(Path::new(r"C:\a"), 1, 9).remove(0);
        assert_eq!((row.id, &*row.item.path), (1, r"C:\a\Documents"));
        assert_eq!(list.starting_with("ze", 0), Some(1));
    }

    #[test]
    fn dates_outside_of_what_fits_are_left_out() {
        assert_eq!(seconds(134_434_296_000_000_000), 1_798_956_000);
        assert_eq!([seconds(0), seconds(u64::MAX)], [0, 0]);
    }
}
