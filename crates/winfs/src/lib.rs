//! Everything in the app that calls Windows.

mod service;
mod shell;

pub use service::{connect_to_service, start_service};
pub use shell::{OpenError, ShownFolder, open, show_in_folder, shown_folders};
