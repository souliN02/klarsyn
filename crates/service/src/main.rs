//! The search service. So far it only has `console`, which scans `C:` and prints what that cost.

use std::{io, process::ExitCode, time::Instant};

use ntfs_reader::{MftScan, NtfsReaderError, Volume};
use windows::Win32::System::{
    ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
    Threading::GetCurrentProcess,
};

/// With a slash at the end, or as plain `C:`, Windows says "Access is denied" even to an admin.
const DRIVE: &str = r"\\.\C:";

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("Reading the drive needs admin rights. Start this with: npm run service:dev")]
    NotAdmin,
    #[error("The scan stopped: {0}")]
    Scan(NtfsReaderError),
    #[error("Windows didn't say how much memory was used: {0}")]
    Memory(#[from] windows::core::Error),
}

impl From<NtfsReaderError> for Error {
    fn from(error: NtfsReaderError) -> Self {
        match error {
            NtfsReaderError::AccessDenied => Self::NotAdmin,
            other => Self::Scan(other),
        }
    }
}

#[derive(Default)]
struct Count {
    names: usize,
    files: usize,
    folders: usize,
}

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() != Some("console") {
        eprintln!("Usage: klarsyn-service console");
        return ExitCode::from(2);
    }

    let result = report();
    if let Err(error) = &result {
        eprintln!("{error}");
    }

    // The admin window closes together with the program, so wait until the numbers have been read
    println!("Press Enter to close.");
    let _ = io::stdin().read_line(&mut String::new());
    if result.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn report() -> Result<(), Error> {
    println!("Scanning {DRIVE} ...");
    let start = Instant::now();
    let count = scan(DRIVE)?;
    let seconds = start.elapsed().as_secs_f64();
    let megabytes = peak_memory()? / (1024 * 1024);

    println!("Names:   {}", count.names);
    println!("Files:   {}", count.files);
    println!("Folders: {}", count.folders);
    println!("Time:    {seconds:.1} s");
    println!("Memory:  {megabytes} MB at most");
    Ok(())
}

fn scan(drive: &str) -> Result<Count, NtfsReaderError> {
    let mut scan = MftScan::new(Volume::new(drive)?)?;
    let mut count = Count::default();
    while let Some(chunk) = scan.next_chunk()? {
        for file in chunk.files() {
            // A file can have several names, and each of them must be findable
            count.names += file.hard_links().count();
            if file.is_directory() {
                count.folders += 1;
            } else {
                count.files += 1;
            }
        }
    }
    Ok(count)
}

/// The most memory this program has used since it started, in bytes.
fn peak_memory() -> windows::core::Result<usize> {
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: `counters` is a valid struct of exactly `size` bytes, and the handle of our own
    // process is always valid and never needs closing.
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size)? };
    Ok(counters.PeakWorkingSetSize)
}
