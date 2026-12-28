//! All drives together, as one list of names.

use std::ops::Range;

use klarsyn_core::{Hits, Index, Query, Row};
use klarsyn_protocol::{State, Status};

use crate::drive::Drive;

pub type Rows = Vec<Option<Row>>;

/// Finds names, and gives back everything that was found with the first rows of it. `None` when
/// `is_old` says that nobody waits for the answer any more.
pub fn search(
    drives: &[Drive],
    query: &Query,
    first: usize,
    is_old: impl Fn() -> bool + Sync,
) -> Option<(Hits, Rows)> {
    loop {
        let mut hits = with_indexes(drives, |indexes| {
            klarsyn_core::search(indexes, query, &is_old)
        })?;
        // The entries can get other numbers right after the search
        if let Some(rows) = first_rows(drives, &mut hits, first) {
            return Some((hits, rows));
        }
    }
}

/// A new date can change the order, and bring in other rows with an old date.
fn first_rows(drives: &[Drive], hits: &mut Hits, first: usize) -> Option<Rows> {
    for _ in 0..3 {
        let rows = with_indexes(drives, |indexes| hits.rows(indexes, 0..first))?;
        if !read_old_details(drives, &rows) {
            return Some(rows);
        }
        with_indexes(drives, |indexes| hits.sort_again(indexes, first));
    }
    with_indexes(drives, |indexes| hits.rows(indexes, 0..first))
}

/// More rows of an earlier search. They stay where they are, also when a date is newer by now,
/// because whoever scrolls would miss a row that moves. `None` when the list can't be used any more.
pub fn rows(drives: &[Drive], hits: &mut Hits, wanted: Range<usize>) -> Option<Rows> {
    let rows = with_indexes(drives, |indexes| hits.rows(indexes, wanted.clone()))?;
    if !read_old_details(drives, &rows) {
        return Some(rows);
    }
    with_indexes(drives, |indexes| hits.rows(indexes, wanted))
}

pub fn status(drives: &[Drive]) -> Status {
    let states: Vec<State> = drives.iter().map(Drive::state).collect();
    Status {
        names: drives.iter().map(|drive| drive.index().len()).sum(),
        state: together(&states),
    }
}

/// The index is only as complete as its worst drive.
fn together(states: &[State]) -> State {
    let mut percent = 0;
    let mut changes = 0;
    for state in states {
        match state {
            State::Failed(_) => return state.clone(),
            State::Building(done) => percent += usize::from(*done),
            State::CatchingUp(more) => {
                changes += more;
                percent += 100;
            }
            State::UpToDate => percent += 100,
        }
    }
    if states
        .iter()
        .any(|state| matches!(state, State::Building(_)))
    {
        State::Building((percent / states.len()) as u8)
    } else if changes > 0 {
        State::CatchingUp(changes)
    } else {
        State::UpToDate
    }
}

fn with_indexes<T>(drives: &[Drive], work: impl FnOnce(&[&Index]) -> T) -> T {
    let locked: Vec<_> = drives.iter().map(Drive::index).collect();
    let indexes: Vec<&Index> = locked.iter().map(|index| &**index).collect();
    work(&indexes)
}

fn read_old_details(drives: &[Drive], rows: &Rows) -> bool {
    let mut any = false;
    for (number, drive) in drives.iter().enumerate() {
        let rows = rows.iter().flatten().filter(|row| row.drive == number);
        any |= drive.read_old_details(rows);
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_is_that_of_the_worst_drive() {
        use State as S;
        assert_eq!(together(&[S::UpToDate, S::UpToDate]), S::UpToDate);
        let behind = [S::CatchingUp(3), S::UpToDate, S::CatchingUp(4)];
        assert_eq!(together(&behind), S::CatchingUp(7));
        let building = [S::CatchingUp(3), S::Building(50)];
        assert_eq!(together(&building), S::Building(75));
        assert_eq!(together(&[S::Building(100)]), S::Building(100));
        let failed = [S::Building(1), S::Failed("D:".into()), S::UpToDate];
        assert_eq!(together(&failed), S::Failed("D:".into()));
        assert_eq!(together(&[]), S::UpToDate);
    }
}
