//! What a job does, from the first look at the files to the last one, and how that is taken back.
//! Everything that was done is written down right after it happened, so a job that was stopped or
//! that failed half way can be undone up to there.

use std::{
    collections::HashSet,
    mem::{discriminant, take},
    path::{Path, PathBuf},
    sync::Arc,
};

use klarsyn_core::{is_allowed, next_name};
use klarsyn_winfs::{
    Binned, Checked, FileError, Fitting, LeftOut, Listed, Measured, Moved, NoBin, Progress,
    check_for_bin, copy, delete, details, make_file, make_folder, measure, move_files, read_folder,
    recycle, remove_empty, rename, restore,
};

use crate::{
    actions::{
        Action, Amount, Answer, Failed, ForGood, Items, Kind, Outcome, Question, Reason, Stage,
    },
    commands::Item,
    jobs::{App, Running, Shared, lock},
    list::seconds,
    lists::Chosen,
    overlay::Coming,
    plan::{Names, Plan, Put, Way, is_there, name_of, outermost},
};

/// The window only needs these to select them.
const MOST_MADE: usize = 1000;
/// Nobody reads more reasons than this.
const MOST_FAILED: usize = 100;
/// How many names there are in a question.
const MOST_NAMES: usize = 5;

/// Something that was really done.
#[derive(Debug)]
pub enum Event {
    Made(PathBuf),
    Moved(Move),
    Recycled { path: PathBuf, bin: Binned },
    Removed(PathBuf),
}

#[derive(Clone, Debug)]
pub struct Move {
    from: PathBuf,
    to: PathBuf,
    /// It stayed on its drive, so Windows needed only one step.
    at_once: bool,
}

/// Somebody has stopped the job.
#[derive(Debug)]
pub struct Stopped;

type Done<T = ()> = Result<T, Stopped>;

pub struct Work<'a> {
    shared: Arc<Shared>,
    running: Arc<Running>,
    app: &'a dyn App,
    outcome: Outcome,
    events: Vec<Event>,
    /// What isn't where it was before the job.
    gone: Vec<PathBuf>,
}

impl<'a> Work<'a> {
    pub fn new(shared: Arc<Shared>, running: Arc<Running>, app: &'a dyn App) -> Self {
        Self {
            shared,
            running,
            app,
            outcome: Outcome::default(),
            events: Vec::new(),
            gone: Vec::new(),
        }
    }

    pub fn run(mut self, action: Action) {
        let done = self.act(action);
        self.outcome.was_stopped |= done.is_err();
        self.outcome.can_undo = !self.events.is_empty();
        // Whoever hears that the job is done can undo it from then on
        self.remember(self.running.id);
        self.shared.has_taken(&self.gone);
        self.shared.overlay.end(self.running.id, self.gone);
        self.running.set_stage(Stage::Done(self.outcome));
        self.shared.tell_window(&self.running, self.app);
    }

    /// Puts what was done on the list for Ctrl+Z.
    pub fn remember(&mut self, job: u32) {
        let events = take(&mut self.events);
        if !events.is_empty() {
            lock(&self.shared.done).push((job, events));
        }
    }

    fn act(&mut self, action: Action) -> Done {
        match action {
            Action::Copy { items, into } => {
                let files = self.files(items);
                self.bring(files, &into, false)
            }
            Action::Move { items, into } => {
                let files = self.files_to_take(items);
                self.bring(files, &into, true)
            }
            Action::Paste { into } => self.paste(&into),
            Action::Recycle { items } => self.recycle(items),
            Action::Delete { items } => self.delete(items),
            Action::Rename { path, name } => self.rename(path, &name),
            Action::NewFolder { folder, name } => self.make(&folder, name, true),
            Action::NewFile { folder, name } => self.make(&folder, name, false),
            Action::Undo => self.undo(),
        }
    }

    /// The files that an action is about. A whole drive can't be one of them.
    pub fn files(&mut self, items: Items) -> Vec<Chosen> {
        let is_file = |file: &Chosen| file.path.is_absolute() && file.path.file_name().is_some();
        let (files, others) = self
            .app
            .files(items)
            .into_iter()
            .partition::<Vec<_>, _>(is_file);
        for other in others {
            self.fail(&other.path, FileError::Forbidden);
        }
        files
    }

    /// The same for an action that takes them away, without the ones that another job is busy with.
    /// Somebody who presses Delete twice means the same files.
    fn files_to_take(&mut self, items: Items) -> Vec<Chosen> {
        let mut files = outermost(self.files(items));
        files.retain(|file| !self.is_going(&file.path));
        files
    }

