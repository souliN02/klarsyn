//! Everything that is being done with files. Every action is a job on a thread of its own, so a long
//! copy is never in the way of the next action. The window asks how far they are.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use klarsyn_winfs::{
    FileError, Progress,
    clipboard::{self, Clipped},
};
use tauri::{AppHandle, Manager, State, async_runtime::spawn_blocking};

use crate::{
    actions::{Action, Amount, Answer, Items, Job, Kind, Question, Reason, Stage},
    drag::Drag,
    lists::{Chosen, Lists},
    overlay::Overlay,
    plan::name_of,
    work::{Event, Stopped, Work},
};

/// How long the window waits for a new job. Most of them are done long before that.
const PATIENCE: Duration = Duration::from_millis(100);

/// How long a second job for the same files can come after the first one is done. The window needs a
/// moment to hear about that, and longer when the disk is busy.
const JUST_NOW: Duration = Duration::from_secs(5);

/// What the jobs need from the app around them. Tests have their own, so they never touch the real
/// clipboard.
pub trait App: Send + 'static {
    fn files(&self, items: Items) -> Vec<Chosen>;
    fn clipped(&self) -> Result<Option<Clipped>, FileError>;
    /// Another one after every change of the clipboard.
    fn clipboard_number(&self) -> u32;
    fn clear_clipboard(&self);
    fn hide_window(&self);
    fn show_window(&self);
    fn end(&self);
}

pub struct Jobs(Arc<Shared>);

pub struct Shared {
    known: Mutex<Known>,
    /// What was done. The last group is undone first.
    pub done: Mutex<Vec<Group>>,
    /// Only one action is undone at a time, because each of them needs the files to be where the one
    /// before it has left them.
    pub undoing: Mutex<()>,
    /// Only one job at a time looks which files still have a row, and then hides them.
    pub hiding: Mutex<()>,
    taken: Mutex<Vec<Taken>>,
    pub overlay: Arc<Overlay>,
    /// Everything that was put in the Recycle Bin, so a test can take it out again.
    #[cfg(test)]
    pub binned: Mutex<Vec<klarsyn_winfs::Binned>>,
}

/// Everything that one action has done.
pub struct Group {
    pub began: Instant,
    pub job: u32,
    pub events: Vec<Event>,
}

/// Why a job takes files away. Somebody who presses a key twice wants the same with the same files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wish {
    Delete,
    Move(PathBuf),
}

/// What a job takes away, or has taken away a moment ago.
struct Taken {
    job: u32,
    wish: Wish,
    files: HashSet<PathBuf>,
    /// When the job was done.
    since: Option<Instant>,
}

#[derive(Default)]
struct Known {
    last: u32,
    jobs: Vec<Arc<Running>>,
    /// Somebody has closed the window. It is only hidden until the jobs are done.
    is_closing: bool,
}

pub struct Running {
    pub id: u32,
    pub progress: Progress,
    now: Mutex<Now>,
    /// The job has come to another stage, or somebody has answered or stopped it.
    changed: Condvar,
}

struct Now {
    kind: Kind,
    stage: Stage,
    answer: Option<(Answer, bool)>,
    /// Whoever started the job has heard of it. Nobody else may hear before that that it is done,
    /// because they are only told once.
    is_known: bool,
    /// The window has got the question. An answer from before that was meant for another one.
    is_seen: bool,
}

/// Nothing is left half done when one of these is locked, so it is still good after a crash.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Running {
    fn new(id: u32, kind: Kind) -> Self {
        let now = Now {
            kind,
            stage: Stage::Looking,
            answer: None,
            is_known: false,
            is_seen: false,
        };
        Self {
            id,
            progress: Progress::default(),
            now: Mutex::new(now),
            changed: Condvar::new(),
        }
    }

    pub fn kind(&self) -> Kind {
        lock(&self.now).kind
    }

    pub fn set_kind(&self, kind: Kind) {
        lock(&self.now).kind = kind;
    }

    pub fn set_stage(&self, stage: Stage) {
        let mut now = lock(&self.now);
        now.stage = stage;
        now.is_seen = false;
        self.changed.notify_all();
    }

    /// Waits for an answer, however long that takes. The second part says whether it also counts for
    /// the rest.
    pub fn wait_for_answer(&self) -> Result<(Answer, bool), Stopped> {
        let now = lock(&self.now);
        let is_waiting = |now: &mut Now| now.answer.is_none() && !self.progress.is_stopped();
        let now = self.changed.wait_while(now, is_waiting);
        let answer = now.unwrap_or_else(PoisonError::into_inner).answer.take();
        answer
            .filter(|_| !self.progress.is_stopped())
            .ok_or(Stopped)
    }

    fn answer(&self, answer: Answer, for_all: bool) {
        let mut now = lock(&self.now);
        let fits = match &now.stage {
            Stage::Asking { question } => now.is_seen && fits(question, answer),
            _ => false,
        };
        if fits {
            now.stage = Stage::Looking;
            now.answer = Some((answer, for_all));
            self.changed.notify_all();
        }
    }

    fn stop(&self) {
        self.progress.stop();
        // Whoever waits for an answer looks at the flag with this lock, so nobody misses it
        let mut now = lock(&self.now);
        if matches!(now.stage, Stage::Asking { .. }) {
            now.stage = Stage::Looking;
        }
        self.changed.notify_all();
    }

    /// Waits until the job is done or asks something, but not longer than the window wants to.
    fn wait_a_moment(&self) {
        let is_busy = |now: &mut Now| matches!(now.stage, Stage::Looking | Stage::Working { .. });
        let waited = self
            .changed
            .wait_timeout_while(lock(&self.now), PATIENCE, is_busy);
        drop(waited);
    }

    fn tell(&self) -> Job {
        let mut now = lock(&self.now);
        now.is_seen = true;
        let mut stage = now.stage.clone();
        if let Stage::Working { done, all, name } = &mut stage {
            // The engine counts more than `all` when it does a whole folder in one step
            let (files, bytes) = self.progress.done();
            *done = Amount {
                files: files.min(all.files),
                bytes: bytes.min(all.bytes),
            };
            *name = name_of(&self.progress.place());
        }
        Job {
            id: self.id,
            kind: now.kind,
            stage,
        }
    }

    fn is_over(&self) -> bool {
        matches!(lock(&self.now).stage, Stage::Done(_))
    }

    /// There is something that somebody must see.
    fn has_news(&self) -> bool {
        match &lock(&self.now).stage {
            Stage::Asking { .. } => true,
            Stage::Done(outcome) => outcome.failures > 0,
            _ => false,
        }
    }
}

/// Whether this can be an answer to that question.
fn fits(question: &Question, answer: Answer) -> bool {
    match (question, answer) {
        (Question::SameName { can_replace, .. }, Answer::Replace) => *can_replace,
        (Question::SameName { .. }, Answer::KeepBoth | Answer::Skip) => true,
        (Question::ForGood { .. } | Question::SystemFiles { .. }, Answer::GoOn) => true,
        _ => false,
    }
}

impl Shared {
    /// Whether a job that was started between these two isn't done yet. Whoever presses Ctrl+Z means
    /// the last thing they did, and may not lose what they did before it.
    pub fn is_going_since(&self, last: u32, undo: u32) -> bool {
        let known = lock(&self.known);
        let is_between = |job: &&Arc<Running>| last < job.id && job.id < undo;
        let mut between = known.jobs.iter().filter(is_between);
        between.any(|job| job.kind() != Kind::Undo && !job.is_over())
    }

    /// A job is going to take these away. That counts instead of what it has said before.
    pub fn takes(&self, job: u32, wish: &Wish, files: &[PathBuf]) {
        let mut taken = lock(&self.taken);
        taken.retain(|one| one.job != job);
        taken.push(Taken {
            job,
            wish: wish.clone(),
            files: files.iter().cloned().collect(),
            since: None,
        });
    }

    /// The job is done, and these are really gone.
    pub fn has_taken(&self, job: u32, files: &[PathBuf]) {
        let mut taken = lock(&self.taken);
        taken.retain(|one| one.since.is_none_or(|since| since.elapsed() < JUST_NOW));
        if let Some(one) = taken.iter_mut().find(|one| one.job == job) {
            one.files = files.iter().cloned().collect();
            one.since = Some(Instant::now());
        }
    }

    /// Undo brings files back, and whoever takes them away after that must hear when one is missing.
    pub fn forget_taken(&self) {
        lock(&self.taken).retain(|one| one.since.is_none());
    }

    /// Whether another job than this one takes a file away for the same reason, or also whether one
    /// has just done that. What is in a deleted folder is deleted too, but what has moved with its
    /// folder isn't where somebody wants it now.
    pub fn is_taken(&self, path: &Path, wish: &Wish, job: u32, or_was: bool) -> bool {
        let is_now = |since: Option<Instant>| match since {
            Some(since) => or_was && since.elapsed() < JUST_NOW,
            None => true,
        };
        let taken = lock(&self.taken);
        let same = taken
            .iter()
            .filter(|one| one.job != job && one.wish == *wish);
        { same }.any(|one| {
            let has = |path: &Path| one.files.contains(path);
            is_now(one.since)
                && match wish {
                    Wish::Delete => path.ancestors().any(has),
                    Wish::Move(_) => has(path),
                }
        })
    }

    /// Shows the window again when a job has something to tell, and ends the program after the last
    /// job. The page does nothing for this, because it may sleep while it is hidden.
    pub fn tell_window(&self, running: &Running, app: &dyn App) {
        let mut known = lock(&self.known);
        if !known.is_closing {
            return;
        }
        if running.has_news() {
            known.is_closing = false;
            app.show_window();
        } else if known.jobs.iter().all(|job| job.is_over()) {
            app.end();
        }
    }
}

impl Jobs {
    pub fn new(overlay: Arc<Overlay>) -> Self {
        Self(Arc::new(Shared {
            known: Mutex::default(),
            done: Mutex::default(),
            undoing: Mutex::default(),
            hiding: Mutex::default(),
            taken: Mutex::default(),
            overlay,
            #[cfg(test)]
            binned: Mutex::default(),
        }))
    }

    /// Gives back how far the job is after a moment.
    fn start(&self, action: Action, app: impl App) -> Job {
        let running = self.add(kind(&action));
        let (shared, job) = (self.0.clone(), running.clone());
        thread::spawn(move || Work::new(shared, job, &app).run(action));
        running.wait_a_moment();
        let mut known = lock(&self.0.known);
        lock(&running.now).is_known = true;
        let job = running.tell();
        if matches!(job.stage, Stage::Done(_)) {
            known.jobs.retain(|other| other.id != job.id);
        }
        job
    }

    fn add(&self, kind: Kind) -> Arc<Running> {
        let mut known = lock(&self.0.known);
        known.last += 1;
        let running = Arc::new(Running::new(known.last, kind));
        known.jobs.push(running.clone());
        running
    }

    /// All jobs. One that is done is forgotten after this.
    fn all(&self) -> Vec<Job> {
        let mut jobs = Vec::new();
        lock(&self.0.known).jobs.retain(|running| {
            let job = running.tell();
            let is_over = matches!(job.stage, Stage::Done(_));
            if is_over && !lock(&running.now).is_known {
                return true;
            }
            jobs.push(job);
            !is_over
        });
        jobs
    }

    fn get(&self, job: u32) -> Option<Arc<Running>> {
        let known = lock(&self.0.known);
        known.jobs.iter().find(|running| running.id == job).cloned()
    }

    /// Somebody closes the window. Says whether it must go on, because there is still a job. Then it
    /// is hidden, unless there is something to see.
    pub fn close_window(&self, app: &impl App) -> bool {
        let mut known = lock(&self.0.known);
        if known.jobs.iter().all(|job| job.is_over()) {
            return false;
        }
        if !known.jobs.iter().any(|job| job.has_news()) {
            known.is_closing = true;
            app.hide_window();
        }
        true
    }
}

/// For `Paste` this can turn out to be a move.
fn kind(action: &Action) -> Kind {
    match action {
        Action::Copy { .. } | Action::Paste { .. } => Kind::Copy,
        Action::Move { .. } => Kind::Move,
        Action::Recycle { .. } => Kind::Recycle,
        Action::Delete { .. } => Kind::Delete,
        Action::Rename { .. } => Kind::Rename,
        Action::NewFolder { .. } | Action::NewFile { .. } => Kind::New,
        Action::Undo => Kind::Undo,
    }
}

impl App for AppHandle {
    fn files(&self, items: Items) -> Vec<Chosen> {
        match items {
            Items::Rows(rows) => self.state::<Lists>().chosen(&rows),
            Items::Paths(paths) => chosen(paths),
            Items::Dropped => chosen(self.state::<Drag>().dropped()),
        }
    }

    fn clipped(&self) -> Result<Option<Clipped>, FileError> {
        Ok(clipboard::files()?)
    }

    fn clipboard_number(&self) -> u32 {
        clipboard::number()
    }

    /// When another program has the clipboard open, the files stay on it. Pasting them again says
    /// that they are gone.
    fn clear_clipboard(&self) {
        let _ = clipboard::clear();
    }

    fn hide_window(&self) {
        if let Some(window) = self.get_webview_window("main") {
            let _ = window.hide();
        }
    }

