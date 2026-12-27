//! The search service. So far it has two commands, both for an admin terminal: `console` answers
//! typed queries, and `audit` checks that the index of a drive is complete.

mod audit;
mod changes;
mod drive;
mod files;
#[cfg(test)]
mod virtual_drive;

use std::{
    io,
    path::Path,
    process::ExitCode,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    thread,
    time::Instant,
};

use klarsyn_core::{Query, Results};
use windows::Win32::System::{
    ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
    Threading::GetCurrentProcess,
};

use crate::drive::{Drive, Error};

/// Where the index is saved. Only Windows and administrators can open it, because it holds the
/// names of everybody's files.
// shortcut: Windows is on C:, ask Windows for its folders when Klarsyn must run on other setups
const SAVED: &str = r"C:\ProgramData\Klarsyn";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let result = match arguments[..] {
        ["console"] => console("C:").map(|()| true),
        ["audit", drive] => audit(&drive.to_uppercase()),
        _ => {
            println!("Usage: klarsyn-service console\n       klarsyn-service audit C:");
            return ExitCode::from(2);
        }
    };
    if let Err(error) = &result {
        println!("{error}");
    }

    // The admin window closes together with the program, so wait until everything has been read
    println!("Press Enter to close.");
    let _ = io::stdin().read_line(&mut String::new());
    if matches!(result, Ok(true)) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn drive(name: &str) -> Result<Drive, Error> {
    files::see_every_folder().map_err(io::Error::from)?;
    let drive = Drive::new(name, Path::new(SAVED))?;
    files::make_locked_folder(Path::new(SAVED))?;
    Ok(drive)
}

fn audit(name: &str) -> Result<bool, Error> {
    let drive = drive(name)?;
    let mut log = drive.open()?;
    println!("Listing every folder on {name} ...");
    let start = Instant::now();
    let report = audit::audit(&drive, &mut log)?;
    for (what, paths) in [
        ("missing", &report.missing),
        ("extra", &report.extra),
        ("closed folder", &report.closed),
    ] {
        paths.iter().for_each(|path| println!("{what}: {path}"));
        println!("{} {what}", paths.len());
    }
    println!(
        "Compared {} names in {:.0?}, {} of them more than once because they changed meanwhile",
        report.names,
        start.elapsed(),
        report.looked_at_again
    );
    println!(
        "{}",
        if report.passed() {
            "PASSED"
        } else {
            "NOT PASSED"
        }
    );
    Ok(report.passed())
}

fn console(name: &str) -> Result<(), Error> {
    let drive = drive(name)?;
    let stop = AtomicBool::new(false);
    println!("Type part of a name and press Enter. An empty line stops.");
    thread::scope(|scope| {
        let follower = scope.spawn(|| {
            let mut log = drive.open()?;
            measure(&drive);
            drive.follow(&mut log, &stop)
        });
        for typed in io::stdin().lines().map_while(Result::ok) {
            if typed.is_empty() || follower.is_finished() {
                break;
            }
            let start = Instant::now();
            let results = drive.search(&Query::parse(&typed), 200);
            show(
                &results,
                &format!("{:.1?}, {}", start.elapsed(), drive.state()),
            );
        }
        stop.store(true, Relaxed);
        follower.join().unwrap_or(Ok(()))
    })
}

fn show(results: &Results, note: &str) {
    for row in results.rows.iter().take(20) {
        let folder = if row.is_folder { "\\" } else { "" };
        println!("{:>14}  {}{folder}", row.details.size, row.path);
    }
    let Results {
        total,
        in_system_folders,
        ..
    } = results;
    println!("{total} found, {in_system_folders} in system folders ({note})");
}

/// Prints the numbers that INSTRUCTIONS.md has targets for.
fn measure(drive: &Drive) {
    println!("The middle time of five searches:");
    for typed in [
        "e",
        "er",
        "in",
        "st",
        "budget",
        "*.pdf",
        "kokken",
        "ext:docx",
        "windows\\sys",
    ] {
        let query = Query::parse(typed);
        let mut times = [0.0; 5].map(|_: f64| {
            let start = Instant::now();
            drive.search(&query, 200);
            start.elapsed().as_secs_f64() * 1000.0
        });
        times.sort_by(f64::total_cmp);
        println!(
            "{typed:>14} {:6.1} ms, {} found",
            times[2],
            drive.search(&query, 0).total
        );
    }
    match memory() {
        Ok((now, most)) => println!("Memory: {now} MB now, {most} MB at most"),
        Err(error) => println!("Windows didn't say how much memory was used: {error}"),
    }
    println!("{} names, {}", drive.index().len(), drive.state());
}

/// How much memory this program uses now, and the most it has used since it started, in MB.
fn memory() -> windows::core::Result<(usize, usize)> {
    let mut counters = PROCESS_MEMORY_COUNTERS::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: `counters` is a valid struct of exactly `size` bytes, and the handle of our own
    // process is always valid and never needs closing.
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size)? };
    Ok((
        counters.WorkingSetSize >> 20,
        counters.PeakWorkingSetSize >> 20,
    ))
}
