//! The rules in section 6 of INSTRUCTIONS.md.
// Clippy's own exception for tests skips the helper functions in this file
#![allow(clippy::unwrap_used)]

use klarsyn_core::{Details, Index, Position, Query, ROOT, Results};

const FOLDER: u32 = 0x10;

/// A drive with these paths on it. A path that ends in `\` is a folder, and folders come before
/// what is in them. Each file is newer than the one before it.
fn drive(paths: &[&str]) -> Index {
    let mut index = Index::new("C:");
    let mut folders = vec![(String::new(), ROOT)];
    for (number, path) in paths.iter().enumerate() {
        let id = 1 << 48 | (number as u64 + 100);
        let bare = path.trim_end_matches('\\');
        let (parent, name) = bare.rsplit_once('\\').unwrap_or(("", bare));
        let parent = folders.iter().find(|(path, _)| path == parent).unwrap().1;
        let is_folder = bare != *path;
        if is_folder {
            folders.push((bare.to_owned(), id));
        }
        let attributes = if is_folder { FOLDER } else { 0 };
        let details = Details {
            modified: number as u32,
            attributes,
            ..Details::default()
        };
        index.add(id, parent, name, details).unwrap();
    }
    index
}

fn paths(results: &Results) -> Vec<&str> {
    results
        .rows
        .iter()
        .map(|row| row.path.strip_prefix("C:\\").unwrap())
        .collect()
}

#[track_caller]
fn finds(index: &Index, typed: &str, expected: &[&str]) {
    let results = index.search(&Query::parse(typed), 100);
    let mut found = paths(&results);
    found.sort_unstable();
    let mut expected = expected.to_vec();
    expected.sort_unstable();
    assert_eq!(found, expected, "typed: {typed}");
    assert_eq!(results.total, expected.len(), "total for: {typed}");
}

#[track_caller]
fn finds_in_order(index: &Index, typed: &str, expected: &[&str]) {
    let results = index.search(&Query::parse(typed), 100);
    assert_eq!(paths(&results), expected, "typed: {typed}");
}

#[test]
fn the_test_table() {
    // One "Å" is written as "A" plus a ring
    let index = drive(&[
        "Budget 2026.xlsx",
        "husholdningsbudget.csv",
        "Gammelt BUDGET.pdf",
        "Køkken.pdf",
        "Køkken på café.txt",
        "cafe.txt",
        "Århus.docx",
        "A\u{30a}rhus rejse.md",
        "aarhus.docx",
        "rapport-2026_final(2).docx",
        "uge 2.md",
        "Uge 10.md",
    ]);
    let rejse = "A\u{30a}rhus rejse.md";

    finds(
        &index,
        "budget",
        &[
            "Budget 2026.xlsx",
            "husholdningsbudget.csv",
            "Gammelt BUDGET.pdf",
        ],
    );
    for typed in ["kokken", "koekken", "KØK"] {
        finds(&index, typed, &["Køkken.pdf", "Køkken på café.txt"]);
    }
    finds(&index, "køkken cafe", &["Køkken på café.txt"]);
    finds(&index, "cafe", &["Køkken på café.txt", "cafe.txt"]);
    finds(&index, "café", &["Køkken på café.txt"]);
    for typed in ["århus", "a\u{30a}rhus"] {
        finds(&index, typed, &["Århus.docx", rejse]);
    }
    for typed in ["aarhus", "arhus"] {
        finds(&index, typed, &["Århus.docx", rejse, "aarhus.docx"]);
    }
    for typed in ["final rapport", "-2026_", "(2)"] {
        finds(&index, typed, &["rapport-2026_final(2).docx"]);
    }
    finds(&index, "*.pdf", &["Gammelt BUDGET.pdf", "Køkken.pdf"]);
    finds(&index, "uge ?.md", &["uge 2.md", "Uge 10.md"]);
    finds(&index, "\"uge ?.md\"", &["uge 2.md"]);
}

#[test]
fn filters() {
    let index = drive(&[
        "School\\",
        "School\\old notes.pdf",
        "School\\notes.PDF",
        "School\\notes.docx",
        "School\\pdf.pdf\\",
        "Work\\",
        "Work\\School\\",
        "Work\\School\\plan.txt",
        "Work\\Old School\\",
        "Work\\Old School\\plan.txt",
        ".gitignore",
    ]);

    let pdfs = ["School\\old notes.pdf", "School\\notes.PDF"];
    finds(&index, "ext:pdf", &pdfs);
    finds(
        &index,
        "EXT:.pdf,,docx",
        &[pdfs[0], pdfs[1], "School\\notes.docx"],
    );
    finds(&index, "ext:gitignore", &[".gitignore"]);
    finds(
        &index,
        "notes not:old",
        &["School\\notes.PDF", "School\\notes.docx"],
    );
    finds(
        &index,
        "notes not:\"old n\" not:doc",
        &["School\\notes.PDF"],
    );
    finds(&index, "kind:folder pdf", &["School\\pdf.pdf"]);
    finds(
        &index,
        "kind:file plan",
        &["Work\\School\\plan.txt", "Work\\Old School\\plan.txt"],
    );

    // A full path is one folder, and a name is every folder that is called exactly that
    finds(
        &index,
        "in:\"C:\\Work\\School\"",
        &["Work\\School\\plan.txt"],
    );
    finds(&index, "in:c:/work/old", &[]);
    finds(&index, "in:School plan", &["Work\\School\\plan.txt"]);
    finds(
        &index,
        "in:\"Work/Old School/\"",
        &["Work\\Old School\\plan.txt"],
    );
    assert_eq!(index.search(&Query::parse("in:C:\\"), 0).total, index.len());

    // Other words before a colon are text, and no name has a colon
    finds(&index, "kind:pdf", &[]);
    finds(&index, "notes:pdf", &[]);
    // A filter that is still being typed doesn't hide anything
    finds(&index, "docx ext: in: not: kind:", &["School\\notes.docx"]);
    for nothing in ["", "  ", "\"\"", "ext:", "ext:.,"] {
        assert!(Query::parse(nothing).is_empty(), "typed: {nothing}");
        finds(&index, nothing, &[]);
    }
}