    fn show_window(&self) {
        if let Some(window) = self.get_webview_window("main") {
            let _ = window.show();
            // It can be closed from the taskbar while it is small
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
    }

    fn end(&self) {
        self.exit(0);
    }
}

/// Files that don't come from a list, so nobody knows more about them.
pub fn chosen(paths: Vec<PathBuf>) -> Vec<Chosen> {
    let chosen = paths.into_iter().map(|path| Chosen {
        path,
        in_system_folder: false,
    });
    chosen.collect()
}

#[tauri::command]
pub async fn start_action(action: Action, app: AppHandle) -> Result<Job, ()> {
    let start = move || app.state::<Jobs>().start(action, app.clone());
    spawn_blocking(start).await.map_err(|_| ())
}

/// Asked several times a second while there are any.
#[tauri::command]
pub async fn jobs(jobs: State<'_, Jobs>) -> Result<Vec<Job>, ()> {
    Ok(jobs.all())
}

/// Nothing happens when the job doesn't ask this any more.
#[tauri::command]
pub async fn answer_job(
    job: u32,
    answer: Answer,
    for_all: bool,
    jobs: State<'_, Jobs>,
) -> Result<(), ()> {
    if let Some(running) = jobs.get(job) {
        running.answer(answer, for_all);
    }
    Ok(())
}

#[tauri::command]
pub async fn stop_job(job: u32, jobs: State<'_, Jobs>) -> Result<(), ()> {
    if let Some(running) = jobs.get(job) {
        running.stop();
    }
    Ok(())
}

/// Does something with the paths of some files on a worker thread.
async fn with_paths(
    items: Items,
    app: AppHandle,
    work: impl FnOnce(&AppHandle, Vec<PathBuf>) -> Result<(), FileError> + Send + 'static,
) -> Result<(), Reason> {
    let work = move || {
        let files = app.files(items).into_iter();
        let paths: Vec<PathBuf> = files.map(|file| file.path).collect();
        // Nobody wants to lose what is on the clipboard for nothing
        if paths.is_empty() {
            return Ok(());
        }
        work(&app, paths)
    };
    let done = spawn_blocking(work).await;
    Ok(done.map_err(|error| Reason::Refused(error.to_string()))??)
}

#[tauri::command]
pub async fn put_on_clipboard(items: Items, is_cut: bool, app: AppHandle) -> Result<(), Reason> {
    let put = move |app: &AppHandle, paths: Vec<PathBuf>| {
        clipboard::put_files(&paths, is_cut)?;
        if is_cut {
            let lists = app.state::<Lists>();
            lists.overlay.cut(paths, clipboard::number());
        }
        Ok(())
    };
    with_paths(items, app, put).await
}

/// As text, with one path on every line.
#[tauri::command]
pub async fn copy_paths(items: Items, app: AppHandle) -> Result<(), Reason> {
    let put = |_: &AppHandle, paths: Vec<PathBuf>| {
        let lines = paths.iter().map(|path| path.display().to_string());
        let lines: Vec<String> = lines.collect();
        Ok(clipboard::put_text(&lines.join("\r\n"))?)
    };
    with_paths(items, app, put).await
}

/// There are files on the clipboard.
#[tauri::command]
pub async fn can_paste() -> bool {
    spawn_blocking(clipboard::has_files)
        .await
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeMap,
        fs::{self, File, OpenOptions},
        os::windows::fs::OpenOptionsExt,
        process::Command,
        sync::atomic::{AtomicU32, Ordering::Relaxed},
        time::{SystemTime, UNIX_EPOCH},
    };

    use klarsyn_winfs::{Arrived, Binned, Contents, LeftOut, NoBin, exactly};

    use super::*;
    use crate::{
        actions::{Failed, Outcome},
        list::Named,
        plan::is_there,
        testing::{self, VirtualDrive},
    };

    /// The app around the jobs, without a window and with a clipboard of its own.
    #[derive(Clone, Default)]
    struct Around(Arc<Mutex<Seen>>);

    #[derive(Default)]
    struct Seen {
        /// What is under "System and app folders".
        system: Vec<PathBuf>,
        clipped: Option<Clipped>,
        number: u32,
        /// What happened to the window.
        window: Vec<&'static str>,
    }

    impl App for Around {
        fn files(&self, items: Items) -> Vec<Chosen> {
            let Items::Paths(paths) = items else {
                return Vec::new();
            };
            let system = &lock(&self.0).system;
            let mut files = chosen(paths);
            for file in &mut files {
                file.in_system_folder = system.contains(&file.path);
            }
            files
        }

        fn clipped(&self) -> Result<Option<Clipped>, FileError> {
            Ok(lock(&self.0).clipped.clone())
        }

        fn clipboard_number(&self) -> u32 {
            lock(&self.0).number
        }

        fn clear_clipboard(&self) {
            lock(&self.0).clipped = None;
        }

        fn hide_window(&self) {
            lock(&self.0).window.push("hidden");
        }

        fn show_window(&self) {
            lock(&self.0).window.push("shown");
        }

        fn end(&self) {
            lock(&self.0).window.push("ended");
        }
    }

    /// Takes something out of the Recycle Bin for good, with the small file that Windows keeps
    /// beside it. This is the only place where a test touches the bin, and only what it has put
    /// there itself.
    fn empty(bin: &Binned) {
        let place = exactly(bin.place());
        let _ = fs::remove_file(&place);
        let _ = fs::remove_dir_all(&place);
        let name = bin.place().file_name().unwrap().to_string_lossy();
        if let Some(rest) = name.strip_prefix("$R") {
            let _ = fs::remove_file(exactly(&bin.place().with_file_name(format!("$I{rest}"))));
        }
    }

    /// What is in a folder: every path with its content, and folders without one.
    type Tree = BTreeMap<String, Option<String>>;

    fn read(folder: &Path, start: &str, tree: &mut Tree) {
        for item in fs::read_dir(exactly(folder)).unwrap() {
            let item = item.unwrap();
            let name = item.file_name().into_string().unwrap();
            let (path, name) = (folder.join(&name), format!("{start}{name}"));
            if item.file_type().unwrap().is_symlink() {
                tree.insert(name, Some("a link".into()));
            } else if item.file_type().unwrap().is_dir() {
                tree.insert(name.clone(), None);
                read(&path, &format!("{name}\\"), tree);
            } else {
                let content = fs::read(exactly(&path)).unwrap();
                tree.insert(name, Some(String::from_utf8_lossy(&content).into()));
            }
        }
    }

    /// Every path, and after a `=` what is in it when that isn't the path itself.
    fn lines(tree: Tree) -> Vec<String> {
        let lines = tree.into_iter().map(|(path, content)| match content {
            None => path + "\\",
            Some(content) if content == path => path,
            Some(content) => format!("{path}={content}"),
        });
        lines.collect()
    }

    /// Nobody else can do anything with the file until this is dropped.
    fn hold(path: &Path) -> File {
        let mut options = OpenOptions::new();
        options.read(true).share_mode(0).open(path).unwrap()
    }

    /// A folder in the sandbox, and somebody who does things with what is in it.
    struct Desk {
        folder: PathBuf,
        around: Around,
        jobs: Jobs,
    }

