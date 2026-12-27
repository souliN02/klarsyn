//! What each record in the drive's change log means for the index. This is the table in section 7
//! of INSTRUCTIONS.md.

use klarsyn_core::{Details, Full, Index, record_number};
use ntfs_reader::{FIRST_NORMAL_RECORD, Reason};

pub struct Change<'a> {
    pub id: u64,
    pub parent: u64,
    pub name: &'a str,
    pub reason: Reason,
    pub attributes: u32,
    /// Seconds since 1970.
    pub time: u32,
}

/// Puts one change in the index. Old changes may come again: the last one decides, so reading the
/// log from any earlier place ends with the same index. Gives back true when the log doesn't say
/// enough, and all names of the file must be read from the drive.
pub fn apply(index: &mut Index, change: &Change) -> Result<bool, Full> {
    let &Change {
        id,
        parent,
        name,
        reason,
        attributes,
        time,
    } = change;
    if record_number(id) < FIRST_NORMAL_RECORD {
        return Ok(false); // NTFS' own files
    }

    let names = Reason::FILE_CREATE | Reason::RENAME_NEW_NAME;
    let folder_changed =
        names | Reason::FILE_DELETE | Reason::RENAME_OLD_NAME | Reason::HARD_LINK_CHANGE;
    if reason.intersects(folder_changed)
        && let Some(folder) = index.details(parent)
    {
        index.set_details(
            parent,
            Details {
                modified: time,
                ..folder
            },
        );
    }

    // Tested first, because one record can say both created and deleted
    if reason.contains(Reason::FILE_DELETE | Reason::CLOSE) {
        index.remove(id);
        return Ok(false);
    }
    if reason.contains(Reason::RENAME_OLD_NAME) {
        return Ok(false); // the new name follows
    }

    let known = index.details(id);
    let data = Reason::DATA_OVERWRITE | Reason::DATA_EXTEND | Reason::DATA_TRUNCATION;
    let written = reason.intersects(data);
    let changed = written || reason.contains(Reason::BASIC_INFO_CHANGE);
    let details = Details {
        size: known.map_or(0, |known| known.size),
        modified: known
            .filter(|_| !written)
            .map_or(time, |known| known.modified),
        attributes,
        old: changed || known.is_none_or(|known| known.old),
    };
    let named = reason.intersects(names);
    let several = index.names_of(id).nth(1).is_some();
    if known.is_none() || named && !several {
        index.set_names(id, &[(parent, name)], details)?;
    } else {
        index.set_details(id, details);
    }

    // A file that the scan missed can have more names than the one in this record
    let missed = known.is_none() && !reason.contains(Reason::FILE_CREATE);
    Ok(missed || named && several || reason.contains(Reason::HARD_LINK_CHANGE))
}

#[cfg(test)]
mod tests {
    use klarsyn_core::{Query, ROOT};

    use super::*;

    const FOLDER: u64 = 1 << 48 | 40;
    const FILE: u64 = 1 << 48 | 50;