    /// As long as this job hasn't hidden anything itself, that is for another one.
    fn is_going(&self, path: &Path) -> bool {
        self.shared.overlay.is_going(path)
    }

    /// Hides the rows of files that go away. Another job can have begun with some of them in the
    /// meantime, and then they are left out.
    fn hide(&self, paths: &mut Vec<PathBuf>) {
        let _only_this_job = lock(&self.shared.hiding);
        paths.retain(|path| !self.is_going(path));
        self.show(paths.clone(), Vec::new());
    }

    fn go_on(&self) -> Done {
        match self.running.progress.is_stopped() {
            true => Err(Stopped),
            false => Ok(()),
        }
    }

    /// Waits for an answer. Every question comes before the first file is touched.
    fn ask(&self, question: Question) -> Done<(Answer, bool)> {
        self.running.set_stage(Stage::Asking { question });
        self.shared.tell_window(&self.running, self.app);
        self.running.wait_for_answer()
    }

    /// Shows the lists what is going to be true. All open folders are read again for that, so this is
    /// for a whole step of a job and not for every file.
    fn show(&self, going: Vec<PathBuf>, coming: Vec<Coming>) {
        self.shared.overlay.set(self.running.id, going, coming);
    }

    fn start(&self, all: Amount) {
        let done = Amount::default();
        let name = String::new();
        self.running.set_stage(Stage::Working { done, all, name });
    }

    fn fail(&mut self, path: &Path, why: FileError) {
        if matches!(why, FileError::Stopped) {
            self.outcome.was_stopped = true;
            return;
        }
        self.fail_as(path, why.into());
    }

    /// Without a name it is about the job itself, or about the folder that everything should go to.
    fn fail_as(&mut self, path: &Path, reason: Reason) {
        self.outcome.failures += 1;
        if self.outcome.failed.len() < MOST_FAILED {
            let name = name_of(path);
            self.outcome.failed.push(Failed { name, reason });
        }
    }

    /// A file couldn't be taken away. That is no mistake when another job has just done it.
    fn fail_to_take(&mut self, path: &Path, why: FileError) {
        let is_copy = self.running.kind() == Kind::Copy;
        if is_copy || !matches!(why, FileError::Gone) || !self.shared.has_just_gone(path) {
            self.fail(path, why);
        }
    }

    fn fail_all(&mut self, left_out: Vec<LeftOut>) {
        for LeftOut { path, why } in left_out {
            self.fail(&path, why);
        }
    }

    fn has_made(&mut self, path: PathBuf) {
        if self.outcome.made.len() < MOST_MADE {
            self.outcome.made.push(path);
        }
    }

    /// What there is in all of these, or as one file for each that Windows moves in one step.
    fn amount<'b>(&self, files: impl Iterator<Item = (&'b Path, bool)>) -> Done<Amount> {
        let mut all = Amount::default();
        for (path, at_once) in files {
            self.go_on()?;
            let size = match at_once {
                true => Amount { files: 1, bytes: 0 },
                false => measure(path, &self.running.progress).into(),
            };
            all.files += size.files;
            all.bytes += size.bytes;
        }
        self.go_on()?;
        Ok(all)
    }
}

// Copying and moving

