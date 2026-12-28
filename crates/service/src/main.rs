//! The search service. It keeps the names on all internal drives in memory and answers the app.
//! It is the only part of Klarsyn with extra rights, so it only reads.

mod audit;
mod changes;
mod drive;
mod drives;
mod files;
mod people;
mod server;
mod setup;
#[cfg(test)]
mod virtual_drive;

use std::{
    io,
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant},
};

use klarsyn_core::Query;
use klarsyn_protocol::{PIPE, State};
use windows::Win32::System::{
    ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
    Threading::{
        GetCurrentProcess, GetCurrentThread, SetThreadInformation,
        THREAD_POWER_THROTTLING_CURRENT_VERSION, THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        THREAD_POWER_THROTTLING_STATE, ThreadPowerThrottling,
    },
};

use crate::{
    drive::{Drive, Error, saved_folder},
    server::{RIGHTS_IN_DEVELOPMENT, Server},
};

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let in_a_window = matches!(arguments[..], ["console"] | ["audit", _]);
    if in_a_window {
        let log = tracing_subscriber::fmt().with_ansi(false);
        log.with_target(false).init();
    }
    let result = match arguments[..] {
        ["install"] => setup::install(),
        ["uninstall"] => setup::uninstall(),
        ["start"] => setup::start(),
        ["stop"] => setup::stop(),
        ["run"] => setup::run(),
        ["console"] => console(),
        ["audit", drive] => audit(&drive.to_uppercase()),
        _ => {
            println!(
                "Usage: klarsyn-service install | uninstall | start | stop | console | audit C:"
            );
            return ExitCode::from(2);
        }
    };
    if let Err(error) = &result {
        println!("{error}");
    }
    if in_a_window {
        // The admin window closes together with the program, so wait until everything has been read
        println!("Press Enter to close.");
        let _ = io::stdin().read_line(&mut String::new());
    }
    if result.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Follows every internal drive and answers the app, until `until` comes back.
fn serve(rights: &'static str, until: impl FnOnce(&[Drive])) -> Result<(), Error> {
    files::see_every_folder()?;
    let folder = saved_folder()?;
    let names = files::internal_drives();
    let drives = names.iter().map(|name| Drive::new(name, &folder));
    let drives: Arc<[Drive]> = drives.collect::<Result<_, _>>()?;
    files::make_locked_folder(&folder)?;

    let server = Arc::new(Server {
        pipe: PIPE.into(),
        rights,
        drives: drives.clone(),
        profiles: Box::new(people::profiles),
    });
    // Only the threads that answer somebody. The rest follows the drives, which has time
    let searches = rayon::ThreadPoolBuilder::new().start_handler(|_| hurry());
    searches.build_global().map_err(io::Error::other)?;
    // Two threads are plenty for passing on messages. The searches have their own
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .on_thread_start(hurry)
        .enable_all()
        .build()?;
    let pipe = runtime.block_on(async { server.open() });
    let pipe = pipe.map_err(|error| match error.kind() {
        io::ErrorKind::PermissionDenied => Error::AlreadyRunning,
        _ => Error::Io(error),
    })?;
    runtime.spawn(async move {
        if let Err(error) = server.run(pipe).await {
            // Windows starts the service again, and everything since the last save is in the logs
            tracing::error!("The pipe can't be used any more: {error}");
            std::process::exit(1);
        }
    });

    let stop = Arc::new(AtomicBool::new(false));
    let followers = (0..drives.len()).map(|number| {
        let (drives, stop) = (drives.clone(), stop.clone());
        thread::spawn(move || drives[number].keep_up(&stop))
    });
    let followers: Vec<_> = followers.collect();
    until(&drives);
    stop.store(true, Relaxed);
    // They save the index now. A scan can't be stopped halfway, but then there is nothing to save
    let start = Instant::now();
    while followers.iter().any(|follower| !follower.is_finished())
        && start.elapsed() < Duration::from_secs(10)
    {
        thread::sleep(Duration::from_millis(50));
    }
    // The next service can only open the pipe when this one has let go of it
    runtime.shutdown_timeout(Duration::from_secs(1));
    Ok(())
}

