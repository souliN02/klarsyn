//! What is in one folder or what a search has found, and the rows in their order. The window only
//! gets the rows that are on the screen. It knows each of them by a number that stays the same,
//! however the list is sorted.

use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    mem::take,
    path::Path,
};

use klarsyn_core::{fold_name, is_in_system_folder};
use klarsyn_winfs::{Listed, sort_key};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{actions::Rows, commands::Item, lists::Chosen};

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
    /// The best results first, the way a search finds them.
    Best,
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
    /// It isn't there yet, or it was cut and waits to be pasted.
    pub is_pending: bool,
    #[serde(flatten)]
    pub item: Item,
}

/// A file on its way into a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    /// No two files in a list have the same name here. So for a result it is the whole path.
    pub listed: Listed,
    /// What it is called on the screen, when that is something else.
    pub shown: Option<String>,
    /// A result that comes after all others, whatever the list is sorted by.
    pub in_system_folder: bool,
    /// Somebody is taking it away, so it has no row any more.
    pub is_going: bool,
    /// It isn't there yet, or it was cut and waits to be pasted.
    pub is_pending: bool,
}

impl Named {
    fn name(&self) -> &str {
        self.shown.as_ref().unwrap_or(&self.listed.name)
    }
}

struct File {
    named: Named,
    /// Puts the name in Explorer's order.
    key: Vec<u8>,
    /// Only for a file that has a row.
    id: Option<u32>,
}

impl File {
    fn new(named: Named) -> Self {
        Self {
            key: sort_key(named.name()),
            named,
            id: None,
        }
    }

    /// The same file after something about it has changed.
    fn with(self, named: Named) -> Self {
        // Making a key is a third of the work for a big folder
        let is_same = named.shown == self.named.shown;
        Self {
            key: if is_same {
                self.key
            } else {
                sort_key(named.name())
            },
            named,
            id: self.id,
        }
    }

    fn has(&self, attribute: u32) -> bool {
        self.named.listed.attributes & attribute != 0
    }

    fn is_shown(&self, hidden_files: bool) -> bool {
        !self.named.is_going && (!self.has(HIDDEN) || hidden_files && !self.has(SYSTEM))
    }
}

