//! Finding files by name: folding, queries, the name index and the order of the results.
//! Nothing in here calls Windows, so all of it can be tested anywhere.
#![forbid(unsafe_code)]

mod fold;
mod index;
mod names;
mod query;
mod save;
mod search;

pub use fold::{ascii_spellings, fold_name};
pub use index::{Details, Full, Index, Name, Position, ROOT, is_in_system_folder, record_number};
pub use names::{is_allowed, next_name};
pub use query::Query;
pub use save::LoadError;
pub use search::{Hits, Results, Row, search};