#[test]
fn a_part_with_a_backslash_looks_at_the_whole_path() {
    let index = drive(&[
        "Skole\\",
        "Skole\\Køkken\\",
        "Skole\\Køkken\\plan.txt",
        "Skole\\Køkkenplan\\",
        "Skole\\Køkkenplan\\a.md",
        "Højskole\\",
        "Højskole\\køkken.txt",
        "plan.txt",
    ]);

    for typed in ["skole\\kok", "SKOLE/koekken", "skole\\*k?n"] {
        let expected = [
            "Skole\\Køkken",
            "Skole\\Køkken\\plan.txt",
            "Skole\\Køkkenplan",
            "Skole\\Køkkenplan\\a.md",
            "Højskole\\køkken.txt",
        ];
        finds(&index, typed, &expected);
    }
    finds(&index, "skole\\køkken\\", &["Skole\\Køkken\\plan.txt"]);
    finds(&index, "c:\\skole\\ plan.txt", &["Skole\\Køkken\\plan.txt"]);
    finds(&index, "plan not:skole\\", &["plan.txt"]);
    finds(&index, "køkken\\*.md", &[]);
    finds(&index, "skole\\*.md", &["Skole\\Køkkenplan\\a.md"]);
    // A wildcard can stand for a backslash too
    let below = ["Skole\\Køkken\\plan.txt", "Skole\\Køkkenplan\\a.md"];
    finds(&index, "\\skole\\*\\", &below);
    finds(&index, "\\skole?k*\\", &below);
    finds(&index, "\\skole\\kokken??lan", &below[..1]);
    assert_eq!(index.search(&Query::parse("\\"), 0).total, index.len());
}

#[test]
fn the_order_of_the_results() {
    let index = drive(&[
        "Windows\\",
        "Windows\\report.dll",
        "Windows\\Report\\",
        "myreport.txt",
        "Old report.txt",
        "report 1.txt",
        "report 2.txt",
        "report.txt",
        "site\\",
        "site\\node_modules\\",
        "site\\node_modules\\report\\",
        "site\\node_modules\\report\\my report.js",
        "site\\node_modules\\report\\report-a.js",
        "site\\Windows\\",
        "site\\Windows\\a report.txt",
    ]);
    let expected = [
        // Exactly that, wherever it is, and the newest first
        "site\\node_modules\\report",
        "report.txt",
        "Windows\\Report",
        "Windows\\report.dll",
        // The name starts with it, then a word, then anywhere
        "report 2.txt",
        "report 1.txt",
        "site\\Windows\\a report.txt", // only at the top is this a system folder
        "Old report.txt",
        "myreport.txt",
        // The same again in system folders
        "site\\node_modules\\report\\report-a.js",
        "site\\node_modules\\report\\my report.js",
    ];
    finds_in_order(&index, "report", &expected);

    let results = index.search(&Query::parse("report"), 3);
    assert_eq!(paths(&results), expected[..3]);
    assert_eq!((results.total, results.in_system_folders), (11, 2));
    let all = index.search(&Query::parse("report"), 100);
    let last: Vec<bool> = all.rows.iter().map(|row| row.in_system_folder).collect();
    assert_eq!(last, [vec![false; 9], vec![true; 2]].concat());

    // ".pdf" doesn't start a word, also not after a bracket, so only the date counts
    let index = drive(&["a (1).pdf", "b.pdf", ".pdf notes.txt", "c (2).pdf", "d.PDF"]);
    let newest = ["d.PDF", "c (2).pdf", "b.pdf", "a (1).pdf"];
    finds_in_order(&index, "*.pdf not:notes", &newest);
    finds_in_order(&index, ".pdf not:notes", &newest);
    finds_in_order(&index, ".pdf", &[&[".pdf notes.txt"], &newest[..]].concat());

    // A later word can start with it, and so can only a plain-letter spelling
    let index = drive(&[
        "husbudget budget.csv",
        "husbudget.csv",
        "Køkken.pdf",
        "Mit køkken.pdf",
    ]);
    finds_in_order(&index, "budget", &["husbudget budget.csv", "husbudget.csv"]);
    finds_in_order(&index, "kokken", &["Køkken.pdf", "Mit køkken.pdf"]);
    finds_in_order(&index, "ko", &["Køkken.pdf", "Mit køkken.pdf"]);
}