impl Work<'_> {
    fn paste(&mut self, into: &Path) -> Done {
        let number = self.app.clipboard_number();
        let clipped = match self.app.clipped() {
            Ok(Some(clipped)) => clipped,
            Ok(None) => return Ok(()),
            Err(why) => {
                self.fail(Path::new(""), why);
                return Ok(());
            }
        };
        let files = Items::Paths(clipped.paths);
        if !clipped.is_cut {
            let files = self.files(files);
            return self.bring(files, into, false);
        }
        self.running.set_kind(Kind::Move);
        let files = self.files_to_take(files);
        let done = self.bring(files, into, true);
        // Whoever has stopped it before it began, or closes the program that is in the way, can
        // still paste them
        let can_try_again = self.events.is_empty() && (done.is_err() || self.outcome.failures > 0);
        if !can_try_again && self.app.clipboard_number() == number {
            self.app.clear_clipboard();
        }
        done
    }

    /// Copies or moves files into a folder.
    fn bring(&mut self, files: Vec<Chosen>, into: &Path, is_move: bool) -> Done {
        let files = files.into_iter().map(|file| file.path).collect();
        let plan = Plan::new(files, into, is_move, &self.running.progress);
        self.go_on()?;
        let mut plan = match plan {
            Ok(plan) => plan,
            Err(why) => {
                self.fail(Path::new(""), why);
                return Ok(());
            }
        };
        for (path, why) in take(&mut plan.failed) {
            if !is_move || !self.is_going(&path) {
                self.fail_to_take(&path, why);
            }
        }
        self.settle(&mut plan, is_move)?;
        let mut old = plan.replacing.iter().map(|(_, old)| old.clone()).collect();
        let (_, for_good) = self.check_for_bin(&mut old, false)?;

        let shared = self.shared.clone();
        let only_this_job = lock(&shared.hiding);
        if is_move {
            plan.puts.retain(|put| !self.is_going(&put.from));
            plan.replacing.retain(|(put, _)| !self.is_going(&put.from));
        }
        let from = plan.all_puts().filter(|_| is_move).map(|put| &put.from);
        // A path that both goes and comes keeps its row
        let replaced = plan.replacing.iter().map(|(_, old)| old);
        let going = from.chain(replaced).cloned().collect();
        let coming = plan.all_puts().map(|put| Coming {
            path: put.to.clone(),
            listed: put.listed.clone(),
        });
        self.show(going, coming.collect());
        drop(only_this_job);
        let sizes = plan
            .all_puts()
            .map(|put| (&*put.from, put.way == Way::Move));
        self.start(self.amount(sizes)?);

        self.put_all(plan.puts)?;
        for (put, old) in plan.replacing {
            self.go_on()?;
            self.replace(put, old, &for_good);
        }
        for folder in plan.emptied {
            self.go_on()?;
            self.remove_if_empty(folder);
        }
        Ok(())
    }

    /// Asks what to do with every file that has the name of another one.
    fn settle(&mut self, plan: &mut Plan, is_move: bool) -> Done {
        let mut for_rest: Vec<Answer> = Vec::new();
        while let Some(clash) = plan.clashes.pop_front() {
            // What is in its way can be the file itself, when another job has just moved it there
            let from = &clash.put.from;
            if is_move && self.is_going(from) {
                continue;
            }
            if !is_there(from) {
                self.fail_to_take(from, FileError::Gone);
                continue;
            }
            let can_replace = clash.can_replace();
            let fits = |answer: &&Answer| can_replace || **answer != Answer::Replace;
            let answer = match for_rest.iter().find(fits) {
                Some(answer) => *answer,
                None => {
                    let (answer, for_all) = self.ask(Question::SameName {
                        new: item(&clash.put.from, &clash.put.listed),
                        old: item(&clash.old_path, &clash.old),
                        others: plan.clashes.len(),
                        can_replace,
                    })?;
                    for_rest.extend(for_all.then_some(answer));
                    answer
                }
            };
            plan.settle(clash, answer);
        }
        Ok(())
    }

    fn put_all(&mut self, puts: Vec<Put>) -> Done {
        let (at_once, others): (Vec<_>, Vec<_>) =
            puts.into_iter().partition(|put| put.way == Way::Move);
        let paths = at_once.iter().map(|put| (put.from.clone(), put.to.clone()));
        let paths: Vec<_> = paths.collect();
        if let Some((first, _)) = paths.first() {
            self.running.set_name(name_of(first));
        }
        let moved = move_files(&paths, &self.running.progress);
        for (put, moved) in at_once.into_iter().zip(moved) {
            self.has_moved(put, moved);
        }
        for put in others {
            self.go_on()?;
            self.put(put);
        }
        self.go_on()
    }

    /// Says whether there is something at the new place now.
    fn put(&mut self, put: Put) -> bool {
        self.running.set_name(name_of(&put.from));
        let progress = &self.running.progress;
        if put.way != Way::Copy {
            let moved = move_files(&[(put.from.clone(), put.to.clone())], progress).pop();
            return moved.is_some_and(|moved| self.has_moved(put, moved));
        }
        match copy(&put.from, &put.to, progress) {
            Ok(left_out) => {
                self.events.push(Event::Made(put.to.clone()));
                self.has_made(put.to);
                self.fail_all(left_out);
                true
            }
            Err(why) => {
                self.fail(&put.from, why);
                false
            }
        }
    }

    /// Writes down what came of a move. Says whether there is something at the new place now.
    pub fn has_moved(&mut self, put: Put, moved: Result<Moved, FileError>) -> bool {
        let at_once = put.way == Way::Move;
        let Put { from, to, .. } = put;
        match moved {
            // It was only copied. The original is still there, whole, so undo takes away the copy
            Ok(Moved { to, left_out }) if !left_out.is_empty() => {
                self.events.push(Event::Made(to.clone()));
                self.has_made(to);
                self.fail_all(left_out);
                true
            }
            Ok(Moved { to, .. }) => {
                self.gone.push(from.clone());
                self.events.push(Event::Moved(Move {
                    from,
                    to: to.clone(),
                    at_once,
                }));
                self.has_made(to);
                true
            }
            // The whole copy can be there when a part of the original couldn't be deleted. Then the
            // copy may be all that is left of a file, so undo brings it back
            Err(why) => {
                let has_come = !at_once && has_come(&why, &to);
                self.fail_to_take(&from, why);
                if has_come {
                    self.events.push(Event::Moved(Move { from, to, at_once }));
                }
                has_come
            }
        }
    }

    /// Puts a new file in the place of an old one. When that fails, the old one is back at once.
    pub fn replace(&mut self, put: Put, old: PathBuf, for_good: &HashSet<PathBuf>) {
        if !is_there(&old) {
            self.put(put);
            return;
        }
        if for_good.contains(&old) {
            self.replace_for_good(put, old);
            return;
        }
        // Not the progress of the job, because a stop may not come between the two halves
        let alone = Progress::default();
        let checked = check_for_bin(vec![old.clone()], &alone);
        if let Some((_, _, why)) = checked.others.first() {
            self.fail(&old, no_longer(*why));
            return;
        }
        let Some((_, binned)) = self.to_bin(checked.fitting, &alone).pop() else {
            return;
        };
        match binned {
            Ok(bin) => {
                let path = old.clone();
                self.events.push(Event::Recycled {
                    path,
                    bin: bin.clone(),
                });
                if !self.put(put) {
                    self.take_out_again(old, bin);
                }
            }
            Err(why) => self.fail(&old, why),
        }
    }

    fn take_out_again(&mut self, old: PathBuf, bin: Binned) {
        let restored = restore(vec![(bin, old.clone())], &Progress::default()).pop();
        match restored {
            Some(Err(why)) => self.fail(&old, why), // Ctrl+Z tries it once more
            _ => _ = self.events.pop(),
        }
    }

    /// The old one can't go to the Recycle Bin, and somebody has agreed to lose it. It only goes
    /// when the new one is there.
    fn replace_for_good(&mut self, put: Put, old: PathBuf) {
        let is_folder = put.listed.is_folder();
        let aside = Names::default().beside(&old, is_folder);
        if let Err(why) = rename(&old, &aside) {
            self.fail(&old, why);
            return;
        }
        let at = self.events.len();
        self.events.push(Event::Moved(Move {
            from: old.clone(),
            to: aside.clone(),
            at_once: true,
        }));
        let done = match self.put(put) {
            true => delete(&aside, &Progress::default()),
            false => rename(&aside, &old),
        };
        match done {
            Ok(()) => _ = self.events.remove(at),
            Err(why) => self.fail(&aside, why),
        }
    }

    /// Removes a folder after everything in it was moved. Something can be left that was skipped or
    /// that couldn't be moved, and the window knows about that.
    fn remove_if_empty(&mut self, folder: PathBuf) {
        if !read_folder(&folder).is_ok_and(|mut items| items.next().is_none()) {
            return;
        }
        match remove_empty(&folder) {
            Ok(()) => {
                self.gone.push(folder.clone());
                self.events.push(Event::Removed(folder));
            }
            Err(why) => self.fail(&folder, why),
        }
    }
}

