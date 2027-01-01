//! Windows' file engine with admin rights. Windows starts it in a process of its own, after it has
//! asked whoever is at the screen. This program never has those rights itself.
//!
//! The engine can also ask by itself, in the middle of its work. Then it reports files as refused
//! that it has done, mixes them up, and leaves some out. Section 12 of `INSTRUCTIONS.md` has more.

use std::io;

use windows::{
    Win32::{
        Foundation::E_POINTER,
        System::Com::{
            BIND_OPTS3, CLSCTX_LOCAL_SERVER, CO_MTA_USAGE_COOKIE, CoDecrementMTAUsage, CoGetObject,
            CoIncrementMTAUsage, IClassFactory,
        },
        UI::Shell::IFileOperation,
    },
    core::{HSTRING, Result as Answer},
};

use crate::{engine::owner, shell::on_shared_thread};

/// `FileOperation`, and what makes Windows ask.
const WITH_RIGHTS: &str = "Elevation:Administrator!clsid:{3AD05575-8857-4850-9277-11B85BDB8E09}";

/// Whether a job may use admin rights. Windows asks once for all of its steps.
#[derive(Debug, Default)]
pub(crate) enum Admin {
    #[default]
    NotAsked,
    Refused,
    Given(Engines),
}

impl Admin {
    /// The engines with admin rights. The first time, this waits until somebody has answered.
    pub fn engines(&mut self) -> Option<&Engines> {
        if matches!(self, Self::NotAsked) && may_ask() {
            *self = Engines::ask().map_or(Self::Refused, Self::Given);
        }
        match self {
            Self::Given(engines) => Some(engines),
            _ => None,
        }
    }
}

/// Only a finished build asks, because all others only work in the sandbox.
fn may_ask() -> bool {
    #[cfg(test)]
    if tests::SOMEBODY_ANSWERS.load(std::sync::atomic::Ordering::Relaxed) {
        return true;
    }
    cfg!(feature = "real-files")
}

/// Makes Windows' file engines in another process. All of these belong to one answer.
#[derive(Debug)]
pub(crate) struct Engines {
    /// Only for threads of `on_shared_thread`. It is there until `drop`.
    factory: Option<IClassFactory>,
    /// Keeps what those threads share, also while there is none of them.
    shared: CO_MTA_USAGE_COOKIE,
}

// SAFETY: threads of `on_shared_thread` may all use what one of them has got, and no other thread
// touches it.
unsafe impl Send for Engines {}
// SAFETY: as above.
unsafe impl Sync for Engines {}

impl Engines {
    fn ask() -> io::Result<Self> {
        Self::start(|| {
            let mut options = BIND_OPTS3::default();
            options.Base.Base.cbStruct = size_of::<BIND_OPTS3>() as u32;
            options.Base.dwClassContext = CLSCTX_LOCAL_SERVER.0;
            options.hwnd = owner();
            // SAFETY: the name ends with a zero, and `options` says how large it is.
            unsafe {
                CoGetObject(
                    &HSTRING::from(WITH_RIGHTS),
                    Some((&raw const options).cast()),
                )
            }
        })
    }

    fn start(get: impl FnOnce() -> Answer<IClassFactory> + Send) -> io::Result<Self> {
        on_shared_thread(|| {
            let mut engines = Self {
                factory: None,
                // SAFETY: `drop` gives it back.
                shared: unsafe { CoIncrementMTAUsage()? },
            };
            engines.factory = Some(get()?);
            Ok(engines)
        })
    }

    /// Only for a thread of `on_shared_thread`, and so is the engine.
    pub fn engine(&self) -> Answer<IFileOperation> {
        let factory = self.factory.as_ref().ok_or(E_POINTER)?;
        // SAFETY: this thread may use it, and the engine is new.
        unsafe { factory.CreateInstance(None) }
    }

    fn let_go(&mut self) {
        self.factory = None;
    }
}