fn audit(name: &str) -> Result<(), Error> {
    files::see_every_folder()?;
    let folder = saved_folder()?;
    let drive = Drive::new(name, &folder)?;
    files::make_locked_folder(&folder)?;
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
    if report.passed() {
        println!("PASSED");
        Ok(())
    } else {
        Err(Error::NotPassed)
    }
}

fn console() -> Result<(), Error> {
    serve(RIGHTS_IN_DEVELOPMENT, |drives| {
        println!("The app can connect now.");
        while drives::status(drives).state != State::UpToDate {
            thread::sleep(Duration::from_millis(100));
        }
        measure(drives);
        println!("Type part of a name and press Enter. An empty line stops.");
        for typed in io::stdin().lines().map_while(Result::ok) {
            if typed.is_empty() {
                break;
            }
            show(drives, &typed);
        }
    })
}

fn show(drives: &[Drive], typed: &str) {
    let start = Instant::now();
    let query = Query::parse(typed);
    let Some((hits, rows)) = drives::search(drives, &query, 200, || false) else {
        return;
    };
    let time = start.elapsed();
    for row in rows.iter().flatten().take(20) {
        let folder = if row.is_folder { "\\" } else { "" };
        println!("{:>14}  {}{folder}", row.details.size, row.path);
    }
    println!(
        "{} found, {} in system folders ({time:.1?}, {:?})",
        hits.total(),
        hits.in_system_folders(),
        drives::status(drives).state
    );
}

/// Prints the numbers that INSTRUCTIONS.md has targets for.
fn measure(drives: &[Drive]) {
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
        let mut total = 0;
        let mut times = [0.0; 5].map(|_: f64| {
            let start = Instant::now();
            let found = drives::search(drives, &query, 200, || false);
            total = found.map_or(0, |(hits, _)| hits.total());
            start.elapsed().as_secs_f64() * 1000.0
        });
        times.sort_by(f64::total_cmp);
        println!("{typed:>14} {:6.1} ms, {total} found", times[2]);
    }
    match memory() {
        Ok((now, most)) => println!("Memory: {now} MB now, {most} MB at most"),
        Err(error) => println!("Windows didn't say how much memory was used: {error}"),
    }
    let names = drives.iter().map(Drive::name).collect::<Vec<_>>().join(" ");
    println!("{} names on {names}", drives::status(drives).names);
}

/// Windows saves power on services, which makes every search one and a half times as slow. This tells
/// it that somebody waits for this thread.
fn hurry() {
    let state = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    // SAFETY: the size is that of `state`, and the handle of our own thread is always valid.
    let told = unsafe {
        SetThreadInformation(
            GetCurrentThread(),
            ThreadPowerThrottling,
            (&raw const state).cast(),
            size_of_val(&state) as u32,
        )
    };
    if let Err(error) = told {
        tracing::warn!("Searches are slower, because Windows refused: {error}");
    }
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

#[cfg(test)]
mod tests {
    use windows::Win32::System::Threading::GetThreadInformation;

    use super::*;

    #[test]
    fn windows_knows_that_somebody_waits_for_this_thread() {
        let read = || {
            let mut state = THREAD_POWER_THROTTLING_STATE {
                Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
                ..Default::default()
            };
            let size = size_of_val(&state) as u32;
            // SAFETY: the size is that of `state`, which is ours to fill in.
            let read = unsafe {
                let state = (&raw mut state).cast();
                GetThreadInformation(GetCurrentThread(), ThreadPowerThrottling, state, size)
            };
            read.unwrap();
            (state.ControlMask, state.StateMask)
        };
        assert_eq!(read(), (0, 0), "Windows decides");
        hurry();
        assert_eq!(read(), (THREAD_POWER_THROTTLING_EXECUTION_SPEED, 0));
    }
}
