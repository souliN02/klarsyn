//! Everything in the app that calls Windows.

pub mod clipboard;
mod drag;
mod drives;
mod engine;
mod error;
mod files;
mod folder;
mod icons;
mod look;
mod sandbox;
mod service;
mod shell;
#[cfg(test)]
mod testing;

pub use drag::{Aim, Dragged, Effect, Landing, Outgoing};
pub use drives::{Drive, drives};
pub use engine::{Binned, Moved, move_files, recycle, restore, set_owner};
pub use error::FileError;
pub use files::{LeftOut, Progress, copy, delete, make_file, make_folder, remove_empty, rename};
pub use folder::{Listed, as_written, details, folder_date, read_folder, sort_key};
pub use icons::{icon_of_file, icon_of_type};
pub use look::{Checked, Fitting, Measured, NoBin, check_for_bin, is_same_drive, measure};
pub use service::{connect_to_service, start_service};
pub use shell::{
    OpenError, ShownFolder, explorer_shows_hidden_files, has_code, open, open_code,
    open_in_explorer, open_terminal, open_with, show_properties, shown_folders, usual_folders,
};

#[cfg(test)]
use testing::sandbox;