impl Drop for Engines {
    fn drop(&mut self) {
        let _ = on_shared_thread(|| {
            self.let_go();
            Ok(())
        });
        // SAFETY: it is the one from `start`, and nobody uses what it has kept any more.
        let _ = unsafe { CoDecrementMTAUsage(self.shared) };
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{
        fs,
        path::PathBuf,
        sync::atomic::{AtomicBool, Ordering::Relaxed},
    };

    use windows::Win32::{System::Com::CoGetClassObject, UI::Shell::FileOperation};

    use super::*;
    use crate::{
        Contents, FileError, Progress, check_for_bin, copy_files, delete_files, make_folder,
        move_files, recycle, restore, sandbox, testing::*,
    };

    /// Or every other test that is refused something would ask whoever is at the screen.
    pub(super) static SOMEBODY_ANSWERS: AtomicBool = AtomicBool::new(false);

    impl Engines {
        /// The same without admin rights, so nobody is asked.
        pub(crate) fn without_rights() -> Self {
            // SAFETY: this only asks for the factory.
            let get = || unsafe { CoGetClassObject(&FileOperation, CLSCTX_LOCAL_SERVER, None) };
            Self::start(get).unwrap()
        }
    }

    /// Run this one alone: `cargo test -p klarsyn-winfs -- --ignored --nocapture admin_rights`
    #[test]
    #[ignore = "Windows asks for admin rights three times, and somebody must say yes, yes and no"]
    fn what_needs_admin_rights_is_done_and_told() {
        let folder = sandbox("admin rights");
        let (safe, free) = (folder.join("safe"), folder.join("free"));
        for name in ["out 1", "out 2", "gone 1", "gone 2", "bin 1", "bin 2"] {
            write(&safe.join(name), name);
        }
        for name in ["copy 1", "copy 2", r"folder\inner", "in 1", "in 2"] {
            write(&free.join(name), name);
        }
        let _protected = protect(&safe);
        if fs::write(safe.join("test"), "").is_ok() {
            println!("This process has admin rights already, so nobody is asked");
            return;
        }
        SOMEBODY_ANSWERS.store(true, Relaxed);

        println!("-- A new folder. Say YES");
        assert_eq!(make_folder(&safe.join("new")).unwrap(), safe.join("new"));
        assert!(is_there(&safe.join("new")));

        println!("-- Everything else in one job, so Windows only asks once. Say YES");
        let progress = Progress::default();
        let arrive = |from: &PathBuf, to: &PathBuf, names: &[&str], is_move: bool| {
            let files = names.iter().map(|name| (from.join(name), to.join(name)));
            let files: Vec<_> = files.collect();
            let arrived = match is_move {
                true => move_files(&files, &progress),
                false => copy_files(&files, &progress),
            };
            for ((from, to), arrived) in files.iter().zip(arrived) {
                let arrived = arrived.unwrap();
                assert!(arrived.to == *to && arrived.left_out.is_empty());
                assert!(is_there(to) && is_there(from) != is_move, "{to:?}");
            }
        };
        arrive(&free, &safe, &["copy 1", "copy 2", "folder"], false);
        arrive(&free, &safe, &["in 1", "in 2"], true);
        arrive(&safe, &free, &["out 1", "out 2"], true);
        assert_eq!(read(&safe.join("folder").join("inner")), r"folder\inner");
        let gone = ["gone 1", "gone 2"].map(|name| safe.join(name));
        let seen = gone
            .iter()
            .map(|path| Contents::of(path, &progress).unwrap());
        let deleted = delete_files(seen.collect(), &progress);
        assert!(deleted.iter().all(Result::is_ok), "{deleted:?}");
        assert!(!gone.iter().any(|path| is_there(path)));

        let binned = ["bin 1", "bin 2"].map(|name| safe.join(name));
        let fitting = check_for_bin(binned.to_vec(), &progress).fitting;
        let done = recycle(fitting, &progress);
        assert!(!binned.iter().any(|path| is_there(path)));
        let back = done.into_iter().map(|(path, bin)| (bin.unwrap(), path));
        let back = restore(back.collect(), &progress);
        assert!(back.iter().all(Result::is_ok), "{back:?}");
        assert_eq!(read(&binned[0]) + &read(&binned[1]), "bin 1bin 2");

        println!("-- Two more. Say NO, and nothing may ask again after that");
        let progress = Progress::default();
        let files =
            ["copy 1", "copy 2"].map(|name| (free.join(name), safe.join(format!("no {name}"))));
        for _ in 0..2 {
            let copied = copy_files(&files, &progress);
            let is_no = |done: &Result<_, _>| matches!(done, Err(FileError::Forbidden));
            assert!(copied.iter().all(is_no), "{copied:?}");
            assert!(!files.iter().any(|(_, to)| is_there(to)));
        }
        SOMEBODY_ANSWERS.store(false, Relaxed);
        println!("-- All of it is right");
    }
}