#[test]
fn renaming_a_folder_moves_everything_in_it() {
    let mut index = drive(&["a\\", "a\\b\\", "a\\b\\note.txt", "other\\"]);
    let id = |index: &Index, name: &str| index.names().find(|n| n.name == name).unwrap().id;
    let (a, b) = (id(&index, "a"), id(&index, "b"));
    let folder = Details {
        attributes: FOLDER,
        ..Details::default()
    };
    finds(&index, "note", &["a\\b\\note.txt"]);

    index
        .set_names(a, &[(ROOT, "node_modules")], folder)
        .unwrap();
    finds(&index, "note", &["node_modules\\b\\note.txt"]);
    assert_eq!(index.search(&Query::parse("not"), 9).in_system_folders, 1);

    index
        .set_names(b, &[(id(&index, "other"), "b")], folder)
        .unwrap();
    finds(&index, "note", &["other\\b\\note.txt"]);
    assert_eq!(index.search(&Query::parse("not"), 9).in_system_folders, 0);

    // Windows moves some deleted folders to a place that isn't in the index
    index
        .set_names(b, &[(11, "02BD0000000002033008E7C5")], folder)
        .unwrap();
    finds(&index, "note", &[]);
    index.remove(b);
    finds(&index, "b", &[]);
}

#[test]
fn a_file_with_several_names_is_found_by_each() {
    let mut index = drive(&["a\\", "b\\", "a\\first.txt"]);
    let folders: Vec<u64> = index.names().map(|name| name.id).collect();
    let (a, b, file) = (folders[0], folders[1], folders[2]);
    index
        .add(file, b, "Second.txt", Details::default())
        .unwrap();
    finds(&index, ".txt", &["a\\first.txt", "b\\Second.txt"]);
    assert_eq!(index.names_of(file).count(), 2);

    let details = Details {
        size: 7,
        modified: 9,
        attributes: 0,
        old: true,
    };
    index.set_details(file, details);
    let rows = index.search(&Query::parse(".txt"), 9).rows;
    assert!(rows.iter().all(|row| row.details == details));

    index
        .set_names(file, &[(b, "Second.txt"), (a, "third.txt")], details)
        .unwrap();
    finds(&index, ".txt", &["a\\third.txt", "b\\Second.txt"]);
    index.remove(file);
    finds(&index, ".txt", &[]);
    assert_eq!(index.len(), 2);

    // The place in the file table was used again, so the old file must be gone
    index
        .add(1 << 48 | 500, a, "old.txt", Details::default())
        .unwrap();
    index
        .add(2 << 48 | 500, a, "new.txt", Details::default())
        .unwrap();
    finds(&index, ".txt", &["a\\new.txt"]);
}

#[test]
fn folders_that_hold_each_other_do_not_hang() {
    let mut index = drive(&["a\\", "b\\", "a\\note.txt"]);
    let ids: Vec<u64> = index.names().map(|name| name.id).collect();
    let folder = Details {
        attributes: FOLDER,
        ..Details::default()
    };
    index.set_names(ids[0], &[(ids[1], "a")], folder).unwrap();
    index.set_names(ids[1], &[(ids[0], "b")], folder).unwrap();
    for typed in ["note", "in:a", "a\\note"] {
        finds(&index, typed, &[]);
    }
}

#[test]
fn a_saved_index_comes_back_the_same() {
    let mut index = drive(&[
        "Køkken\\",
        "Køkken\\Ærø.txt",
        "Køkken\\old.txt",
        "plain.txt",
    ]);
    let old = index
        .names()
        .find(|name| name.name == "old.txt")
        .unwrap()
        .id;
    index.position = Position { log: 7, at: -3 };
    index.set_details(
        old,
        Details {
            size: 1 << 40,
            modified: 5,
            attributes: 2,
            old: true,
        },
    );
    let mut file = Vec::new();
    index.save(&mut file).unwrap();

    let length = file.len() as u64;
    let mut loaded = Index::load(&*file, length).unwrap();
    assert_eq!(loaded.position, index.position);
    assert!(loaded.names().eq(index.names()));
    assert_eq!(loaded.details(old), index.details(old));
    finds(&loaded, "aero", &["Køkken\\Ærø.txt"]);
    loaded.remove(old);
    finds(&loaded, "old", &[]);

    // One wrong bit anywhere, or a missing end, and the file is refused
    for at in 0..file.len() {
        file[at] ^= 1;
        assert!(Index::load(&*file, length).is_err(), "byte {at}");
        file[at] ^= 1;
    }
    assert!(Index::load(&file[..file.len() - 1], length - 1).is_err());
    assert!(Index::load(&*file, length).is_ok());
}