#[derive(Default)]
pub struct List {
    arrangement: Arrangement,
    /// Everything there is, in the order that Windows lists it or the search has found it.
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
        self.files.len() - self.rows.len() - self.going().count()
    }

    /// The files that somebody is taking away.
    pub fn going(&self) -> impl Iterator<Item = &Named> {
        let files = self.files.iter().map(|file| &file.named);
        files.filter(|named| named.is_going)
    }

    /// The highest id so far. Whatever comes later gets a higher one.
    pub fn newest(&self) -> u32 {
        self.newest
    }

    /// Takes over what is there now. A file that was there before keeps its id and its place, so
    /// results don't jump around while somebody looks at them. Gives back the ids of the rows that
    /// are gone, or `None` when everything is as it was.
    pub fn update(&mut self, now: Vec<Named>) -> Option<Vec<u32>> {
        let is_same = |(file, now): (&File, &Named)| file.named == *now;
        if self.files.len() == now.len() && self.files.iter().zip(&now).all(is_same) {
            return None;
        }
        let known = self.files.drain(..).enumerate();
        let mut known: HashMap<String, (usize, File)> = known
            .map(|(place, mut file)| (take(&mut file.named.listed.name), (place, file)))
            .collect();
        let mut is_different = false;
        // A new file goes right above the highest of the known ones that follow it
        let mut above = usize::MAX;
        let mut files = Vec::with_capacity(now.len());
        for named in now.into_iter().rev() {
            let Some((name, (place, mut file))) = known.remove_entry(&named.listed.name) else {
                is_different = true;
                files.push((above, File::new(named)));
                continue;
            };
            above = above.min(place);
            file.named.listed.name = name;
            if file.named != named {
                is_different = true;
                file = file.with(named);
            }
            files.push((place, file));
        }
        files.reverse();
        files.sort_by_key(|(place, _)| *place);
        self.files = files.into_iter().map(|(_, file)| file).collect();
        if !is_different && known.is_empty() {
            return None;
        }
        let gone = known.into_values();
        let mut gone: Vec<u32> = gone.filter_map(|(_, file)| file.id).collect();
        self.make_rows(&mut gone);
        Some(gone)
    }

    /// Marks the files again that are here already. Gives back the same as `update`.
    pub fn mark(&mut self, mark: impl Fn(&mut Named) + Sync) -> Option<Vec<u32>> {
        // Whether a deleted file is there again is a question for the disk, so many at a time
        let files = self.files.par_iter_mut().map(|File { named, .. }| {
            let before = (named.is_going, named.is_pending);
            mark(named);
            before != (named.is_going, named.is_pending)
        });
        let is_different = files.reduce(|| false, |one, other| one | other);
        if !is_different {
            return None;
        }
        let mut gone = Vec::new();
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
        self.rows.sort_unstable_by(|one, other| {
            let (first, second) = (&files[*one as usize], &files[*other as usize]);
            let (a, b) = (&first.named.listed, &second.named.listed);
            let system = |file: &File| file.named.in_system_folder;
            let folders = match folders_first {
                true => b.is_folder().cmp(&a.is_folder()),
                false => Ordering::Equal,
            };
            let by = match sorting.by {
                Column::Name => first.key.cmp(&second.key),
                Column::Modified => a.modified.cmp(&b.modified),
                Column::Size => a.size.cmp(&b.size),
                Column::Best => one.cmp(other),
            };
            let by = if sorting.descending { by.reverse() } else { by };
            let names = || (&first.key, &a.name).cmp(&(&second.key, &b.name));
            let groups = system(first).cmp(&system(second)).then(folders);
            groups.then(by).then_with(names)
        });
    }

    /// Up to `count` rows, from this place on.
    pub fn rows(&self, folder: &Path, start: usize, count: usize) -> Vec<Entry> {
        let files = self.shown().skip(start).take(count);
        files.map(|file| entry(folder, file)).collect()
    }

    /// The files behind these rows, from top to bottom.
    pub fn chosen(&self, folder: &Path, rows: &Rows) -> Vec<Chosen> {
        let chosen = self.selected(rows).map(|file| {
            let Listed { name, .. } = &file.named.listed;
            Chosen {
                path: folder.join(name),
                // Not by its place in the list, because an exact match is always at the top. In a
                // folder the names have no path, and whoever has opened that knows where they are
                in_system_folder: is_in_system_folder(name, file.named.listed.is_folder()),
            }
        });
        chosen.collect()
    }

    /// The first of these rows, and at most this many.
    pub fn chosen_rows(&self, folder: &Path, rows: &Rows, most: usize) -> Vec<Entry> {
        let files = self.selected(rows).take(most);
        files.map(|file| entry(folder, file)).collect()
    }

    fn selected(&self, rows: &Rows) -> impl Iterator<Item = &File> {
        let set = |ids: &[u32]| ids.iter().copied().collect::<HashSet<u32>>();
        let ids = set(&rows.ids);
        let (until, except) = match &rows.all {
            Some(all) => (all.until, set(&all.except)),
            None => (0, HashSet::new()), // no file has the id 0
        };
        let is_selected = move |id| ids.contains(&id) || id <= until && !except.contains(&id);
        let files = self.shown();
        files.filter(move |file| file.id.is_some_and(&is_selected))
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
        let is_wanted = |position: &u32| self.files[*position as usize].named.listed.name == name;
        self.rows.iter().position(is_wanted)
    }

    /// The ids and the rows of all files with these real names, from top to bottom. Results in
    /// different folders can have the same one.
    pub fn find(&self, names: &[String]) -> Vec<(u32, usize)> {
        let names: HashSet<&str> = names.iter().map(String::as_str).collect();
        let is_wanted = |file: &File| {
            let name = file.named.listed.name.rsplit('\\').next(); // a result has its whole path
            name.is_some_and(|name| names.contains(name))
        };
        let rows = self.shown().zip(0..).filter(|(file, _)| is_wanted(file));
        rows.filter_map(|(file, place)| Some((file.id?, place)))
            .collect()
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
            let name = self.files[self.rows[*place] as usize].named.name();
            fold_name(name).starts_with(&letters)
        })
    }

    fn ids(&self) -> impl Iterator<Item = u32> {
        self.shown().filter_map(|file| file.id)
    }

    /// The files that have a row, from top to bottom.
    fn shown(&self) -> impl Iterator<Item = &File> {
        let rows = self.rows.iter();
        rows.map(|position| &self.files[*position as usize])
    }
}