    fn change(id: u64, parent: u64, name: &str, reason: Reason, time: u32) -> Change<'_> {
        let attributes = if id == FOLDER { 0x10 } else { 0x20 };
        Change {
            id,
            parent,
            name,
            reason,
            attributes,
            time,
        }
    }

    fn found(index: &Index) -> Vec<String> {
        let rows = index.search(&Query::parse("?"), 100).rows;
        let mut paths: Vec<_> = rows.into_iter().map(|row| row.path).collect();
        paths.sort();
        paths
    }

    #[test]
    fn a_file_is_made_written_renamed_moved_and_deleted() {
        use Reason as R;
        let mut index = Index::new("C:");
        let steps = [
            (FOLDER, ROOT, "Folder", R::FILE_CREATE, &["C:\\Folder"][..]),
            // Found before the program that writes it has closed it
            (
                FILE,
                ROOT,
                "a.txt",
                R::FILE_CREATE,
                &["C:\\Folder", "C:\\a.txt"],
            ),
            (
                FILE,
                ROOT,
                "a.txt",
                R::DATA_EXTEND,
                &["C:\\Folder", "C:\\a.txt"],
            ),
            (
                FILE,
                ROOT,
                "a.txt",
                R::RENAME_OLD_NAME,
                &["C:\\Folder", "C:\\a.txt"],
            ),
            (
                FILE,
                FOLDER,
                "b.txt",
                R::RENAME_NEW_NAME,
                &["C:\\Folder", "C:\\Folder\\b.txt"],
            ),
            (
                FOLDER,
                ROOT,
                "New",
                R::RENAME_NEW_NAME,
                &["C:\\New", "C:\\New\\b.txt"],
            ),
            (
                FILE,
                FOLDER,
                "b.txt",
                R::FILE_DELETE | R::CLOSE,
                &["C:\\New"],
            ),
            // One record says all of it, and the file is gone
            (
                FILE,
                ROOT,
                "c.tmp",
                R::FILE_CREATE | R::FILE_DELETE | R::CLOSE,
                &["C:\\New"],
            ),
        ];
        // The whole log can be read again on top of the result, and that changes nothing
        for round in 0..2 {
            for (time, (id, parent, name, reason, expected)) in steps.iter().enumerate() {
                let change = change(*id, *parent, name, *reason, time as u32);
                assert!(!apply(&mut index, &change).unwrap());
                if round == 0 {
                    assert_eq!(found(&index), *expected, "{reason}");
                }
            }
            assert_eq!(found(&index), ["C:\\New"]);
        }
        assert_eq!(
            index.details(FOLDER).unwrap().modified,
            6,
            "when b.txt was deleted"
        );
    }

    #[test]
    fn sizes_and_dates_are_marked_as_old() {
        let mut index = Index::new("C:");
        let known = Details {
            size: 9,
            modified: 5,
            attributes: 0x20,
            old: false,
        };
        index.add(FILE, ROOT, "a.txt", known).unwrap();

        apply(&mut index, &change(FILE, ROOT, "a.txt", Reason::CLOSE, 7)).unwrap();
        assert_eq!(index.details(FILE), Some(known));
        apply(
            &mut index,
            &change(FILE, ROOT, "a.txt", Reason::BASIC_INFO_CHANGE, 8),
        )
        .unwrap();
        assert_eq!(index.details(FILE), Some(Details { old: true, ..known }));
        apply(
            &mut index,
            &change(FILE, ROOT, "a.txt", Reason::DATA_OVERWRITE, 9),
        )
        .unwrap();
        assert_eq!(
            index.details(FILE),
            Some(Details {
                old: true,
                modified: 9,
                ..known
            })
        );
    }

    #[test]
    fn the_drive_is_asked_when_the_log_does_not_say_enough() {
        let mut index = Index::new("C:");
        let mut ask = |name, reason| {
            let asked = apply(&mut index, &change(FILE, ROOT, name, reason, 1)).unwrap();
            (asked, found(&index))
        };
        // The scan missed this file, so it can have other names too
        assert_eq!(
            ask("a.txt", Reason::DATA_EXTEND),
            (true, vec!["C:\\a.txt".into()])
        );
        assert_eq!(
            ask("a.txt", Reason::DATA_EXTEND),
            (false, vec!["C:\\a.txt".into()])
        );
        assert!(ask("b.txt", Reason::HARD_LINK_CHANGE).0);

        // With two names, the log doesn't say which of them was changed
        index.add(FILE, ROOT, "b.txt", Details::default()).unwrap();
        for reason in [Reason::RENAME_NEW_NAME, Reason::FILE_CREATE] {
            assert!(apply(&mut index, &change(FILE, ROOT, "c.txt", reason, 1)).unwrap());
            assert_eq!(found(&index), ["C:\\a.txt", "C:\\b.txt"]);
        }
    }

    #[test]
    fn the_files_of_ntfs_itself_are_left_out() {
        let mut index = Index::new("C:");
        let quota = change(
            1 << 48 | 24,
            11 << 48 | 11,
            "$Quota",
            Reason::FILE_CREATE,
            1,
        );
        apply(&mut index, &quota).unwrap();
        apply(
            &mut index,
            &change(8 << 48 | 8, ROOT, "$BadClus", Reason::DATA_EXTEND, 1),
        )
        .unwrap();
        // Where Windows puts a file that is deleted while a program still uses it
        apply(
            &mut index,
            &change(FILE, ROOT, "a.txt", Reason::FILE_CREATE, 1),
        )
        .unwrap();
        let deleted = change(
            FILE,
            1 << 48 | 29,
            "02BD0000000002033008E7C5",
            Reason::RENAME_NEW_NAME,
            2,
        );
        apply(&mut index, &deleted).unwrap();
        assert_eq!(found(&index), [""; 0]);
    }
}