// Deleting, renaming and new files

impl Work<'_> {
    fn recycle(&mut self, items: Items) -> Done {
        let files = self.files_to_take(items);
        if files.is_empty() {
            return Ok(());
        }
        self.ask_about_system(&files)?;
        let mut paths = files.into_iter().map(|file| file.path).collect();
        self.hide(&mut paths);
        let (checked, _) = self.check_for_bin(&mut paths, true)?;
        let mut all = Amount {
            files: (paths.len() - checked.others.len()) as u64,
            bytes: 0,
        };
        for (_, size, _) in &checked.others {
            all.files += size.files;
            all.bytes += size.bytes;
        }
        self.start(all);

        for (path, binned) in self.to_bin(checked.fitting, &self.running.progress) {
            match binned {
                Ok(bin) => {
                    self.gone.push(path.clone());
                    self.events.push(Event::Recycled { path, bin });
                }
                Err(why) => self.fail_to_take(&path, why),
            }
        }
        if !checked.others.is_empty() {
            // From here on nothing comes back with Ctrl+Z, and the window must say so
            self.running.set_kind(Kind::Delete);
        }
        self.delete_all(checked.others.into_iter().map(|(path, ..)| path))
    }

    /// Ctrl+A in the results reaches the folders of programs all over the drive.
    fn ask_about_system(&self, files: &[Chosen]) -> Done {
        let system = files.iter().filter(|file| file.in_system_folder);
        let system: Vec<&Path> = system.map(|file| &*file.path).collect();
        if !system.is_empty() {
            self.ask(Question::SystemFiles {
                files: system.len(),
                names: first_names(&system),
            })?;
        }
        Ok(())
    }

    /// The only way to the Recycle Bin.
    fn to_bin(
        &self,
        files: Fitting,
        progress: &Progress,
    ) -> Vec<(PathBuf, Result<Binned, FileError>)> {
        let binned = recycle(files, progress);
        #[cfg(test)]
        for (_, binned) in &binned {
            lock(&self.shared.binned).extend(binned.as_ref().ok().cloned());
        }
        binned
    }

    /// Finds out which files can go to the Recycle Bin. Whoever started the job has agreed to lose
    /// the others. When the rows of these are hidden, they come back while a question is open.
    fn check_for_bin(
        &mut self,
        paths: &mut Vec<PathBuf>,
        are_hidden: bool,
    ) -> Done<(Checked, HashSet<PathBuf>)> {
        let mut for_good = HashSet::new();
        // Again after every question, because nobody knows how long the answer took
        loop {
            let mut checked = check_for_bin(paths.clone(), &self.running.progress);
            self.go_on()?;
            for (path, ..) in checked.others.extract_if(.., |(path, ..)| !is_there(path)) {
                paths.retain(|other| *other != path);
                self.fail_to_take(&path, FileError::Gone);
            }
            let others = checked.others.iter();
            let new: Vec<_> = others
                .filter(|(path, ..)| !for_good.contains(path))
                .collect();
            if new.is_empty() {
                return Ok((checked, for_good));
            }
            if are_hidden {
                self.show(Vec::new(), Vec::new());
            }
            for question in questions_for_good(new.iter().copied()) {
                self.ask(question)?;
            }
            if are_hidden {
                self.hide(paths);
            }
            for_good.extend(new.into_iter().map(|(path, ..)| path.clone()));
        }
    }

    fn delete(&mut self, items: Items) -> Done {
        let files = self.files_to_take(items);
        self.ask_about_system(&files)?;
        let files = files.into_iter();
        // Nobody has to agree to lose what isn't there
        let (mut paths, missing): (Vec<_>, Vec<_>) =
            files.map(|file| file.path).partition(|path| is_there(path));
        for path in missing {
            self.fail_to_take(&path, FileError::Gone);
        }
        if paths.is_empty() {
            return Ok(());
        }
        let all = self.amount(paths.iter().map(|path| (&**path, false)))?;
        let names: Vec<&Path> = paths.iter().map(|path| &**path).collect();
        self.ask(Question::ForGood {
            all,
            names: first_names(&names),
            why: ForGood::Wanted,
        })?;
        self.hide(&mut paths);
        self.start(all);
        self.delete_all(paths.into_iter())
    }

    fn delete_all(&mut self, paths: impl Iterator<Item = PathBuf>) -> Done {
        for path in paths {
            self.go_on()?;
            self.running.set_name(name_of(&path));
            match delete(&path, &self.running.progress) {
                Ok(()) => self.gone.push(path),
                Err(why) => self.fail_to_take(&path, why),
            }
        }
        self.go_on()
    }

    fn rename(&mut self, from: PathBuf, name: &str) -> Done {
        let to = from.with_file_name(name);
        if from.as_os_str() == to.as_os_str() {
            return Ok(());
        }
        if !is_allowed(name) {
            self.fail(&from, FileError::BadName);
            return Ok(());
        }
        let coming = details(&from).map(|listed| Coming {
            path: to.clone(),
            listed,
        });
        self.show(vec![from.clone()], coming.into_iter().collect());
        match rename(&from, &to) {
            Ok(()) => {
                self.gone.push(from.clone());
                self.has_made(to.clone());
                let at_once = true;
                self.events.push(Event::Moved(Move { from, to, at_once }));
            }
            Err(why) => self.fail(&from, why),
        }
        Ok(())
    }

    /// Makes a new folder or an empty file, with the next free name when this one is taken.
    fn make(&mut self, folder: &Path, mut name: String, is_folder: bool) -> Done {
        if !is_allowed(&name) {
            self.fail(Path::new(&name), FileError::BadName);
            return Ok(());
        }
        loop {
            let path = folder.join(&name);
            let made = match is_folder {
                _ if is_there(&path) => Err(FileError::Exists),
                true => make_folder(&path),
                false => make_file(&path),
            };
            match made {
                Ok(()) => {
                    self.events.push(Event::Made(path.clone()));
                    self.has_made(path);
                    return Ok(());
                }
                Err(FileError::Exists) => name = next_name(&name, is_folder),
                Err(why) => {
                    self.fail(&path, why);
                    return Ok(());
                }
            }
        }
    }
}