fn entry(folder: &Path, file: &File) -> Entry {
    let listed = &file.named.listed;
    Entry {
        id: file.id.unwrap_or_default(),
        is_hidden: file.has(HIDDEN),
        is_pending: file.named.is_pending,
        item: Item {
            path: folder.join(&listed.name).display().to_string(),
            name: file.named.name().to_owned(),
            marks: Vec::new(),
            is_folder: listed.is_folder(),
            size: listed.size,
            modified: seconds(listed.modified),
        },
    }
}

/// From Windows' first year to the one that seconds are counted from.
const FROM_1601_TO_1970: u64 = 11_644_473_600;
/// Windows counts dates in steps of a tenth of a microsecond.
const IN_A_SECOND: u64 = 10_000_000;

/// Windows' own steps since 1601 as seconds since 1970, or 0 for a date outside of that.
pub fn seconds(windows: u64) -> u32 {
    let seconds = (windows / IN_A_SECOND).checked_sub(FROM_1601_TO_1970);
    seconds
        .and_then(|seconds| seconds.try_into().ok())
        .unwrap_or(0)
}

/// The other way around.
pub fn windows_date(seconds: u32) -> u64 {
    (u64::from(seconds) + FROM_1601_TO_1970) * IN_A_SECOND
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::AllBut;

    fn file(name: &str, size: u64, modified: u64) -> Named {
        Named {
            listed: Listed {
                name: name.into(),
                attributes: if name.ends_with('/') { 0x10 } else { 0 },
                is_link: false,
                size,
                modified,
            },
            shown: None,
            in_system_folder: false,
            is_going: false,
            is_pending: false,
        }
    }

    fn with(attributes: u32, name: &str) -> Named {
        let mut file = file(name, 0, 0);
        file.listed.attributes = attributes;
        file
    }

    fn list(arrangement: Arrangement, files: Vec<Named>) -> List {
        let mut list = List::new(arrangement);
        list.update(files);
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
        let start = || vec![file("a", 1, 1), file("b", 1, 1), file("d", 1, 1)];
        let mut list = list(sorted(Column::Name, false), start());
        let row = |id, name: &str| (id, name.to_owned());
        assert_eq!(rows(&list), [row(1, "a"), row(2, "b"), row(3, "d")]);
        assert_eq!(list.update(start()), None);

        // One is gone, one is new and one has grown
        let now = vec![file("a", 1, 1), file("c", 1, 1), file("d", 2, 2)];
        assert_eq!(list.update(now), Some(vec![2]));
        assert_eq!(rows(&list), [row(1, "a"), row(4, "c"), row(3, "d")]);
        assert_eq!(list.places(&[3, 2, 1]), [Some(2), None, Some(0)]);
        assert_eq!(list.newest(), 4);

        assert!(list.arrange(sorted(Column::Name, true)).is_empty());
        assert_eq!(rows(&list), [row(3, "d"), row(4, "c"), row(1, "a")]);
        // The same name again is another file, and may not be selected because the first one was
        list.update(start());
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
    fn rows_are_found_by_the_names_of_their_files() {
        let files = ["c", "a", "b", ".git"].map(|name| file(name, 0, 0));
        let mut list = list(sorted(Column::Name, false), files.to_vec());
        let names = ["c", "missing", "a", "B"].map(str::to_owned);
        assert_eq!(list.find(&names), [(2, 1), (1, 3)]);
        list.mark(|file| file.is_going = file.name() == "a");
        assert_eq!(list.find(&names), [(1, 2)]);
        assert_eq!((list.left_out(), list.mark(|_| ())), (0, None));
    }

    /// The way the window selects all files, and then takes every second one out again.
    #[test]
    fn a_hundred_thousand_rows_can_be_chosen() {
        let files = (0..100_000).map(|number| file(&format!("{number}"), 0, 0));
        let list = list(sorted(Column::Name, true), files.collect());
        let chosen = |ids: &[u32], all: Option<(u32, Vec<u32>)>| {
            let ids = ids.to_vec();
            let all = all.map(|(until, except)| AllBut { until, except });
            let rows = Rows { list: 1, ids, all };
            let chosen = list.chosen(Path::new(r"C:\a"), &rows).into_iter();
            let paths: Vec<String> = chosen.map(|file| file.path.display().to_string()).collect();
            let first = list.chosen_rows(Path::new(r"C:\a"), &rows, 2).into_iter();
            let first: Vec<String> = first.map(|row| row.item.path).collect();
            assert_eq!(first, paths[..first.len()]);
            (paths, first.len())
        };
        let (even, _) = chosen(&[], Some((100_000, (1..=100_000).step_by(2).collect())));
        assert_eq!(even.len(), 50_000);
        assert_eq!([&*even[0], &*even[1]], [r"C:\a\99999", r"C:\a\99997"]);
        // A file that came after Ctrl+A is only selected when somebody clicked on it
        let (some, _) = chosen(&[3, 5, 100_001], Some((2, vec![1])));
        assert_eq!(some, [r"C:\a\4", r"C:\a\2", r"C:\a\1"]);
        assert_eq!(chosen(&[], None), (vec![], 0));
    }

    #[test]
    fn folders_are_shown_and_sorted_by_what_windows_calls_them() {
        let mut files = vec![file("Documents", 0, 0), file("Music", 0, 0)];
        let mut list = list(sorted(Column::Name, false), files.clone());
        assert_eq!(names(&list), ["Documents", "Music"]);
        // Windows takes a moment to say these names, so they can come later than the files
        files[0].shown = Some("Zebra".into());
        assert_eq!(list.update(files), Some(vec![]));
        assert_eq!(names(&list), ["Music", "Zebra"]);
        let row = list.rows(Path::new(r"C:\a"), 1, 9).remove(0);
        assert_eq!((row.id, &*row.item.path), (1, r"C:\a\Documents"));
        assert_eq!(list.starting_with("ze", 0), Some(1));
    }

    #[test]
    fn results_stay_where_they_are_while_others_come_and_go() {
        let new = |name| file(name, 0, 0);
        let system = |name| Named {
            in_system_folder: true,
            ..new(name)
        };
        let best = sorted(Column::Best, false);
        let best = Arrangement {
            folders_first: false,
            ..best
        };
        let mut list = list(best, vec![new("d"), new("b/"), new("c"), system("a")]);
        assert_eq!(names(&list), ["d", "b/", "c", "a"]);

        // Somebody has just saved "c", so a new search finds it first
        let now = || {
            let changed = file("c", 7, 7);
            let system = [system("new 3"), system("a"), system("new 4")];
            let found = [changed, new("new 1"), new("d"), new("b/"), new("new 2")];
            [&found[..], &system].concat()
        };
        assert_eq!(list.update(now()), Some(vec![]));
        let order = ["new 1", "d", "b/", "c", "new 2", "new 3", "a", "new 4"];
        assert_eq!(names(&list), order);
        assert_eq!(list.update(now()), None);
        assert_eq!(names(&list), order);
        let without = now().into_iter().filter(|file| file.name() != "d");
        assert_eq!(list.update(without.collect()), Some(vec![1]));
        assert_eq!(names(&list)[..3], ["new 1", "b/", "c"]);

        // System folders stay below the rest, whatever the list is sorted by
        list.arrange(sorted(Column::Size, true));
        let by_size = ["b/", "c", "new 1", "new 2", "a", "new 3", "new 4"];
        assert_eq!(names(&list), by_size);
        list.arrange(best);
        assert_eq!(names(&list)[..3], ["new 1", "b/", "c"]);
    }

    #[test]
    fn dates_outside_of_what_fits_are_left_out() {
        assert_eq!(seconds(134_434_296_000_000_000), 1_798_956_000);
        assert_eq!(windows_date(1_798_956_000), 134_434_296_000_000_000);
        assert_eq!([seconds(0), seconds(u64::MAX)], [0, 0]);
        assert_eq!(seconds(windows_date(0)), 0);
    }
}