    impl Drop for Desk {
        fn drop(&mut self) {
            // After a mistake a job can still be going on, and put something in the bin after this
            let jobs = lock(&self.jobs.0.known).jobs.clone();
            jobs.iter().for_each(|job| job.stop());
            for _ in 0..1000 {
                if jobs.iter().all(|job| job.is_over()) {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            lock(&self.jobs.0.binned).iter().for_each(empty);
            // After a mistake it stays, to look at
            if !thread::panicking() {
                let _ = fs::remove_dir_all(exactly(&self.folder));
            }
        }
    }

    impl Desk {
        /// With a `\` at the end it is a folder, and every file has its own path in it.
        fn new(name: &str, files: &[&str]) -> Self {
            let folder = std::env::temp_dir().join("klarsyn-sandbox").join(name);
            let _ = fs::remove_dir_all(exactly(&folder));
            fs::create_dir_all(&folder).unwrap();
            let desk = Self {
                folder,
                around: Around::default(),
                jobs: Jobs::new(Arc::default()),
            };
            for file in files {
                match file.strip_suffix('\\') {
                    Some(folder) => fs::create_dir_all(exactly(&desk.at(folder))).unwrap(),
                    None => desk.write(file, file),
                }
            }
            desk
        }

        fn at(&self, path: &str) -> PathBuf {
            match path {
                "" => self.folder.clone(),
                path => self.folder.join(path),
            }
        }

        fn write(&self, path: &str, content: &str) {
            let path = exactly(&self.at(path));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }

        fn tree(&self) -> Tree {
            let mut tree = Tree::new();
            read(&self.folder, "", &mut tree);
            tree
        }

        fn lines(&self) -> Vec<String> {
            lines(self.tree())
        }

        fn items(&self, paths: &[&str]) -> Items {
            Items::Paths(paths.iter().map(|path| self.at(path)).collect())
        }

        fn start(&self, action: Action) -> Job {
            self.jobs.start(action, self.around.clone())
        }

        fn copy(&self, paths: &[&str], into: &str) -> Job {
            let (items, into) = (self.items(paths), self.at(into));
            self.start(Action::Copy { items, into })
        }

        fn shift(&self, paths: &[&str], into: &str) -> Job {
            let (items, into) = (self.items(paths), self.at(into));
            self.start(Action::Move { items, into })
        }

        fn recycle(&self, paths: &[&str]) -> Job {
            let items = self.items(paths);
            self.start(Action::Recycle { items })
        }

        fn rename(&self, path: &str, name: &str) -> Outcome {
            let (path, name) = (self.at(path), name.into());
            self.end(self.start(Action::Rename { path, name }))
        }

        fn undo(&self) -> Outcome {
            self.end(self.start(Action::Undo))
        }

        /// The same job as soon as it fits, asked for the way the window does it.
        fn wait(&self, job: Job, fits: impl Fn(&Stage) -> bool) -> Job {
            let (mut job, start) = (job, Instant::now());
            while !fits(&job.stage) {
                assert!(start.elapsed() < Duration::from_secs(20), "{job:?}");
                thread::sleep(Duration::from_millis(1));
                let mut jobs = self.jobs.all().into_iter();
                job = jobs.find(|other| other.id == job.id).unwrap();
            }
            job
        }

        fn end(&self, job: Job) -> Outcome {
            match self.wait(job, |stage| !is_busy(stage)).stage {
                Stage::Done(outcome) => outcome,
                other => panic!("{other:?}"),
            }
        }

        /// The same for one of many jobs, where every thread would hear about the others too.
        fn wait_alone(&self, job: Job) -> Outcome {
            if let Stage::Done(outcome) = job.stage {
                return outcome;
            }
            self.end_of(&self.jobs.get(job.id).unwrap())
        }

        fn end_of(&self, running: &Running) -> Outcome {
            let start = Instant::now();
            while !running.is_over() {
                assert!(start.elapsed() < Duration::from_secs(20));
                thread::sleep(Duration::from_millis(1));
            }
            match running.tell().stage {
                Stage::Done(outcome) => outcome,
                other => panic!("{other:?}"),
            }
        }

        /// Waits until the job is busy with its first files.
        fn begun(&self, job: Job) -> Arc<Running> {
            let running = self.jobs.get(job.id).unwrap();
            let start = Instant::now();
            while running.progress.done() == (0, 0) {
                assert!(start.elapsed() < Duration::from_secs(20));
                thread::yield_now();
            }
            running
        }

        fn question(&self, job: Job) -> (u32, Question) {
            let job = self.wait(job, |stage| !is_busy(stage));
            match job.stage {
                Stage::Asking { question } => (job.id, question),
                other => panic!("{other:?}"),
            }
        }

        fn answer(&self, job: u32, answer: Answer, for_all: bool) -> Job {
            let running = self.jobs.get(job).unwrap();
            running.answer(answer, for_all);
            running.wait_a_moment();
            let jobs = self.jobs.all().into_iter();
            { jobs }.find(|other| other.id == job).unwrap()
        }

        /// Gives these answers one after the other, and hears what was asked.
        fn answer_all(&self, job: Job, answers: &[(Answer, bool)]) -> (Vec<String>, Outcome) {
            let (mut job, mut asked) = (job, Vec::new());
            for (answer, for_all) in answers {
                let (id, question) = self.question(job);
                asked.push(short(&question));
                job = self.answer(id, *answer, *for_all);
            }
            (asked, self.end(job))
        }
    }

    fn is_busy(stage: &Stage) -> bool {
        matches!(stage, Stage::Looking | Stage::Working { .. })
    }

    fn short(question: &Question) -> String {
        match question {
            Question::SameName {
                new,
                old,
                others,
                can_replace,
            } => {
                let or_not = if *can_replace { "" } else { ", no replace" };
                format!("{} for {} and {others}{or_not}", new.name, old.name)
            }
            Question::ForGood { all, names, why } => {
                format!("{} {} {names:?} {why:?}", all.files, all.bytes)
            }
            Question::SystemFiles { files, names } => format!("{files} {names:?}"),
        }
    }

    /// All went well and nothing is new, such as after deleting something.
    fn undoable() -> Outcome {
        Outcome {
            can_undo: true,
            ..Outcome::default()
        }
    }

    fn reasons(outcome: &Outcome) -> Vec<(&str, &Reason)> {
        let failed = outcome.failed.iter();
        failed.map(|one| (&*one.name, &one.reason)).collect()
    }

    use Answer::{GoOn, KeepBoth, Replace, Skip};

    /// Two folders with the same name, with two files in both of them.
    const TWO: [&str; 8] = [
        r"from\f\a.txt",
        r"from\f\b.txt",
        r"from\f\sub\c.txt",
        r"from\f\new\d.txt",
        r"to\f\a.txt",
        r"to\f\b.txt",
        r"to\f\sub\c.txt",
        r"to\f\old.txt",
    ];

    #[test]
    fn folders_with_the_same_name_are_put_together() {
        let desk = Desk::new("jobs-together", &TWO);
        let before = desk.lines();
        let answers = [(Replace, false), (KeepBoth, false), (Skip, false)];
        let (asked, outcome) = desk.answer_all(desk.copy(&[r"from\f"], "to"), &answers);
        let expected = [
            "a.txt for a.txt and 2",
            "b.txt for b.txt and 1",
            "c.txt for c.txt and 0",
        ];
        assert_eq!(asked, expected);
        assert_eq!((outcome.failures, outcome.made.len()), (0, 3));
        let mut after = before.clone();
        after.extend([
            r"to\f\a.txt=from\f\a.txt".into(),
            r"to\f\b (2).txt=from\f\b.txt".into(),
            r"to\f\new\".into(),
            r"to\f\new\d.txt=from\f\new\d.txt".into(),
        ]);
        after.retain(|line| line != r"to\f\a.txt");
        assert_eq!(sorted(desk.lines()), sorted(after));
        assert_eq!(desk.undo().failures, 0);
        assert_eq!(desk.lines(), before);

        // A move takes the folder along that is empty after it, and not the other one
        let answers = [(Replace, false), (KeepBoth, false), (Skip, false)];
        let (_, outcome) = desk.answer_all(desk.shift(&[r"from\f"], "to"), &answers);
        assert_eq!(outcome.failures, 0);
        let left = desk
            .lines()
            .into_iter()
            .filter(|line| line.starts_with("from"));
        let skipped = [r"from\", r"from\f\", r"from\f\sub\", r"from\f\sub\c.txt"];
        assert_eq!(left.collect::<Vec<_>>(), skipped);
        assert_eq!(desk.undo().failures, 0);
        assert_eq!(desk.lines(), before);

        let (asked, _) = desk.answer_all(desk.shift(&[r"from\f"], "to"), &[(Replace, true)]);
        assert_eq!(asked.len(), 1);
        assert!(!is_there(&desk.at(r"from\f")));
        assert_eq!(
            fs::read_to_string(desk.at(r"to\f\b.txt")).unwrap(),
            r"from\f\b.txt"
        );
        assert_eq!(desk.undo().failures, 0);
        assert_eq!(desk.lines(), before);
    }

    fn sorted(mut lines: Vec<String>) -> Vec<String> {
        lines.sort();
        lines
    }

    #[test]
    fn an_answer_for_all_counts_for_the_rest() {
        let desk = Desk::new("jobs-for-all", &TWO);
        let before = desk.lines();
        for (answer, more) in [(Skip, 2), (KeepBoth, 5)] {
            let (asked, outcome) =
                desk.answer_all(desk.copy(&[r"from\f"], "to"), &[(answer, true)]);
            assert_eq!((asked.len(), outcome.failures), (1, 0));
            assert_eq!(desk.lines().len(), before.len() + more, "{answer:?}");
            desk.undo();
            assert_eq!(desk.lines(), before);
        }
    }

    #[test]
    fn a_folder_cannot_take_the_place_of_a_file() {
        let files = [
            r"from\x\in.txt",
            r"from\y",
            r"from\z",
            "x",
            r"y\in.txt",
            "z",
        ];
        let desk = Desk::new("jobs-folder-file", &files);
        let job = desk.copy(&[r"from\z", r"from\x", r"from\y"], "");
        let (id, _) = desk.question(job);
        // Only `z` can be replaced, so the others are still asked about
        let (id, question) = desk.question(desk.answer(id, Replace, true));
        assert_eq!(short(&question), "x for x and 1, no replace");
        let job = desk.answer(id, Replace, false);
        assert!(matches!(job.stage, Stage::Asking { .. }));
        let outcome = desk.end(desk.answer(id, KeepBoth, true));
        assert_eq!(outcome.failures, 0);
        let lines = desk.lines();
        for line in [
            "x",
            r"x (2)\in.txt=from\x\in.txt",
            r"y\in.txt",
            r"y (2)=from\y",
            r"z=from\z",
        ] {
            assert!(lines.contains(&line.to_owned()), "{line} in {lines:?}");
        }
    }

    #[test]
    fn two_files_with_one_name_both_arrive() {
        let files = [r"a\same.txt", r"b\SAME.txt", r"c\same.txt", r"into\"];
        let desk = Desk::new("jobs-one-name", &files);
        let outcome = desk.end(desk.copy(&files[..3], "into"));
        assert_eq!(outcome.failures, 0);
        let arrived = [
            r"into\SAME (2).txt=b\SAME.txt",
            r"into\same (3).txt=c\same.txt",
            r"into\same.txt=a\same.txt",
        ];
        assert_eq!(
            &desk.lines()[6..],
            ["into\\"]
                .as_slice()
                .iter()
                .chain(&arrived)
                .copied()
                .collect::<Vec<_>>()
        );
        desk.undo();
        // And when there is a third one in the folder already, only the first one is asked about
        desk.write(r"into\same.txt", "old");
        let (asked, _) = desk.answer_all(desk.shift(&files[..2], "into"), &[(Skip, false)]);
        assert_eq!(asked, ["same.txt for same.txt and 0"]);
        assert!(is_there(&desk.at(r"into\SAME (2).txt")) && is_there(&desk.at(files[0])));
    }

    /// Results can hold a folder and something in it.
    #[test]
    fn what_is_in_a_chosen_folder_goes_along() {
        let desk = Desk::new("jobs-nested", &[r"f\sub\x.txt", r"into\", "y.txt"]);
        let before = desk.lines();
        let nested = [r"f\sub\x.txt", "f", r"f\sub", "y.txt"];
        let outcome = desk.end(desk.shift(&nested, "into"));
        assert_eq!((outcome.failures, outcome.made.len()), (0, 2));
        assert!(is_there(&desk.at(r"into\f\sub\x.txt")));
        desk.undo();
        assert_eq!(desk.lines(), before);

        assert_eq!(desk.end(desk.recycle(&nested)), undoable());
        assert_eq!(desk.lines(), ["into\\"]);
        desk.undo();
        assert_eq!(desk.lines(), before);

        // Whoever copies them gets them all
        desk.end(desk.copy(&nested, "into"));
        let wanted = [r"into\f\sub\x.txt", r"into\sub\x.txt", r"into\x.txt"];
        assert!(wanted.iter().all(|path| is_there(&desk.at(path))));
        desk.undo();
        assert_eq!(desk.lines(), before);

        let items = desk.items(&nested);
        let (_, outcome) = desk.answer_all(desk.start(Action::Delete { items }), &[(GoOn, false)]);
        assert_eq!(outcome, Outcome::default());
        assert_eq!(desk.lines(), ["into\\"]);
    }

    fn link(from: &Path, to: &Path) {
        let mut command = Command::new("cmd");
        let command = command.args(["/c", "mklink", "/J"]).args([from, to]);
        assert!(command.output().unwrap().status.success());
    }

    #[test]
    fn nothing_goes_into_itself() {
        let desk = Desk::new("jobs-itself", &[r"f\sub\x.txt", r"f\f\sub\y.txt", "z.txt"]);
        link(&desk.at("link"), &desk.at(r"f\sub"));
        let before = desk.lines();
        for into in ["f", r"f\sub", "link", r"F\SUB"] {
            for is_move in [false, true] {
                let (items, folder) = (desk.items(&["f"]), desk.at(into));
                let action = match is_move {
                    true => Action::Move {
                        items,
                        into: folder,
                    },
                    false => Action::Copy {
                        items,
                        into: folder,
                    },
                };
                let outcome = desk.end(desk.start(action));
                assert_eq!(reasons(&outcome), [("f", &Reason::IntoItself)], "{into}");
                assert_eq!(desk.lines(), before);
            }
        }
        // The others go on
        let outcome = desk.end(desk.shift(&["f", "z.txt"], r"f\sub"));
        assert_eq!((outcome.failures, outcome.made.len()), (1, 1));
        desk.undo();
        assert_eq!(desk.lines(), before);

        // Out of a folder with the same name. What is in it goes up, and not into itself
        desk.write(r"f\f\f\deep.txt", "deep");
        let before = desk.lines();
        for is_move in [true, false] {
            let job = match is_move {
                true => desk.shift(&[r"f\f"], ""),
                false => desk.copy(&[r"f\f"], ""),
            };
            let outcome = desk.end(job);
            assert_eq!(reasons(&outcome), [("f", &Reason::IntoItself)]);
            assert!(is_there(&desk.at(r"f\sub\y.txt")) && is_there(&desk.at(r"f\f\f\deep.txt")));
            assert_eq!(is_there(&desk.at(r"f\f\sub")), !is_move);
            assert_eq!(desk.undo().failures, 0);
            assert_eq!(desk.lines(), before);
        }
    }

    #[test]
    fn into_its_own_folder_a_copy_gets_a_name_and_a_move_does_nothing() {
        let desk = Desk::new("jobs-own-folder", &["x.txt", r"v1.2\y.txt", r"real\z.txt"]);
        link(&desk.at("link"), &desk.at("real"));
        let before = desk.lines();
        let all = ["x.txt", "v1.2", r"real\z.txt"];
        assert_eq!(desk.end(desk.shift(&all[..2], "")), Outcome::default());
        assert_eq!(desk.end(desk.shift(&all[2..], "link")), Outcome::default());
        assert_eq!(desk.lines(), before);

        let outcome = desk.end(desk.copy(&all[..2], ""));
        assert_eq!(outcome.made, [desk.at("x (2).txt"), desk.at("v1.2 (2)")]);
        desk.end(desk.copy(&all[2..], "link"));
        assert!(is_there(&desk.at(r"real\z (2).txt")));
        desk.undo();
        desk.undo();
        assert_eq!(desk.lines(), before);

        // The copy is of the old file, also when that one is replaced at the same time
        desk.write(r"from\x.txt", "new");
        let job = desk.copy(&[r"from\x.txt", "x.txt"], "");
        desk.answer_all(job, &[(Replace, false)]);
        let lines = desk.lines();
        assert!(lines.contains(&"x.txt=new".into()) && lines.contains(&"x (2).txt=x.txt".into()));
    }

    /// One file goes out of the place that another one comes to.
    #[test]
    fn undo_waits_until_a_place_is_free_again() {
        let desk = Desk::new("jobs-free", &[r"into\f\x", r"from\f\x"]);
        let before = desk.lines();
        let job = desk.shift(&[r"into\f\x", r"from\f"], "into");
        desk.answer_all(job, &[(Replace, false)]);
        assert_eq!(
            desk.lines(),
            [
                "from\\",
                "into\\",
                r"into\f\",
                r"into\f\x=from\f\x",
                r"into\x=into\f\x"
            ]
        );
        assert_eq!(desk.undo().failures, 0);
        assert_eq!(desk.lines(), before);
    }

    /// Results hide what is gone until the search service knows.
    #[test]
    fn the_lists_hear_what_is_really_gone() {
        let desk = Desk::new(
            "jobs-gone",
            &["a", "b", "c", r"f\d", r"f\e", r"to\f\g", "h"],
        );
        let is_gone = |path: &str| {
            let mut file = Named {
                listed: klarsyn_winfs::details(&desk.folder).unwrap(),
                shown: None,
                in_system_folder: false,
                is_going: false,
                is_pending: false,
            };
            file.listed.name = desk.at(path).display().to_string();
            desk.jobs.0.overlay.now().mark_result(&mut file, false);
            file.is_going
        };
        let held = hold(&desk.at("b"));
        desk.end(desk.recycle(&["a", "b"]));
        desk.end(desk.shift(&["f", "b"], "to"));
        drop(held);
        desk.rename("c", "C2");
        let items = desk.items(&["h"]);
        desk.answer_all(desk.start(Action::Delete { items }), &[(GoOn, false)]);
        for path in ["a", r"f\d", r"f\e", "f", "c", "h"] {
            assert!(is_gone(path), "{path}");
        }
        for path in ["b", "C2", r"to\f\d", "to"] {
            assert!(!is_gone(path), "{path}");
        }
        desk.undo();
        assert!(is_gone("C2") && !is_gone("c"));
        desk.end(desk.copy(&["b"], "to"));
        desk.undo();
        assert!(is_gone(r"to\b") && !is_gone("b"));
    }

    /// Between the two halves of a replace, a stop may not leave the place empty.
    #[test]
    fn a_stop_while_a_file_is_replaced_brings_the_old_one_back() {
        let desk = Desk::new("jobs-stop-replace", &[r"from\x", "x"]);
        let before = desk.lines();
        let (app, running) = (desk.around.clone(), desk.jobs.add(Kind::Copy));
        running.stop();
        let mut work = Work::new(desk.jobs.0.clone(), running.clone(), &app);
        let put = desk.put(r"from\x", "x", crate::plan::Way::Copy);
        assert!(!work.replace(put, desk.at("x"), None));
        assert!(finish(&desk, work, &running).was_stopped);
        assert_eq!(desk.lines(), before);
        assert!(lock(&desk.jobs.0.done).is_empty());
        assert_eq!(lock(&desk.jobs.0.binned).len(), 1);
    }

    #[test]
    fn links_are_not_put_together() {
        let desk = Desk::new("jobs-links", &[r"far\x.txt", r"from\", r"to\l\y.txt"]);
        link(&desk.at(r"from\l"), &desk.at("far"));
        let job = desk.shift(&[r"from\l"], "to");
        let (asked, _) = desk.answer_all(job, &[(KeepBoth, false)]);
        assert_eq!(asked, ["l for l and 0"]);
        assert!(is_there(&desk.at(r"far\x.txt")) && !is_there(&desk.at(r"to\l\x.txt")));
    }

    #[test]
    fn a_replaced_file_comes_back_with_its_name_and_its_content() {
        let desk = Desk::new("jobs-replace", &[r"from\budget.txt", "Budget.TXT"]);
        let before = desk.lines();
        for is_move in [false, true] {
            let job = match is_move {
                true => desk.shift(&[r"from\budget.txt"], ""),
                false => desk.copy(&[r"from\budget.txt"], ""),
            };
            let (asked, outcome) = desk.answer_all(job, &[(Replace, false)]);
            assert_eq!(asked, ["budget.txt for Budget.TXT and 0"]);
            assert_eq!(outcome.made, [desk.at("budget.txt")]);
            assert!(desk.lines().contains(&r"budget.txt=from\budget.txt".into()));
            assert_eq!(desk.undo().failures, 0);
            assert_eq!(desk.lines(), before);
        }
    }

    #[test]
    fn when_the_new_file_fails_the_old_one_is_back() {
        let desk = Desk::new("jobs-replace-fails", &[r"from\x", r"from\y", "x", "y"]);
        let before = desk.lines();
        for is_move in [false, true] {
            let held = hold(&desk.at(r"from\x"));
            let paths = [r"from\x", r"from\y"];
            let job = match is_move {
                true => desk.shift(&paths, ""),
                false => desk.copy(&paths, ""),
            };
            let (_, outcome) = desk.answer_all(job, &[(Replace, true)]);
            drop(held);
            assert_eq!(reasons(&outcome), [("x", &Reason::InUse)]);
            assert!(desk.lines().contains(&r"y=from\y".into()));
            assert_eq!(fs::read_to_string(desk.at("x")).unwrap(), "x");
            desk.undo();
            assert_eq!(desk.lines(), before);
        }
        // An old file that is open stays, and so does the new one
        let held = hold(&desk.at("x"));
        let (_, outcome) = desk.answer_all(desk.shift(&[r"from\x"], ""), &[(Replace, false)]);
        drop(held);
        assert_eq!(reasons(&outcome), [("x", &Reason::InUse)]);
        assert_eq!(desk.lines(), before);
    }

    /// Windows can't work with a name that ends in a dot, so these can't go to the Recycle Bin.
    #[test]
    fn what_cannot_go_to_the_bin_is_only_replaced_after_a_yes() {
        let desk = Desk::new("jobs-replace-good", &[r"from\x.", r"from\y.", "x.", "y."]);
        let before = desk.lines();
        let paths = [r"from\x.", r"from\y."];
        let question = r#"2 4 ["x.", "y."] BadPath"#;

        let (id, _) = desk.question(desk.copy(&paths, ""));
        let (id, asked) = desk.question(desk.answer(id, Replace, true));
        assert_eq!(short(&asked), question);
        desk.jobs.get(id).unwrap().stop();
        let stopped = desk.wait(desk.start(Action::Undo), |stage| !is_busy(stage));
        assert_eq!(stopped.stage, Stage::Done(Outcome::default())); // nothing was done
        assert_eq!(desk.lines(), before);

        let held = hold(&exactly(&desk.at(r"from\x.")));
        let (asked, outcome) =
            desk.answer_all(desk.copy(&paths, ""), &[(Replace, true), (GoOn, false)]);
        drop(held);
        assert_eq!(asked[1], question);
        // The old one stays when the new one can't come
        assert_eq!(reasons(&outcome), [("x.", &Reason::InUse)]);
        let expected = [r"from\", r"from\x.", r"from\y.", "x.", r"y.=from\y."];
        assert_eq!(desk.lines(), expected);

        // A copy that can't go to the bin is only taken away after a yes as well
        let (asked, outcome) = desk.answer_all(desk.start(Action::Undo), &[(GoOn, false)]);
        assert_eq!(asked, [r#"1 7 ["y."] BadPath"#]);
        assert_eq!(outcome.failures, 0);
        assert_eq!(desk.lines(), expected[..4]);
    }

    #[test]
    fn a_move_that_fails_in_the_middle_loses_nothing() {
        let files = [r"f\1.txt", r"f\2.txt", r"f\sub\3.txt", r"to\f\old.txt"];
        let desk = Desk::new("jobs-middle", &files);
        let before = desk.lines();
        let held = hold(&desk.at(r"f\2.txt"));
        let outcome = desk.end(desk.shift(&["f"], "to"));
        drop(held);
        assert_eq!(reasons(&outcome), [("2.txt", &Reason::InUse)]);
        let expected = [
            r"f\",
            r"f\2.txt",
            r"to\",
            r"to\f\",
            r"to\f\1.txt=f\1.txt",
            r"to\f\old.txt",
            r"to\f\sub\",
            r"to\f\sub\3.txt=f\sub\3.txt",
        ];
        assert_eq!(desk.lines(), expected);

        // One of them can't go back. It is on the list for the next time, and nothing else is
        let held = hold(&desk.at(r"to\f\1.txt"));
        let outcome = desk.undo();
        drop(held);
        assert_eq!(reasons(&outcome), [("1.txt", &Reason::InUse)]);
        assert!(is_there(&desk.at(r"f\sub\3.txt")));
        assert_eq!(desk.undo().made, [desk.at(r"f\1.txt")]);
        assert_eq!(desk.lines(), before);
        assert_eq!(desk.undo(), Outcome::default());
    }

    /// Only the engine for other drives does these, and there is no second drive here.
    #[test]
    fn a_move_to_another_drive_can_end_half_way() {
        use crate::plan::Way::MoveByCopying;
        let desk = Desk::new("jobs-half", &[r"f\x", r"to\f\x", "g", r"to\g"]);
        let (app, running) = (desk.around.clone(), desk.jobs.add(Kind::Move));
        let mut work = Work::new(desk.jobs.0.clone(), running.clone(), &app);
        let left_out = LeftOut {
            path: desk.at(r"f\open.txt"),
            why: FileError::InUse,
        };
        let moved = Ok(Arrived {
            to: desk.at(r"to\f"),
            left_out: vec![left_out],
        });
        // The original is whole, so undo only takes the copy away
        assert!(work.has_arrived(desk.put("f", r"to\f", MoveByCopying), moved));
        // The original can be gone in part, so undo brings the copy back
        assert!(work.has_arrived(desk.put("g", r"to\g", MoveByCopying), Err(FileError::InUse)));
        // Somebody else's file
        assert!(!work.has_arrived(
            desk.put("g", r"to\g", MoveByCopying),
            Err(FileError::Exists)
        ));
        finish(&desk, work, &running);
        assert_eq!(desk.undo().failures, 0);
        assert_eq!(desk.lines(), [r"f\", r"f\x", r"g", r"g (2)=to\g", r"to\"]);
    }

    impl Desk {
        fn put(&self, from: &str, to: &str, way: crate::plan::Way) -> crate::plan::Put {
            crate::plan::Put {
                from: self.at(from),
                to: self.at(to),
                listed: klarsyn_winfs::details(&self.at(from)).unwrap(),
                way,
            }
        }
    }

    #[test]
    fn rows_go_before_the_files_and_come_back_when_that_fails() {
        let names: Vec<String> = (0..400).map(|number| format!("{number:03}")).collect();
        let names: Vec<&str> = names.iter().map(|name| &**name).collect();
        let desk = Desk::new("jobs-rows", &names);
        let (overlay, last) = (&desk.jobs.0.overlay, desk.at("399"));
        let held = hold(&desk.at("200"));
        let job = thread::scope(|scope| {
            let watcher = scope.spawn(|| {
                let start = Instant::now();
                while !overlay.is_going(&last) {
                    assert!(start.elapsed() < Duration::from_secs(5));
                }
                is_there(&last)
            });
            let job = desk.recycle(&names);
            assert!(watcher.join().unwrap(), "the file went before its row");
            job
        });
        let outcome = desk.end(job);
        drop(held);
        assert_eq!(reasons(&outcome), [("200", &Reason::InUse)]);
        assert!(!overlay.is_going(&desk.at("200")));
        assert_eq!(desk.lines(), ["200"]);
        assert_eq!(desk.undo().made.len(), 399);
        assert_eq!(desk.lines(), names);
    }

    #[test]
    fn new_rows_are_pending_until_the_job_is_done() {
        let names: Vec<String> = (0..400).map(|number| format!(r"f\{number}")).collect();
        let names: Vec<&str> = names.iter().map(|name| &**name).collect();
        let desk = Desk::new("jobs-pending", &names);
        fs::create_dir(desk.at("to")).unwrap();
        let (overlay, last) = (&desk.jobs.0.overlay, desk.at(r"to\399"));
        let job = thread::scope(|scope| {
            let watcher = scope.spawn(|| {
                let start = Instant::now();
                while !overlay.is_pending(&last) {
                    assert!(start.elapsed() < Duration::from_secs(5));
                }
                !is_there(&last)
            });
            let job = desk.copy(&names, "to");
            assert!(watcher.join().unwrap(), "the file came before its row");
            job
        });
        let outcome = desk.end(job);
        // The row that was pending is the one of the real file, so the list keeps its id
        assert!(outcome.made.contains(&last) && is_there(&last));
        assert!(!overlay.is_pending(&last));
    }

    /// Somebody presses Delete, or F8, more than once before the window has heard of the first time.
    #[test]
    fn a_second_job_for_the_same_files_does_nothing() {
        let names: Vec<String> = (0..300).map(|number| format!(r"f\{number}")).collect();
        let names: Vec<&str> = names.iter().map(|name| &**name).collect();
        let desk = Desk::new("jobs-twice", &names);
        let other = Desk::new("jobs-twice-into", &[]);
        let before = desk.lines();
        for is_move in [false, true] {
            let start = || {
                let (items, into) = (desk.items(&names), other.at(""));
                desk.start(match is_move {
                    true => Action::Move { items, into },
                    false => Action::Recycle { items },
                })
            };
            thread::scope(|scope| {
                for _ in 0..4 {
                    scope.spawn(|| assert_eq!(desk.wait_alone(start()).failed, []));
                }
            });
            // And once more, after the first one is done
            let outcome = desk.end(start());
            assert_eq!(outcome, Outcome::default());
            assert_eq!(desk.lines(), [r"f\"]);
            while !lock(&desk.jobs.0.done).is_empty() {
                assert_eq!(desk.undo().failures, 0);
            }
            assert_eq!(desk.lines(), before);
        }
        // What another program has taken is still missed
        fs::remove_file(desk.at(r"f\7")).unwrap();
        let outcome = desk.end(desk.recycle(&names[7..8]));
        assert_eq!(reasons(&outcome), [("7", &Reason::Gone)]);
    }

    #[test]
    fn every_job_is_listed_until_it_has_told_that_it_is_done() {
        let desk = Desk::new("jobs-told", &[]);
        // A small one is told by the answer to its start. There is nothing smaller than this
        let job = desk.start(Action::Undo);
        assert!(matches!(job.stage, Stage::Done(_)));
        assert!(desk.jobs.all().is_empty());

        let undoing = lock(&desk.jobs.0.undoing);
        thread::scope(|scope| {
            let starting = scope.spawn(|| desk.start(Action::Undo));
            let start = Instant::now();
            while desk.jobs.all().is_empty() {
                assert!(
                    start.elapsed() < PATIENCE,
                    "it isn't listed before it has started"
                );
            }
            let job = starting.join().unwrap();
            assert_eq!(desk.jobs.all(), [job]);
        });
        drop(undoing);
        let start = Instant::now();
        let told = loop {
            let jobs = desk.jobs.all();
            assert_eq!(jobs.len(), 1);
            if matches!(jobs[0].stage, Stage::Done(_)) {
                break jobs;
            }
            assert!(start.elapsed() < Duration::from_secs(5));
        };
        assert_eq!(told[0].stage, Stage::Done(Outcome::default()));
        assert!(desk.jobs.all().is_empty());

        // Either the start tells that a job is done, or one of the later answers does
        let told = Mutex::new(Vec::new());
        let tell = |jobs: Vec<Job>| {
            let done = jobs
                .into_iter()
                .filter(|job| matches!(job.stage, Stage::Done(_)));
            lock(&told).extend(done.map(|job| job.id));
        };
        thread::scope(|scope| {
            let starting = scope.spawn(|| {
                for _ in 0..300 {
                    tell(vec![desk.start(Action::Undo)]);
                }
            });
            while !starting.is_finished() {
                tell(desk.jobs.all());
            }
        });
        tell(desk.jobs.all());
        let mut told = lock(&told).clone();
        told.sort_unstable();
        let first = told[0];
        assert_eq!(told, (first..first + 300).collect::<Vec<_>>());
    }

    #[test]
    fn what_cannot_go_to_the_bin_is_only_deleted_after_a_yes() {
        let desk = Desk::new("jobs-bin", &["a.txt", r"f\dot.", "nul."]);
        let before = desk.lines();
        let overlay = &desk.jobs.0.overlay;
        let all = ["a.txt", "f", "nul."];
        let (id, question) = desk.question(desk.recycle(&all));
        // Six bytes in `f\dot.`, and four in `nul.`
        assert_eq!(short(&question), r#"3 10 ["f", "nul."] BadPath"#);
        assert!(all.iter().all(|path| !overlay.is_going(&desk.at(path))));
        desk.jobs.get(id).unwrap().stop();
        let stopped = desk.jobs.get(id).unwrap();
        stopped.wait_a_moment();
        let outcome = Outcome {
            was_stopped: true,
            ..Outcome::default()
        };
        assert_eq!(stopped.tell().stage, Stage::Done(outcome));
        assert_eq!(desk.lines(), before);

        let (_, outcome) = desk.answer_all(desk.recycle(&all), &[(GoOn, false)]);
        assert_eq!(outcome, undoable());
        assert!(desk.lines().is_empty());
        // Only the one in the bin can come back
        assert_eq!(desk.undo().made, [desk.at("a.txt")]);
        assert_eq!(desk.lines(), ["a.txt"]);
    }

    #[test]
    fn every_reason_has_a_question_of_its_own() {
        use NoBin::{BadPath, NoBin as None, TooLarge, Unread};
        let desk = Desk::new(
            "jobs-reasons",
            &["big", r"stick\sub\", r"large\a", "secret"],
        );
        let others = [("big", TooLarge), ("stick", None), ("large", TooLarge)];
        let others = others.into_iter().chain([("secret", Unread)]);
        let others = others.map(|(name, why)| {
            let contents = Contents::of(&desk.at(name), &Progress::default());
            (contents.unwrap(), why)
        });
        let others: Vec<_> = others.collect();
        assert!(others.iter().all(|(_, why)| *why != BadPath));
        let asked = crate::work::questions_for_good(others.iter());
        let asked: Vec<String> = asked.iter().map(short).collect();
        let expected = [
            r#"3 10 ["big", "large"] TooLarge"#,
            r#"1 6 ["secret"] Unread"#,
            r#"2 0 ["stick"] NoBin"#,
        ];
        assert_eq!(asked, expected);
    }

    #[test]
    fn deleting_for_good_always_asks() {
        let desk = Desk::new("jobs-delete", &["a", r"f\b", r"f\c"]);
        let before = desk.lines();
        let delete = || Action::Delete {
            items: desk.items(&["a", "f"]),
        };
        let (id, question) = desk.question(desk.start(delete()));
        assert_eq!(short(&question), r#"4 7 ["a", "f"] Wanted"#);
        assert!(!desk.jobs.0.overlay.is_going(&desk.at("a")));
        // Not an answer to this question
        assert!(matches!(
            desk.answer(id, Replace, false).stage,
            Stage::Asking { .. }
        ));
        desk.jobs.get(id).unwrap().stop();
        assert_eq!(desk.lines(), before);

        let held = hold(&desk.at("a"));
        let (_, outcome) = desk.answer_all(desk.start(delete()), &[(GoOn, false)]);
        drop(held);
        assert_eq!(reasons(&outcome), [("a", &Reason::InUse)]);
        assert_eq!(desk.lines(), ["a"]);
        assert_eq!(desk.undo(), Outcome::default()); // nothing to take back
    }

    #[test]
    fn files_of_the_system_are_asked_about_first() {
        let desk = Desk::new("jobs-system", &["mine", r"app\tool.", r"app\x"]);
        lock(&desk.around.0).system = vec![desk.at(r"app\tool."), desk.at(r"app\x")];
        let all = ["mine", r"app\tool.", r"app\x"];
        let answers = [(GoOn, false), (GoOn, false)];
        let (asked, _) = desk.answer_all(desk.recycle(&all), &answers);
        let expected = [r#"2 ["tool.", "x"]"#, r#"1 9 ["tool."] BadPath"#];
        assert_eq!(asked, expected);
        assert_eq!(desk.lines(), [r"app\"]);
    }

    #[test]
    fn a_new_name_must_be_allowed_and_free() {
        let desk = Desk::new("jobs-rename", &["a.txt", "b.txt", r"f\x"]);
        let before = desk.lines();
        for (name, reason) in [
            ("b.txt", Reason::Exists),
            ("B.TXT", Reason::Exists),
            ("f", Reason::Exists),
            ("", Reason::BadName),
            (r"f\a", Reason::BadName),
            ("a.", Reason::BadName),
            ("a:b", Reason::BadName),
        ] {
            let outcome = desk.rename("a.txt", name);
            assert_eq!(reasons(&outcome), [("a.txt", &reason)], "{name}");
        }
        assert_eq!(
            reasons(&desk.rename("gone", "x")),
            [("gone", &Reason::Gone)]
        );
        assert_eq!(desk.rename("a.txt", "a.txt"), Outcome::default());
        assert_eq!(desk.lines(), before);

        assert_eq!(desk.rename("a.txt", "A.txt").made, [desk.at("A.txt")]);
        assert!(desk.lines().contains(&"A.txt=a.txt".into()));
        desk.rename("f", "g");
        desk.undo();
        desk.undo();
        assert_eq!(desk.lines(), before);
    }

    #[test]
    fn new_files_get_the_next_free_name() {
        let desk = Desk::new("jobs-new", &["New folder", "New (2).txt", "new.txt"]);
        let before = desk.lines();
        let make = |name: &str, is_folder| {
            let (folder, name) = (desk.at(""), name.to_owned());
            desk.end(desk.start(match is_folder {
                true => Action::NewFolder { folder, name },
                false => Action::NewFile { folder, name },
            }))
        };
        assert_eq!(make("New folder", true).made, [desk.at("New folder (2)")]);
        assert_eq!(make("New.txt", false).made, [desk.at("New (3).txt")]);
        for name in ["a:b", "", "..", "a/b"] {
            assert_eq!(make(name, false).failed[0].reason, Reason::BadName);
        }
        assert_eq!(desk.lines().len(), before.len() + 2);
        desk.undo();
        desk.undo();
        assert_eq!(desk.lines(), before);
    }

    #[test]
    fn files_that_were_cut_can_be_pasted_once() {
        let desk = Desk::new("jobs-paste", &["a", "b", r"to\b"]);
        let clip = |is_cut| {
            let Items::Paths(paths) = desk.items(&["a", "b"]) else {
                return;
            };
            let mut around = lock(&desk.around.0);
            around.clipped = Some(Clipped { paths, is_cut });
            around.number += 1;
        };
        let paste = || {
            let into = desk.at("to");
            desk.start(Action::Paste { into })
        };
        let is_clipped = || lock(&desk.around.0).clipped.is_some();

        assert_eq!(desk.end(paste()), Outcome::default());
        clip(false);
        let job = paste();
        assert_eq!(job.kind, Kind::Copy);
        desk.answer_all(job, &[(Skip, false)]);
        assert!(is_clipped() && is_there(&desk.at("a")));
        desk.undo();

        clip(true);
        let (id, _) = desk.question(paste());
        desk.jobs.get(id).unwrap().stop();
        while !desk.jobs.all().is_empty() {}
        assert!(
            is_clipped(),
            "nothing was moved, so they can be pasted later"
        );
        let job = paste();
        assert_eq!(job.kind, Kind::Move);
        desk.answer_all(job, &[(Skip, false)]);
        assert!(!is_clipped() && !is_there(&desk.at("a")));
        desk.undo();

        // Something else came on the clipboard in the meantime
        clip(true);
        let (id, _) = desk.question(paste());
        clip(false);
        desk.end(desk.answer(id, Skip, false));
        assert!(is_clipped() && !is_there(&desk.at("a")));
    }

    #[test]
    fn undo_works_around_what_has_changed_since() {
        let files = ["a.txt", "b.txt", r"f\sub\x", r"to\", r"g\1", r"g\2"];
        let desk = Desk::new("jobs-changed", &files);
        // Another file has the name, and also the next one
        desk.end(desk.shift(&["a.txt"], "to"));
        desk.write("a.txt", "another one");
        desk.write("a (2).txt", "and one more");
        assert_eq!(desk.undo().made, [desk.at("a (3).txt")]);
        desk.end(desk.recycle(&["b.txt"]));
        desk.write("b.txt", "another one");
        assert_eq!(desk.undo().made, [desk.at("b (2).txt")]);

        // The folders above are gone
        for job in [
            |desk: &Desk| desk.recycle(&[r"f\sub\x"]),
            |desk: &Desk| desk.shift(&[r"f\sub\x"], "to"),
        ] {
            desk.end(job(&desk));
            fs::remove_dir_all(desk.at("f")).unwrap();
            assert_eq!(desk.undo().made, [desk.at(r"f\sub\x")]);
        }

        // Somebody has deleted it for good. That may not be in the way of what was done before
        desk.end(desk.shift(&[r"g\1"], "to"));
        desk.end(desk.shift(&[r"g\2"], "to"));
        fs::remove_file(desk.at(r"to\2")).unwrap();
        desk.end(desk.recycle(&["a.txt"]));
        empty(lock(&desk.jobs.0.binned).last().unwrap());
        assert_eq!(reasons(&desk.undo()), [("a.txt", &Reason::Gone)]);
        assert_eq!(reasons(&desk.undo()), [("2", &Reason::Gone)]);
        assert_eq!(desk.undo().made, [desk.at(r"g\1")]);
        assert_eq!(desk.undo(), Outcome::default());
    }

    /// The new file has the place of the old one, so nothing may come back before it is away.
    #[test]
    fn an_old_file_waits_for_the_one_that_took_its_place() {
        let desk = Desk::new("jobs-waits", &[r"from\x", "x"]);
        let before = desk.lines();
        for is_move in [true, false] {
            let job = match is_move {
                true => desk.shift(&[r"from\x"], ""),
                false => desk.copy(&[r"from\x"], ""),
            };
            desk.answer_all(job, &[(Replace, false)]);
            let held = hold(&desk.at("x"));
            assert_eq!(reasons(&desk.undo()), [("x", &Reason::InUse)]);
            drop(held);
            assert!(desk.lines().contains(&r"x=from\x".into()));
            assert_eq!(desk.undo().failures, 0);
            assert_eq!(desk.lines(), before);
        }
    }

    #[test]
    fn a_question_waits_for_an_answer_that_is_meant_for_it() {
        let desk = Desk::new("jobs-late", &[r"from\a", r"from\b", "a", "b"]);
        let (id, first) = desk.question(desk.copy(&[r"from\a", r"from\b"], ""));
        thread::sleep(2 * PATIENCE);
        let again = desk.jobs.all();
        assert_eq!(again[0].stage, Stage::Asking { question: first });
        // A double click may not answer a question that nobody has seen yet
        let running = desk.jobs.get(id).unwrap();
        running.answer(Skip, false);
        running.wait_a_moment();
        running.answer(Replace, false);
        let job = running.tell();
        assert!(
            matches!(&job.stage, Stage::Asking { question } if short(question).starts_with('b'))
        );
        // The window asks at once, and may not get the question again that it has just answered
        running.answer(KeepBoth, false);
        let job = running.tell();
        assert!(!matches!(job.stage, Stage::Asking { .. }), "{job:?}");
        drop(running);
        desk.wait_alone(job);
        assert_eq!(desk.jobs.all().len(), 1);
        assert_eq!(desk.lines()[..3], ["a", "b", r"b (2)=from\b"]);
        // The job is gone, and an answer or a stop for it does nothing
        assert!(desk.jobs.get(id).is_none() && desk.jobs.all().is_empty());
    }

    #[test]
    fn two_jobs_go_on_at_the_same_time() {
        let desk = Desk::new("jobs-two", &[r"from\a", "a", "b", r"f\c"]);
        let (waiting, _) = desk.question(desk.copy(&[r"from\a"], ""));
        let other = desk.recycle(&["b"]);
        assert!(other.id != waiting && desk.end(other).failures == 0);
        let jobs = desk.jobs.all();
        assert_eq!((jobs.len(), jobs[0].id), (1, waiting));
        desk.end(desk.answer(waiting, Replace, false));
        // The one that was done last is undone first
        assert!(desk.undo().failures == 0 && !is_there(&desk.at("b")));
        assert!(desk.undo().failures == 0 && is_there(&desk.at("b")));

        // Many at once, and every one of them is told once
        let desk = &desk;
        thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    desk.start(Action::Copy {
                        items: desk.items(&["f"]),
                        into: desk.at("from"),
                    })
                });
            }
        });
        let start = Instant::now();
        while lock(&desk.jobs.0.known)
            .jobs
            .iter()
            .any(|job| !job.is_over() && !job.has_news())
        {
            assert!(start.elapsed() < Duration::from_secs(5));
        }
        assert_eq!(fs::read_to_string(desk.at(r"from\f\c")).unwrap(), r"f\c");
        for job in desk.jobs.all() {
            desk.jobs.get(job.id).inspect(|running| running.stop());
        }
    }

    #[test]
    fn a_job_that_is_stopped_can_be_undone_up_to_there() {
        let names: Vec<String> = (0..3000).map(|number| format!(r"f\{number}")).collect();
        let names: Vec<&str> = names.iter().map(|name| &**name).collect();
        let desk = Desk::new("jobs-stop", &names);
        fs::create_dir(desk.at("to")).unwrap();
        let before = desk.lines();
        let job = desk.wait(
            desk.copy(&names, "to"),
            |stage| matches!(stage, Stage::Working { done, .. } if done.files > 0),
        );
        let Stage::Working { done, all, name } = job.stage else {
            return;
        };
        assert_eq!(all.files, 3000);
        assert!(done.files < 3000 && done.bytes < all.bytes && !name.is_empty());
        desk.jobs.get(job.id).unwrap().stop();
        let outcome = match desk.jobs.get(job.id) {
            Some(running) => {
                running.wait_a_moment();
                desk.jobs.all().remove(0)
            }
            None => return,
        };
        let outcome = desk.end(outcome);
        assert!(outcome.was_stopped && outcome.failures == 0);
        let copied = desk.lines().len() - before.len();
        assert!((1..3000).contains(&copied), "{copied}");
        assert_eq!(desk.undo().failures, 0);
        assert_eq!(desk.lines(), before);
    }

    #[test]
    fn a_closed_window_comes_back_when_there_is_something_to_see() {
        let desk = Desk::new("jobs-close", &["a", r"to\a", "b", "c"]);
        let around = &desk.around;
        let window = || lock(&around.0).window.clone();
        assert!(!desk.jobs.close_window(around) && window().is_empty());
        // A question that is open keeps the window there
        let (id, _) = desk.question(desk.copy(&["a"], "to"));
        assert!(desk.jobs.close_window(around) && window().is_empty());

        // While this one waits for its turn, nothing has to be seen
        let busy = |action| {
            lock(&around.0).window.clear();
            let undoing = lock(&desk.jobs.0.undoing);
            let waiting = desk.start(Action::Undo);
            assert!(desk.jobs.close_window(around));
            assert_eq!(window(), ["hidden"]);
            lock(&around.0).window.clear();
            let job = desk.start(action);
            (undoing, waiting, job)
        };
        desk.end(desk.answer(id, Skip, false));
        let into = desk.at("to");
        let (undoing, undo, job) = busy(Action::Copy {
            items: desk.items(&["a"]),
            into: into.clone(),
        });
        assert_eq!(window(), ["shown"]);
        drop(undoing);
        desk.end(undo);
        assert_eq!(window(), ["shown"]); // it was opened again, so the program goes on
        let (id, _) = desk.question(job);
        desk.end(desk.answer(id, Skip, false));

        let (undoing, undo, _) = busy(Action::Rename {
            path: desk.at("gone"),
            name: "new".into(),
        });
        assert_eq!(window().last(), Some(&"shown"));
        drop(undoing);
        desk.end(undo);

        let (undoing, _, _) = busy(Action::Recycle {
            items: desk.items(&["b"]),
        });
        assert!(window().is_empty(), "the other one is still going on");
        drop(undoing);
        // Nobody asks how far the jobs are, because the page sleeps
        let start = Instant::now();
        while window().is_empty() {
            assert!(start.elapsed() < Duration::from_secs(5));
        }
        assert_eq!(window(), ["ended"]);
    }

    /// Only asks which files it would be, so nothing happens to the drive when this goes wrong.
    #[test]
    fn a_whole_drive_is_refused() {
        let desk = Desk::new("jobs-drive", &[]);
        let (app, running) = (desk.around.clone(), desk.jobs.add(Kind::Delete));
        let mut work = Work::new(desk.jobs.0.clone(), running, &app);
        let paths = [r"C:\", "C:", "a", r"C:\a"].map(PathBuf::from);
        let files = work.files(Items::Paths(paths.into()));
        assert_eq!(files, chosen(vec![PathBuf::from(r"C:\a")]));
    }

    #[test]
    fn a_missing_folder_or_file_is_refused() {
        let desk = Desk::new("jobs-refused", &["a"]);
        let outcome = desk.end(desk.shift(&["a"], "missing"));
        assert_eq!(reasons(&outcome), [("", &Reason::Gone)]);
        let outcome = desk.end(desk.copy(&["a"], "a"));
        assert_eq!(reasons(&outcome), [("", &Reason::Gone)]);
        let outcome = desk.end(desk.copy(&["nothing", "a"], ""));
        let nothing = Failed {
            name: "nothing".into(),
            reason: Reason::Gone,
        };
        assert_eq!((outcome.failed, outcome.failures), (vec![nothing], 1));
        assert_eq!(desk.lines(), ["a", "a (2)=a"]);
    }

    // Rules that could break without any other test noticing

    /// Whoever doesn't hear of it deletes the original, and then that file is gone.
    #[test]
    fn what_was_not_copied_in_a_folder_is_told() {
        let files = [r"f\open", r"f\x", r"g\sub\y", r"to\g\sub\"];
        let desk = Desk::new("jobs-left-out", &files);
        let held = hold(&desk.at(r"f\open"));
        let outcome = desk.end(desk.copy(&["f"], "to"));
        drop(held);
        assert_eq!(reasons(&outcome), [("open", &Reason::InUse)]);
        assert!(is_there(&desk.at(r"to\f\x")) && !is_there(&desk.at(r"to\f\open")));

        // A folder that nobody can look into, when two folders are put together
        let mut options = OpenOptions::new();
        let options = options.read(true).share_mode(0).custom_flags(0x0200_0000); // also for folders
        let held = options.open(desk.at(r"g\sub")).unwrap();
        let copied = desk.end(desk.copy(&["g"], "to"));
        let moved = desk.end(desk.shift(&["g"], "to"));
        drop(held);
        for outcome in [copied, moved] {
            assert_eq!(reasons(&outcome), [("sub", &Reason::InUse)]);
        }
        assert!(is_there(&desk.at(r"g\sub\y")));
    }

    /// What `Work` has heard of until now, as the window would get it.
    fn finish(desk: &Desk, work: Work, running: &Running) -> Outcome {
        // There is nothing on the clipboard, so this does nothing else
        work.run(Action::Paste { into: desk.at("") });
        match running.tell().stage {
            Stage::Done(outcome) => outcome,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_move_that_ended_half_way_is_told_and_only_takes_back_its_own_files() {
        use crate::plan::Way::{Move, MoveByCopying};
        let files = ["f", "g", "h", "i", r"to\f", r"to\g", r"to\h", r"to\i"];
        let desk = Desk::new("jobs-half-told", &files);
        let (app, running) = (desk.around.clone(), desk.jobs.add(Kind::Move));
        let mut work = Work::new(desk.jobs.0.clone(), running.clone(), &app);
        let left_out = vec![LeftOut {
            path: desk.at(r"f\open.txt"),
            why: FileError::InUse,
        }];
        let to = desk.at(r"to\f");
        let only_copied = Ok(Arrived { to, left_out });
        work.has_arrived(desk.put("f", r"to\f", MoveByCopying), only_copied);
        work.has_arrived(desk.put("g", r"to\g", MoveByCopying), Err(FileError::InUse));
        // On the same drive nothing ends half way, so what is there is somebody else's file
        assert!(!work.has_arrived(desk.put("h", r"to\h", Move), Err(FileError::InUse)));
        // And so is this, because another program took the name at the last moment
        let put = desk.put("i", r"to\i", Move);
        let to = desk.at(r"to\i (2)");
        fs::rename(desk.at("i"), &to).unwrap();
        let left_out = Vec::new();
        work.has_arrived(put, Ok(Arrived { to, left_out }));

        let outcome = finish(&desk, work, &running);
        let in_use = ["open.txt", "g", "h"].map(|name| (name, &Reason::InUse));
        // Or nobody knows that `f` is in both places now
        assert_eq!(reasons(&outcome)[0], ("f", &Reason::OnlyCopied));
        assert_eq!(reasons(&outcome)[1..], in_use);
        assert_eq!(desk.undo().failures, 0);
        let after = ["f", "g", r"g (2)=to\g", "h", "i", r"to\", r"to\h", r"to\i"];
        assert_eq!(desk.lines(), after);
    }

    /// One of them can't go to the Recycle Bin. That says nothing about the others.
    #[test]
    fn a_yes_only_counts_for_the_files_in_the_question() {
        let files = [r"from\a", r"from\new", r"from\x.", "a", "x."];
        let desk = Desk::new("jobs-yes", &files);
        let before = desk.lines();
        let (id, _) = desk.question(desk.copy(&files[..3], ""));
        let (id, question) = desk.question(desk.answer(id, Replace, true));
        assert_eq!(short(&question), r#"1 2 ["x."] BadPath"#);
        assert_eq!(desk.lines(), before, "every question comes first");
        assert_eq!(desk.end(desk.answer(id, GoOn, false)).failures, 0);

        let (asked, outcome) = desk.answer_all(desk.start(Action::Undo), &[(GoOn, false)]);
        assert_eq!(asked, [r#"1 7 ["x."] BadPath"#]);
        assert_eq!(outcome.failures, 0);
        // The old `a` is back from the bin, and the copies are in it
        assert_eq!(desk.lines(), before[..5]);
        assert_eq!(sorted(binned(&desk)), [r"from\a", r"from\new"]);
    }

    #[test]
    fn an_old_file_that_nobody_was_asked_about_stays() {
        let desk = Desk::new("jobs-not-asked", &[r"from\x.", "x."]);
        let before = desk.lines();
        let (app, running) = (desk.around.clone(), desk.jobs.add(Kind::Copy));
        let mut work = Work::new(desk.jobs.0.clone(), running.clone(), &app);
        let put = desk.put(r"from\x.", "x.", crate::plan::Way::Copy);
        assert!(!work.replace(put, desk.at("x."), None));
        let outcome = finish(&desk, work, &running);
        assert_eq!(reasons(&outcome), [("x.", &Reason::BadName)]);
        assert_eq!(desk.lines(), before);
    }

    /// Nobody knows how long an answer takes, and the files can be others by then.
    #[test]
    fn files_are_looked_at_again_after_a_question() {
        let desk = Desk::new("jobs-again", &["dot.", r"g\a"]);
        let (id, question) = desk.question(desk.recycle(&["dot.", "g"]));
        assert_eq!(short(&question), r#"1 4 ["dot."] BadPath"#);
        desk.write(r"g\late.", "late");
        let before = desk.lines();
        let (id, question) = desk.question(desk.answer(id, GoOn, false));
        assert_eq!(short(&question), r#"3 7 ["g"] BadPath"#);
        let running = desk.jobs.get(id).unwrap();
        running.stop();
        assert!(desk.wait_alone(running.tell()).was_stopped);
        assert_eq!(desk.lines(), before);
    }

    /// Whoever doesn't want to lose a copy for good can still take everything back later.
    #[test]
    fn an_undo_that_was_stopped_can_be_done_again() {
        let desk = Desk::new("jobs-undo-again", &[r"from\x", r"from\y.", "x"]);
        let before = desk.lines();
        let job = desk.copy(&[r"from\x", r"from\y."], "");
        desk.answer_all(job, &[(Replace, false)]);
        let after = desk.lines();
        let (id, _) = desk.question(desk.start(Action::Undo));
        let running = desk.jobs.get(id).unwrap();
        running.stop();
        assert!(desk.wait_alone(running.tell()).was_stopped);
        assert_eq!(desk.lines(), after);
        let (asked, outcome) = desk.answer_all(desk.start(Action::Undo), &[(GoOn, false)]);
        assert_eq!(asked, [r#"1 7 ["y."] BadPath"#]);
        assert_eq!(outcome.failures, 0);
        assert_eq!(desk.lines(), before);
    }

    #[test]
    fn what_cannot_come_out_of_the_bin_now_comes_out_the_next_time() {
        let desk = Desk::new("jobs-bin-again", &["a"]);
        desk.end(desk.recycle(&["a"]));
        let bin = lock(&desk.jobs.0.binned)[0].clone();
        let held = hold(&exactly(bin.place()));
        assert_eq!(reasons(&desk.undo()), [("a", &Reason::InUse)]);
        drop(held);
        assert_eq!(desk.undo().made, [desk.at("a")]);
        assert_eq!(desk.lines(), ["a"]);
    }

    /// The new file didn't come, and another program has taken the place of the old one.
    #[test]
    fn an_old_file_that_cannot_come_back_is_told_and_comes_back_with_undo() {
        let desk = Desk::new("jobs-place-taken", &["x"]);
        let old = desk.at("x");
        // Large enough that the copy is still going on when it is stopped
        let large = File::create(desk.at("large")).unwrap();
        large.set_len(1 << 30).unwrap();
        drop(large);
        let (app, running) = (desk.around.clone(), desk.jobs.add(Kind::Copy));
        let mut work = Work::new(desk.jobs.0.clone(), running.clone(), &app);
        let put = desk.put("large", "new", crate::plan::Way::Copy);
        thread::scope(|scope| {
            scope.spawn(|| {
                let start = Instant::now();
                while is_there(&old) {
                    assert!(start.elapsed() < Duration::from_secs(5));
                }
                fs::write(&old, "another one").unwrap();
                running.stop();
            });
            assert!(!work.replace(put, old.clone(), None));
        });
        let outcome = finish(&desk, work, &running);
        assert_eq!(reasons(&outcome), [("x", &Reason::Exists)]);
        assert_eq!(desk.undo().made, [desk.at("x (2)")]);
        fs::remove_file(desk.at("large")).unwrap();
        assert_eq!(desk.lines(), ["x=another one", "x (2)=x"]);
    }

    /// The files would go to a place that nobody has chosen.
    #[test]
    fn nothing_is_put_into_what_a_link_leads_to() {
        let files = [r"from\l\x.txt", r"far\x.txt", r"to\"];
        let desk = Desk::new("jobs-link-target", &files);
        link(&desk.at(r"to\l"), &desk.at("far"));
        let before = desk.lines();
        for is_move in [false, true] {
            let job = match is_move {
                true => desk.shift(&[r"from\l"], "to"),
                false => desk.copy(&[r"from\l"], "to"),
            };
            let (asked, outcome) = desk.answer_all(job, &[(Replace, false)]);
            assert_eq!(asked, ["l for l and 0"]);
            assert_eq!(outcome.failures, 0);
            let lines = desk.lines();
            for line in [r"far\x.txt", r"to\l\", r"to\l\x.txt=from\l\x.txt"] {
                assert!(lines.contains(&line.to_owned()), "{line} in {lines:?}");
            }
            assert_eq!(desk.undo().failures, 0);
            assert_eq!(desk.lines(), before);
        }
    }

    #[test]
    fn only_a_move_takes_empty_folders_away() {
        let desk = Desk::new("jobs-empty", &[r"from\f\sub\", r"to\f\sub\"]);
        let before = desk.lines();
        assert_eq!(desk.end(desk.copy(&[r"from\f"], "to")), Outcome::default());
        assert_eq!(desk.lines(), before);
        assert_eq!(desk.end(desk.shift(&[r"from\f"], "to")), undoable());
        assert_eq!(desk.lines(), [r"from\", r"to\", r"to\f\", r"to\f\sub\"]);
        assert_eq!(desk.undo().failures, 0);
        assert_eq!(desk.lines(), before);
    }

    /// Somebody decides by these which of the two goes.
    #[test]
    fn a_question_has_the_size_and_the_date_of_each_file() {
        let desk = Desk::new("jobs-details", &[r"from\a", "a"]);
        for (path, date) in [(r"from\a", 2_000), ("a", 1_000)] {
            let file = OpenOptions::new().write(true).open(desk.at(path)).unwrap();
            file.set_modified(UNIX_EPOCH + Duration::from_secs(date))
                .unwrap();
        }
        let (_, question) = desk.question(desk.copy(&[r"from\a"], ""));
        let Question::SameName { new, old, .. } = question else {
            panic!("{question:?}");
        };
        let path = |path: &str| desk.at(path).display().to_string();
        assert_eq!(
            (new.path, new.size, new.modified),
            (path(r"from\a"), 6, 2_000)
        );
        assert_eq!((old.path, old.size, old.modified), (path("a"), 1, 1_000));
    }

    /// Only what another job has just taken away can be missing without a word.
    #[test]
    fn a_path_that_was_just_emptied_is_no_excuse_for_something_else() {
        let desk = Desk::new("jobs-excuse", &["a", r"to\"]);
        desk.end(desk.recycle(&["a"]));
        let outcome = desk.end(desk.copy(&["a"], "to"));
        assert_eq!(reasons(&outcome), [("a", &Reason::Gone)]);
        desk.write("a", "a new one");
        let held = hold(&desk.at("a"));
        let recycled = desk.end(desk.recycle(&["a"]));
        let moved = desk.end(desk.shift(&["a"], "to"));
        drop(held);
        for outcome in [recycled, moved] {
            assert_eq!(reasons(&outcome), [("a", &Reason::InUse)]);
        }
        assert_eq!(desk.lines(), ["a=a new one", r"to\"]);
    }

    #[test]
    fn files_that_another_job_is_busy_with_are_left_alone_and_no_others() {
        let desk = Desk::new("jobs-busy", &[r"f\x", "f2"]);
        desk.jobs.0.overlay.set(99, vec![desk.at("f")], vec![]);
        desk.end(desk.recycle(&[r"f\x"]));
        desk.end(desk.shift(&[r"f\x"], ""));
        assert_eq!(desk.lines(), [r"f\", "f2", r"f\x"]);
        desk.end(desk.recycle(&["f2"]));
        assert_eq!(desk.lines(), [r"f\", r"f\x"]);
    }

    #[test]
    fn files_that_were_cut_can_be_pasted_again_when_that_failed() {
        let desk = Desk::new("jobs-paste-fails", &["a", r"to\"]);
        let (paths, is_cut) = (vec![desk.at("a")], true);
        lock(&desk.around.0).clipped = Some(Clipped { paths, is_cut });
        let held = hold(&desk.at("a"));
        let into = desk.at("to");
        let outcome = desk.end(desk.start(Action::Paste { into }));
        drop(held);
        assert_eq!(reasons(&outcome), [("a", &Reason::InUse)]);
        assert!(lock(&desk.around.0).clipped.is_some());
    }

    #[test]
    fn everything_that_failed_is_counted() {
        let desk = Desk::new("jobs-count", &[]);
        let names: Vec<String> = (0..101).map(|number| number.to_string()).collect();
        let names: Vec<&str> = names.iter().map(|name| &**name).collect();
        let outcome = desk.end(desk.copy(&names, ""));
        assert_eq!((outcome.failures, outcome.failed.len()), (101, 100));
    }

    /// Every file means the one that had this path when somebody chose it.
    #[test]
    fn a_file_that_is_chosen_and_replaced_arrives_with_its_old_content() {
        let files = [r"from\f\x", r"into\f\x", r"into\x"];
        // The address that somebody has typed can have other capitals than the results
        for (is_move, chosen) in [
            (false, r"into\f\x"),
            (true, r"into\f\x"),
            (true, r"INTO\F\x"),
        ] {
            let desk = Desk::new("jobs-chosen-replaced", &files);
            let paths = [r"from\f", chosen];
            let job = match is_move {
                true => desk.shift(&paths, "into"),
                false => desk.copy(&paths, "into"),
            };
            let (_, outcome) = desk.answer_all(job, &[(Replace, true)]);
            assert_eq!(outcome.failures, 0);
            let lines = desk.lines();
            assert!(lines.contains(&r"into\f\x=from\f\x".into()), "{lines:?}");
            assert!(lines.contains(&r"into\x=into\f\x".into()), "{lines:?}");
        }
    }

    /// Such as the one that says that a folder has its own icon, or that it is hidden.
    #[test]
    fn a_folder_that_comes_back_has_its_attributes() {
        use std::os::windows::fs::MetadataExt;
        let desk = Desk::new("jobs-attributes", &[r"from\f\a", r"to\f\b"]);
        let folder = desk.at(r"from\f");
        let marked = Command::new("attrib")
            .args(["+r", "+h"])
            .arg(&folder)
            .output();
        assert!(marked.unwrap().status.success());
        let attributes = || fs::metadata(&folder).unwrap().file_attributes() & 0x3;
        assert_eq!(attributes(), 0x3);
        desk.end(desk.shift(&[r"from\f"], "to"));
        assert!(!is_there(&folder));
        assert_eq!(desk.undo().failures, 0);
        assert_eq!(attributes(), 0x3);
    }

    /// This is what comes from a folder on the network that has no letter. There is nothing at this
    /// address, so nothing is asked of another computer.
    #[test]
    fn the_reason_for_a_network_folder_is_not_its_name() {
        let desk = Desk::new("jobs-network", &["a"]);
        let items = Items::Paths(vec![r"\\localhost\no such share\a.txt".into()]);
        let into = desk.at("");
        let outcome = desk.end(desk.start(Action::Copy { items, into }));
        assert_ne!(reasons(&outcome), [("a.txt", &Reason::BadName)]);
    }

    /// A long copy replaces this file. Its row is there, and somebody presses Delete.
    #[test]
    fn a_file_that_another_job_replaces_is_not_passed_over_without_a_word() {
        use crate::overlay::Coming;
        let desk = Desk::new("jobs-passed-over", &["x"]);
        let path = desk.at("x");
        let listed = klarsyn_winfs::details(&path).unwrap();
        let coming = Coming {
            path: path.clone(),
            listed,
        };
        // The same that `bring` says when `x` is replaced
        desk.jobs
            .0
            .overlay
            .set(99, vec![path.clone()], vec![coming]);
        let outcome = desk.end(desk.recycle(&["x"]));
        assert!(!is_there(&path) || outcome.failures > 0, "{outcome:?}");
    }

    /// Or it would take away what the other job hasn't come to yet.
    #[test]
    fn a_folder_where_another_job_is_busy_is_left_alone_and_told() {
        use crate::overlay::Coming;
        let desk = Desk::new("jobs-busy-folder", &[r"f\x", r"f\y", r"to\z"]);
        let listed = klarsyn_winfs::details(&desk.at(r"f\x")).unwrap();
        let path = desk.at(r"to\x");
        let overlay = &desk.jobs.0.overlay;
        overlay.set(99, vec![desk.at(r"f\x")], vec![Coming { path, listed }]);
        let outcome = desk.end(desk.recycle(&["f", "to"]));
        let busy = ["f", "to"].map(|name| (name, &Reason::Busy));
        assert_eq!(reasons(&outcome), busy);
        assert_eq!(reasons(&desk.rename("f", "g")), busy[..1]);
        // What is beside it has nothing to do with that, and a short job is waited for
        desk.end(desk.recycle(&[r"f\y"]));
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(50));
                overlay.end(99, vec![]);
            });
            assert_eq!(desk.rename("f", "g").failures, 0);
        });
        assert_eq!(desk.lines(), ["g\\", r"g\x=f\x", r"to\", r"to\z"]);
    }

    /// It should have gone somewhere else first, and a program has it open. Nobody has agreed to lose
    /// it where it is.
    #[test]
    fn a_file_that_cannot_make_room_is_not_replaced() {
        let files = [r"from\f\x", r"into\f\x", r"into\x"];
        let desk = Desk::new("jobs-no-room", &files);
        let before = desk.lines();
        let held = hold(&desk.at(r"into\f\x"));
        let job = desk.shift(&[r"from\f", r"into\f\x"], "into");
        let (_, outcome) = desk.answer_all(job, &[(Replace, true)]);
        drop(held);
        assert_eq!(
            reasons(&outcome),
            [("x", &Reason::InUse), ("x", &Reason::Exists)]
        );
        assert_eq!(desk.lines(), before);
    }

    /// What is in a folder can't take the place of that folder.
    #[test]
    fn a_link_does_not_replace_the_folder_that_it_is_in() {
        let desk = Desk::new("jobs-inner-link", &[r"far\a", r"x\b"]);
        link(&desk.at(r"x\x"), &desk.at("far"));
        let before = desk.lines();
        let (id, question) = desk.question(desk.shift(&[r"x\x"], ""));
        assert_eq!(short(&question), "x for x and 0, no replace");
        desk.end(desk.answer(id, Skip, false));
        assert_eq!(desk.lines(), before);
    }

    /// The same where nothing can go to the Recycle Bin, such as on a USB stick. Names with a dot at
    /// the end can't either.
    #[test]
    fn a_chosen_file_that_is_replaced_itself_is_not_lost_for_good() {
        let files = [r"from\f\x.", r"into\f\x.", r"into\x."];
        let desk = Desk::new("jobs-chain", &files);
        let job = desk.shift(&[r"from\f", r"into\f\x."], "into");
        let (asked, outcome) = desk.answer_all(job, &[(Replace, true), (GoOn, false)]);
        let lines = desk.lines();
        let is_left = |content: &str| lines.iter().any(|line| line.ends_with(content));
        assert!(
            is_left(r"into\f\x."),
            "asked {asked:?}, {} failures, and what is left is {lines:?}",
            outcome.failures
        );
    }

    /// The rows go at once, so a folder looks empty while its files still wait for their turn. And a
    /// folder can get another name while files are on their way to it.
    #[test]
    fn a_long_move_is_whole_whatever_happens_to_its_folders() {
        let names: Vec<String> = (0..2000).map(|number| format!(r"f\{number}")).collect();
        let names: Vec<&str> = names.iter().map(|name| &**name).collect();
        let desk = Desk::new("jobs-way", &names);
        fs::create_dir(desk.at("to")).unwrap();
        let before = desk.lines();
        let moving = desk.begun(desk.shift(&names, "to"));
        while !moving.is_over() {
            desk.rename("to", "new");
            desk.end(desk.recycle(&["f"]));
        }
        assert_eq!(desk.end_of(&moving).failures, 0);
        let lines = desk.lines();
        let arrived = lines.iter().filter(|line| line.contains('=')).count();
        assert_eq!(arrived, names.len());
        while !lock(&desk.jobs.0.done).is_empty() {
            assert_eq!(desk.undo().failures, 0);
        }
        assert_eq!(desk.lines(), before);
    }

    /// A file in the folder is open for a moment, such as for a virus scanner. Windows says that
    /// before it says that the name is taken, and its engine waits and then makes up another name.
    #[test]
    fn a_folder_that_is_busy_for_a_moment_does_not_get_a_name_that_is_taken() {
        let desk = Desk::new("jobs-busy-name", &[r"f\open", r"g\other"]);
        let before = desk.lines();
        let held = hold(&desk.at(r"f\open"));
        let outcome = thread::scope(|scope| {
            scope.spawn(move || {
                thread::sleep(Duration::from_millis(100));
                drop(held);
            });
            let (path, name) = (desk.at("f"), "g".into());
            desk.wait_alone(desk.start(Action::Rename { path, name }))
        });
        let after = desk.lines();
        desk.undo();
        let undone = desk.lines();
        assert_eq!(
            after, before,
            "the window hears {:?} and {} failures, and after an undo there is {undone:?}",
            outcome.made, outcome.failures
        );
    }

    /// Somebody agrees to lose what the question shows, and not what came after it.
    #[test]
    fn a_late_yes_does_not_delete_what_nobody_was_asked_about() {
        let desk = Desk::new("jobs-late-delete", &[r"f\old"]);
        let items = desk.items(&["f"]);
        let (id, question) = desk.question(desk.start(Action::Delete { items }));
        assert_eq!(short(&question), r#"2 5 ["f"] Wanted"#);
        // Such as a download that ends while the question is open
        desk.write(r"f\new", "came later");
        let job = desk.answer(id, GoOn, false);
        let job = desk.wait(job, |stage| !is_busy(stage));
        assert!(
            is_there(&desk.at(r"f\new")) || matches!(job.stage, Stage::Asking { .. }),
            "it is gone for good: {job:?}"
        );
    }

    #[test]
    fn a_late_yes_does_not_replace_a_newer_file_for_good() {
        let desk = Desk::new("jobs-late-replace", &[r"from\x.", "x."]);
        let (id, _) = desk.question(desk.copy(&[r"from\x."], ""));
        let (id, question) = desk.question(desk.answer(id, Replace, false));
        assert_eq!(short(&question), r#"1 2 ["x."] BadPath"#);
        desk.write("x.", "a day of work");
        let job = desk.answer(id, GoOn, false);
        let job = desk.wait(job, |stage| !is_busy(stage));
        let lines = desk.lines();
        assert!(
            lines.iter().any(|line| line.ends_with("a day of work")),
            "{lines:?}, and the job says {job:?}"
        );
    }

    /// Two files with the same name are moved to the same place, one after the other. Both questions
    /// show the old file, and the second answer takes the first new one.
    #[test]
    fn two_moves_to_one_name_do_not_lose_the_first_file() {
        let desk = Desk::new("jobs-two-moves", &[r"a\x.", r"b\x.", "x."]);
        let (one, _) = desk.question(desk.shift(&[r"a\x."], ""));
        let (two, _) = desk.question(desk.shift(&[r"b\x."], ""));
        let (one, _) = desk.question(desk.answer(one, Replace, false));
        let (two, question) = desk.question(desk.answer(two, Replace, false));
        assert_eq!(short(&question), r#"1 2 ["x."] BadPath"#);
        let first = desk.end(desk.answer(one, GoOn, false));
        assert_eq!(first.failures, 0);
        let job = desk.wait(desk.answer(two, GoOn, false), |stage| !is_busy(stage));
        let lines = desk.lines();
        assert!(
            lines.iter().any(|line| line.ends_with(r"a\x.")),
            "{lines:?}, and the second job says {job:?}"
        );
    }

    /// The first one waits for an answer while the second one begins and ends.
    #[test]
    fn what_was_asked_about_first_and_done_last_is_undone_first() {
        let desk = Desk::new("jobs-answered-late", &[r"from\a", "a"]);
        let (id, _) = desk.question(desk.copy(&[r"from\a"], ""));
        let (folder, name) = (desk.at(""), "new".into());
        desk.end(desk.start(Action::NewFolder { folder, name }));
        desk.end(desk.answer(id, Replace, false));
        assert_eq!(desk.lines(), [r"a=from\a", r"from\", r"from\a", r"new\"]);
        desk.undo();
        assert_eq!(desk.lines(), ["a", r"from\", r"from\a", r"new\"]);
        desk.undo();
        assert_eq!(desk.lines(), ["a", r"from\", r"from\a"]);
    }

    /// Such as a file in a zip that Explorer has open.
    #[test]
    fn pasting_what_is_no_real_file_says_so() {
        let desk = Desk::new("jobs-paste-no-file", &[]);
        let paths = Vec::new();
        for (clipped, expected) in [
            (
                Some(Clipped {
                    paths,
                    is_cut: false,
                }),
                &[("", &Reason::NotOnDisk)][..],
            ),
            (None, &[]),
        ] {
            lock(&desk.around.0).clipped = clipped;
            let into = desk.at("");
            let outcome = desk.end(desk.start(Action::Paste { into }));
            assert_eq!(reasons(&outcome), expected);
        }
    }

    /// What was cut has another name by now.
    #[test]
    fn pasting_what_is_not_there_any_more_says_so() {
        let desk = Desk::new("jobs-paste-gone", &["a", "to\\"]);
        *lock(&desk.around.0) = Seen {
            clipped: Some(Clipped {
                paths: vec![desk.at("a")],
                is_cut: true,
            }),
            ..Seen::default()
        };
        desk.rename("a", "b");
        let into = desk.at("to");
        let outcome = desk.end(desk.start(Action::Paste { into }));
        assert_eq!(reasons(&outcome), [("a", &Reason::Gone)]);
    }

    /// Rule 8 in section 12. Ctrl+A in the results reaches them with Shift+Delete too.
    #[test]
    fn files_of_the_system_are_asked_about_before_they_go_for_good() {
        let desk = Desk::new("jobs-system-delete", &["mine", r"app\tool"]);
        lock(&desk.around.0).system = vec![desk.at(r"app\tool")];
        let items = desk.items(&["mine", r"app\tool"]);
        let (id, question) = desk.question(desk.start(Action::Delete { items }));
        desk.jobs.get(id).unwrap().stop();
        assert_eq!(short(&question), r#"1 ["tool"]"#);
    }

    /// The window says "What was deleted is in the Recycle Bin, and Ctrl+Z brings it back" about a
    /// job of this kind that was stopped.
    #[test]
    fn a_stopped_job_that_says_recycle_can_be_undone() {
        let names: Vec<String> = (0..3000).map(|number| format!("{number}.")).collect();
        let names: Vec<&str> = names.iter().map(|name| &**name).collect();
        let desk = Desk::new("jobs-stop-for-good", &names);
        let before = desk.lines();
        // No bin takes a name that ends in a dot, so this asks, and somebody agrees
        let (id, _) = desk.question(desk.recycle(&names));
        let job = desk.wait(
            desk.answer(id, GoOn, false),
            |stage| matches!(stage, Stage::Working { done, .. } if done.files > 0),
        );
        desk.jobs.get(job.id).unwrap().stop();
        let job = desk.wait(job, |stage| matches!(stage, Stage::Done(_)));
        let Stage::Done(outcome) = &job.stage else {
            return;
        };
        assert!(outcome.was_stopped && desk.lines().len() < before.len());
        desk.undo();
        let is_back = desk.lines() == before;
        assert!(
            job.kind != Kind::Recycle || is_back,
            "they are gone for good"
        );
    }

    /// Somebody presses Ctrl+Z to take back what is still going on.
    #[test]
    fn undo_during_a_job_leaves_what_was_done_before_it_alone() {
        let desk = Desk::new("jobs-undo-early", &["a", r"to\"]);
        desk.end(desk.copy(&["a"], "to"));
        assert!(is_there(&desk.at(r"to\a")));
        let big = File::create(desk.at("film")).unwrap();
        big.set_len(2 << 30).unwrap();
        drop(big);
        let job = desk.wait(
            desk.copy(&["film"], "to"),
            |stage| matches!(stage, Stage::Working { done, .. } if done.bytes > 0),
        );
        let undone = desk.wait_alone(desk.start(Action::Undo));
        let running = desk.jobs.get(job.id).unwrap();
        assert!(!running.is_over());
        running.stop();
        let outcome = desk.end(job);
        // Nothing of the film is left, and "Ctrl+Z takes it away" is what the window says now
        assert!(outcome.was_stopped && outcome.made.is_empty());
        assert!(!is_there(&desk.at(r"to\film")));
        assert!(is_there(&desk.at(r"to\a")), "{undone:?}");
    }

    /// Everything is copied there, and the originals go when the copies are the same.
    #[test]
    #[ignore = "makes a virtual drive, which needs admin rights"]
    fn files_go_to_another_drive_and_back() {
        let sandbox = testing::sandbox("jobs-drive");
        let drive = VirtualDrive::new(testing::long_name(&sandbox));
        let there = drive.folder().join("files");
        fs::create_dir(&there).unwrap();
        let into = there.to_str().unwrap();
        let desk = Desk::new("jobs-two-drives", &[r"f\a", r"f\dot.", r"f\sub\b", "z"]);
        link(&desk.at(r"f\link"), &desk.at("f"));
        assert!(!klarsyn_winfs::is_same_drive(&desk.folder, &there));
        let has_come = || {
            let mut tree = Tree::new();
            read(&there, "", &mut tree);
            lines(tree)
        };
        let before = desk.lines();
        let nothing = [""; 0];

        println!("-- All of it goes, and all of it comes back");
        let outcome = desk.end(desk.shift(&["f", "z"], into));
        assert_eq!(
            (outcome.failures, desk.lines(), has_come()),
            (0, vec![], before.clone())
        );
        assert_eq!(desk.undo().failures, 0);
        assert_eq!((desk.lines(), has_come()), (before.clone(), vec![]));

        println!("-- A program reads one of them, so that one can be copied and not deleted");
        let held = testing::hold(&desk.at(r"f\a"));
        let outcome = desk.end(desk.shift(&["f"], into));
        drop(held);
        let expected = [("f", &Reason::OnlyCopied), ("a", &Reason::InUse)];
        assert_eq!(reasons(&outcome), expected);
        assert_eq!(desk.lines(), before);
        // `dot.` can't go to a Recycle Bin, so this asks
        let (_, undone) = desk.answer_all(desk.start(Action::Undo), &[(GoOn, false)]);
        assert_eq!((undone.failures, desk.lines()), (0, before.clone()));
        assert_eq!(has_come(), nothing);

        println!("-- A folder with that name is there already, and one of the files is in both");
        desk.write(&format!(r"{into}\f\dot."), "old");
        let job = desk.shift(&["f"], into);
        let (asked, outcome) = desk.answer_all(job, &[(Replace, false), (GoOn, false)]);
        // The reason is the name, or that this drive has no Recycle Bin at all
        assert_eq!(asked[0], "dot. for dot. and 0");
        assert!(asked[1].starts_with(r#"1 3 ["dot."] "#), "{asked:?}");
        assert_eq!((outcome.failures, desk.lines()), (0, vec!["z".to_owned()]));
        assert_eq!(has_come(), before[..before.len() - 1]);
        assert_eq!(desk.undo().failures, 0);
        assert_eq!(
            (desk.lines(), has_come()),
            (before.clone(), vec!["f\\".to_owned()])
        );

        println!("-- It doesn't fit");
        let large = (desk.at("large"), there.join("large"));
        File::create(&large.0).unwrap().set_len(100 << 20).unwrap();
        let outcome = desk.end(desk.shift(&["large"], into));
        assert_eq!(reasons(&outcome), [("large", &Reason::Full)]);
        assert!(is_there(&large.0) && !is_there(&large.1));
        fs::remove_file(large.0).unwrap();

        println!("-- With or without a Recycle Bin, nothing goes for good without a question");
        let file = there.join("bin.txt");
        fs::write(&file, "bin").unwrap();
        let job = desk.recycle(&[file.to_str().unwrap()]);
        match desk.wait(job, |stage| !is_busy(stage)).stage {
            Stage::Done(outcome) => {
                println!("it has one");
                assert!(!is_there(&file) && outcome.failures == 0);
                assert_eq!(desk.undo().failures, 0);
            }
            Stage::Asking { question } => println!("it asks: {question:?}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), "bin");
    }

    // Random actions

    struct Dice(u64);

    impl Dice {
        fn below(&mut self, limit: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 8) as usize % limit
        }

        fn pick<T: Clone>(&mut self, all: &[T]) -> T {
            all[self.below(all.len())].clone()
        }
    }

    /// Few enough names that they are in each other's way all the time.
    const NAMES: [&str; 7] = ["a", "A", "b", "c.txt", "C.txt", "c (2).txt", "v1.2"];

    /// The content of every file that is in the Recycle Bin.
    fn binned(desk: &Desk) -> Vec<String> {
        let mut tree = Tree::new();
        for (number, bin) in lock(&desk.jobs.0.binned).iter().enumerate() {
            let place = exactly(bin.place());
            if place.is_dir() {
                read(bin.place(), &format!("{number}\\"), &mut tree);
            } else if let Ok(content) = fs::read_to_string(place) {
                tree.insert(number.to_string(), Some(content));
            }
        }
        tree.into_values().flatten().collect()
    }

    fn random_action(desk: &Desk, tree: &Tree, dice: &mut Dice) -> Action {
        let paths: Vec<&str> = tree.keys().map(|path| &**path).collect();
        let folders = tree.iter().filter(|(_, content)| content.is_none());
        let mut folders: Vec<&str> = folders.map(|(path, _)| &**path).collect();
        folders.push("");
        let folder = desk.at(dice.pick(&folders));
        let name = dice.pick(&NAMES).to_owned();
        let what = dice.below(20);
        if paths.is_empty() {
            return Action::NewFile { folder, name };
        }
        let some: Vec<&str> = (0..=dice.below(3)).map(|_| dice.pick(&paths)).collect();
        let items = desk.items(&some);
        match what {
            0..6 => Action::Copy {
                items,
                into: folder,
            },
            6..12 => Action::Move {
                items,
                into: folder,
            },
            12..14 => Action::Recycle { items },
            14..17 => Action::Rename {
                path: desk.at(some[0]),
                name,
            },
            17 => Action::NewFolder { folder, name },
            18 => Action::NewFile { folder, name },
            _ => Action::Undo,
        }
    }

    /// Does it with random answers, until the job is done.
    fn act(desk: &Desk, action: Action, dice: &mut Dice) -> Outcome {
        let mut job = desk.start(action);
        loop {
            job = desk.wait(job, |stage| !is_busy(stage));
            match job.stage {
                Stage::Done(outcome) => return outcome,
                _ if dice.below(20) == 0 => {
                    let running = desk.jobs.get(job.id).unwrap();
                    running.stop();
                    running.wait_a_moment();
                    job = { desk.jobs.all() }.remove(0);
                }
                _ => {
                    let answer = dice.pick(&[Replace, Replace, KeepBoth, Skip]);
                    job = desk.answer(job.id, answer, dice.below(3) == 0);
                }
            }
        }
    }

    #[test]
    fn random_actions_lose_nothing_and_can_all_be_undone() {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let now = now.as_nanos() as u64;
        let seed = std::env::var("KLARSYN_SEED").map_or(now, |seed| seed.parse().unwrap()) | 1;
        println!("To get the same changes again: KLARSYN_SEED={seed}");
        let (start, rounds) = (Instant::now(), AtomicU32::new(0));
        thread::scope(|scope| {
            for person in 1..=8 {
                // Everybody does the same as the last time with the same seed
                let mut dice = Dice(seed.wrapping_mul(2 * person + 1));
                let (start, rounds) = (&start, &rounds);
                scope.spawn(move || {
                    for _ in 0..12 {
                        if start.elapsed() < Duration::from_secs(12) {
                            round(&format!("jobs-random-{person}"), &mut dice);
                            rounds.fetch_add(1, Relaxed);
                        }
                    }
                });
            }
        });
        println!("{rounds:?} rounds in {:?}", start.elapsed());
    }

    fn round(name: &str, dice: &mut Dice) {
        let desk = Desk::new(name, &[]);
        for number in 0..16 {
            let folder = dice.pick(&["", "a", "b", r"a\b", r"a\a", r"b\A\b", r"v1.2"]);
            let path = Path::new(folder).join(dice.pick(&NAMES));
            let path = path.to_str().unwrap();
            // Some of these are folders already, or a file is where a folder should be
            let full = desk.at(path);
            if full.ancestors().all(|above| !above.is_file()) && !is_there(&full) {
                desk.write(path, &format!("file {number}"));
            }
        }
        let first = desk.tree();
        let (mut tree, mut done) = (first.clone(), Vec::new());
        for number in 0..20 {
            let mut before = binned(&desk);
            before.extend(tree.values().flatten().cloned());
            let action = random_action(&desk, &tree, dice);
            done.push(format!("{action:?}"));
            let is_new = matches!(action, Action::NewFile { .. });
            let is_undo = matches!(action, Action::Undo);
            let outcome = act(&desk, action, dice);
            done.push(format!("    {outcome:?}"));
            if is_new {
                fs::write(&outcome.made[0], format!("new {number}")).unwrap();
            }
            tree = desk.tree();
            let mut after = binned(&desk);
            after.extend(tree.values().flatten().cloned());
            let lost = before.iter().find(|content| !after.contains(content));
            assert_eq!(lost, None, "{done:#?}");
            assert!(!is_undo || outcome.failures == 0, "{done:#?}");
        }
        while !lock(&desk.jobs.0.done).is_empty() {
            let outcome = desk.undo();
            done.push(format!("Undo\n    {outcome:?}"));
            assert_eq!(outcome.failures, 0, "{done:#?}");
        }
        assert_eq!(desk.tree(), first, "{done:#?}");
    }
}
