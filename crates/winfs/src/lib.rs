//! Everything in the app that calls Windows.

mod drives;
mod folder;
mod icons;
mod service;
mod shell;

pub use drives::{Drive, drives};
pub use folder::{Listed, as_written, folder_date, read_folder, sort_key};
pub use icons::{icon_of_file, icon_of_type};
pub use service::{connect_to_service, start_service};
pub use shell::{
    OpenError, ShownFolder, explorer_shows_hidden_files, open, open_in_explorer, shown_folders,
    usual_folders,
};

/// An empty folder in the only place where tests may write.
#[cfg(test)]
fn sandbox(name: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join("klarsyn-sandbox").join(name);
    let long = folder::exactly(&path);
    let _ = std::fs::remove_dir_all(&long);
    std::fs::create_dir_all(&long).unwrap();
    path
}