// Undo

impl Work<'_> {
    /// Takes back what was done last. What can't be taken back now stays on the list.
    fn undo(&mut self) -> Done {
        let shared = self.shared.clone();
        let _only_this_one = lock(&shared.undoing);
        let last = lock(&shared.done).last().map(|(job, _)| *job);
        if shared.is_newer_going(last.unwrap_or_default()) {
            self.fail_as(Path::new(""), Reason::StillGoing);
            return Ok(());
        }
        let Some((job, mut events)) = lock(&shared.done).pop() else {
            return Ok(());
        };
        // These come back, and whoever takes them away after that must hear when one is missing
        lock(&shared.gone).clear();
        let mut left = Vec::new();
        let done = self.take_back(&mut events, &mut left);
        left.extend(events.into_iter().rev());
        left.reverse();
        self.events = left;
        self.remember(job);
        done
    }

    /// From the last event to the first. `left` gets the ones that didn't work, the last one first.
    fn take_back(&mut self, events: &mut Vec<Event>, left: &mut Vec<Event>) -> Done {
        let made = events.iter().filter_map(|event| match event {
            Event::Made(path) if is_there(path) => Some(path.clone()),
            _ => None,
        });
        let (_, for_good) = self.check_for_bin(&mut made.collect(), false)?;
        self.show_taken_back(events);
        let sizes = events.iter().map(|event| match event {
            Event::Moved(Move { to, at_once, .. }) => (&**to, *at_once),
            Event::Made(path) | Event::Removed(path) => (&**path, true),
            Event::Recycled { path, .. } => (&**path, true),
        });
        self.start(self.amount(sizes)?);

        while let Some(last) = events.last() {
            self.go_on()?;
            // Windows gets everything of one kind together
            let kind = discriminant(last);
            let other = events.iter().rposition(|event| discriminant(event) != kind);
            let run = events.split_off(other.map_or(0, |at| at + 1));
            let (mut made, mut moved, mut binned) = (Vec::new(), Vec::new(), Vec::new());
            for event in run.into_iter().rev() {
                match event {
                    Event::Made(path) => made.push(path),
                    Event::Moved(one) => moved.push(one),
                    Event::Recycled { path, bin } => binned.push((path, bin)),
                    Event::Removed(folder) => self.make_again(folder, left),
                }
            }
            // Windows needs a moment for its engine, also when there is nothing to do
            if !made.is_empty() {
                self.take_away(made, &for_good, left);
            }
            if !binned.is_empty() {
                self.take_out(binned, left);
            }
            self.move_back(moved, left);
        }
        self.go_on()
    }

    fn show_taken_back(&self, events: &[Event]) {
        let (mut going, mut back) = (Vec::new(), Vec::new());
        for event in events {
            let (now, old) = match event {
                Event::Made(path) => {
                    going.push(path.clone());
                    continue;
                }
                Event::Moved(Move { from, to, .. }) => {
                    going.push(to.clone());
                    (&**to, from)
                }
                Event::Recycled { path, bin } => (bin.place(), path),
                Event::Removed(_) => continue,
            };
            back.extend(details(now).map(|listed| Coming {
                path: old.clone(),
                listed,
            }));
        }
        self.show(going, back);
    }

    /// Puts copies and new files in the Recycle Bin.
    fn take_away(
        &mut self,
        made: Vec<PathBuf>,
        for_good: &HashSet<PathBuf>,
        left: &mut Vec<Event>,
    ) {
        let (made, gone): (Vec<_>, Vec<_>) = made.into_iter().partition(|path| is_there(path));
        self.gone.extend(gone);
        let (deleted, binned): (Vec<_>, Vec<_>) =
            made.into_iter().partition(|path| for_good.contains(path));
        let mut done = Vec::new();
        for path in deleted {
            let deleted = delete(&path, &self.running.progress);
            done.push((path, deleted));
        }
        // After a stop the check would leave files out without a word
        let checked = check_for_bin(binned, &Progress::default());
        let others = checked.others.into_iter();
        done.extend(others.map(|(path, _, why)| (path, Err(no_longer(why)))));
        let binned = self.to_bin(checked.fitting, &self.running.progress);
        done.extend(binned.into_iter().map(|(path, bin)| (path, bin.map(drop))));
        for (path, done) in done {
            match done {
                Ok(()) => self.gone.push(path),
                Err(why) => {
                    self.fail(&path, why);
                    left.push(Event::Made(path));
                }
            }
        }
    }

    /// Where something goes back to: its old place, or the next free name when that is taken by now.
    /// Nothing when it has to wait for the next time.
    fn way_back(
        &mut self,
        old: &Path,
        is_folder: bool,
        names: &mut Names,
        left: &[Event],
    ) -> Option<PathBuf> {
        // What took its place couldn't go, and goes first the next time
        if left.iter().any(|event| is_at(event, old)) {
            return None;
        }
        if let Err(why) = old.parent().map_or(Ok(()), make_way) {
            self.fail(old, why);
            return None;
        }
        Some(match is_there(old) {
            true => names.beside(old, is_folder),
            false => old.to_owned(),
        })
    }

    fn move_back(&mut self, moved: Vec<Move>, left: &mut Vec<Event>) {
        let mut names = names_of(moved.iter().map(|one| &one.from));
        // What goes back in one step, and the places that come free with that
        let (mut together, mut places) = (Vec::new(), Names::default());
        for one in moved {
            let is_renamed = one.from.parent() == one.to.parent();
            let is_alone = is_renamed || !one.at_once;
            if is_alone || places.has(&one.from) {
                self.move_together(take(&mut together), left);
                places = Names::default();
            }
            // With other capitals it is still the same file, and not one that is in the way
            let place = match is_same_name(&one.from, &one.to) {
                true => Some(one.from.clone()),
                false => self.way_back(&one.from, is_folder(&one.to), &mut names, left),
            };
            match place {
                None => left.push(Event::Moved(one)),
                Some(place) if is_renamed => {
                    let renamed = rename(&one.to, &place).map(|()| Moved {
                        to: place.clone(),
                        left_out: Vec::new(),
                    });
                    self.has_moved_back(one, &place, renamed, left);
                }
                Some(place) if is_alone => self.move_together(vec![(one, place)], left),
                Some(place) => {
                    places.take(&one.to);
                    together.push((one, place));
                }
            }
        }
        self.move_together(together, left);
    }

    fn move_together(&mut self, moved: Vec<(Move, PathBuf)>, left: &mut Vec<Event>) {
        let Some((first, _)) = moved.first() else {
            return;
        };
        self.running.set_name(name_of(&first.to));
        let paths = moved
            .iter()
            .map(|(one, place)| (one.to.clone(), place.clone()));
        let done = move_files(&paths.collect::<Vec<_>>(), &self.running.progress);
        for ((one, place), done) in moved.into_iter().zip(done) {
            self.has_moved_back(one, &place, done, left);
        }
    }

    fn has_moved_back(
        &mut self,
        one: Move,
        place: &Path,
        moved: Result<Moved, FileError>,
        left: &mut Vec<Event>,
    ) {
        match moved {
            Ok(Moved { to, left_out }) if left_out.is_empty() => {
                self.gone.push(one.to);
                self.has_made(to);
            }
            // It was only copied. The next Ctrl+Z begins with taking away that copy
            Ok(Moved { to, left_out }) => {
                self.fail_all(left_out);
                left.push(Event::Made(to));
                left.push(Event::Moved(one));
            }
            Err(why) => {
                // Once it is gone, trying again would only be in the way of everything before it
                let has_come = !one.at_once && has_come(&why, place);
                let can_try_again = is_there(&one.to) && !has_come;
                self.fail(&one.to, why);
                if can_try_again {
                    left.push(Event::Moved(one));
                }
            }
        }
    }

    /// Takes files out of the Recycle Bin.
    fn take_out(&mut self, binned: Vec<(PathBuf, Binned)>, left: &mut Vec<Event>) {
        let mut names = names_of(binned.iter().map(|(path, _)| path));
        let mut ready = Vec::new();
        for (path, bin) in binned {
            match self.way_back(&path, is_folder(bin.place()), &mut names, left) {
                Some(place) => ready.push((path, bin, place)),
                None => left.push(Event::Recycled { path, bin }),
            }
        }
        let files = ready
            .iter()
            .map(|(_, bin, place)| (bin.clone(), place.clone()));
        let done = restore(files.collect(), &self.running.progress);
        for ((path, bin, place), done) in ready.into_iter().zip(done) {
            match done {
                Ok(()) => self.has_made(place),
                Err(why) => {
                    self.fail(&path, why);
                    // Somebody can have emptied the Recycle Bin
                    if is_there(bin.place()) {
                        left.push(Event::Recycled { path, bin });
                    }
                }
            }
        }
    }

    fn make_again(&mut self, folder: PathBuf, left: &mut Vec<Event>) {
        match make_way(&folder) {
            Ok(()) => self.has_made(folder),
            Err(why) => {
                self.fail(&folder, why);
                left.push(Event::Removed(folder));
            }
        }
    }
}

/// Makes a folder and the ones above it, as far as they aren't there.
fn make_way(folder: &Path) -> Result<(), FileError> {
    if is_there(folder) {
        return Ok(());
    }
    if let Some(above) = folder.parent() {
        make_way(above)?;
    }
    make_folder(folder)
}

/// Nothing else may come to a place that one of these goes back to.
fn names_of<'a>(paths: impl Iterator<Item = &'a PathBuf>) -> Names {
    let mut names = Names::default();
    for path in paths {
        names.take(path);
    }
    names
}

fn is_same_name(one: &Path, other: &Path) -> bool {
    let [one, other] = [one, other].map(|path| path.to_string_lossy().to_lowercase());
    one == other
}

/// Whether the file of this event is at that place now.
fn is_at(event: &Event, place: &Path) -> bool {
    match event {
        Event::Made(path) | Event::Moved(Move { to: path, .. }) => is_same_name(path, place),
        _ => false,
    }
}

/// A move to another drive has failed, and still the whole file is at its new place. When the name was
/// taken, that is another file.
fn has_come(why: &FileError, to: &Path) -> bool {
    !matches!(why, FileError::Exists) && is_there(to)
}

fn is_folder(path: &Path) -> bool {
    details(path).is_ok_and(|listed| listed.is_folder())
}

fn item(path: &Path, listed: &Listed) -> Item {
    Item {
        path: path.display().to_string(),
        name: name_of(path),
        marks: Vec::new(),
        is_folder: listed.is_folder(),
        size: listed.size,
        modified: seconds(listed.modified),
    }
}

fn first_names(paths: &[&Path]) -> Vec<String> {
    let first = paths.iter().take(MOST_NAMES).map(|path| name_of(path));
    let has_more = paths.len() > MOST_NAMES;
    first.chain(has_more.then(|| "…".to_owned())).collect()
}

type Unfit = (PathBuf, Measured, NoBin);

/// One question for every reason that there is.
pub fn questions_for_good<'a>(files: impl Iterator<Item = &'a Unfit> + Clone) -> Vec<Question> {
    let reasons = [
        (NoBin::TooLarge, ForGood::TooLarge),
        (NoBin::BadPath, ForGood::BadPath),
        (NoBin::NoBin, ForGood::NoBin),
    ];
    let questions = reasons.into_iter().map(|(reason, why)| {
        let these = files.clone().filter(|(_, _, other)| *other == reason);
        let paths: Vec<&Path> = these.clone().map(|(path, ..)| &**path).collect();
        let all = Amount {
            files: these.clone().map(|(_, size, _)| size.files).sum(),
            bytes: these.map(|(_, size, _)| size.bytes).sum(),
        };
        let names = first_names(&paths);
        Question::ForGood { all, names, why }
    });
    let is_needed = |question: &Question| matches!(question, Question::ForGood { names, .. } if !names.is_empty());
    questions.filter(is_needed).collect()
}

/// A file doesn't fit in the Recycle Bin any more, after nobody was asked about it. The next try
/// asks.
fn no_longer(why: NoBin) -> FileError {
    match why {
        NoBin::TooLarge => FileError::Full,
        NoBin::BadPath => FileError::BadName,
        NoBin::NoBin => FileError::Forbidden,
    }
}

impl From<Measured> for Amount {
    fn from(Measured { files, bytes, .. }: Measured) -> Self {
        Self { files, bytes }
    }
}

impl From<FileError> for Reason {
    fn from(why: FileError) -> Self {
        match why {
            FileError::InUse => Self::InUse,
            FileError::Forbidden => Self::Forbidden,
            FileError::Gone => Self::Gone,
            FileError::Full => Self::Full,
            FileError::Exists => Self::Exists,
            FileError::IntoItself => Self::IntoItself,
            FileError::BadName => Self::BadName,
            FileError::Stopped | FileError::Windows(_) => Self::Refused(why.to_string()),
        }
    }
}
