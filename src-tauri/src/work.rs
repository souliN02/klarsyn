//! What a job does, from the first look at the files to the last one, and how that is taken back.
//! Everything that was done is written down right after it happened, so a job that was stopped or
//! that failed half way can be undone up to there.

use std::{
    collections::HashMap,
    mem::{discriminant, take},
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use klarsyn_core::{is_allowed, next_name};
use klarsyn_winfs::{
    Arrived, Binned, Checked, Contents, FileError, Fitting, LeftOut, Listed, Measured, NoBin,
    Progress, check_for_bin, copy_files, delete_files, details, make_file, make_folder, measure,
    move_files, read_folder, recycle, remove_empty, rename, restore, set_attributes,
};

use crate::{
    actions::{
        Action, Amount, Answer, Failed, ForGood, Items, Kind, Outcome, Question, Reason, Stage,
    },
    commands::Item,
    jobs::{App, Group, Running, Shared, Wish, lock},
    list::seconds,
    lists::Chosen,
    overlay::Coming,
    plan::{Names, Plan, Put, Way, in_order, is_in, is_real_folder, is_there, name_of, outermost},
};

/// The window only needs these to select them.
const MOST_MADE: usize = 1000;
/// Nobody reads more reasons than this.
const MOST_FAILED: usize = 100;
/// How many names there are in a question.
const MOST_NAMES: usize = 5;
/// Most jobs are done long before this. Somebody who moves some files out of a folder and then deletes
/// the folder is hardly faster.
const PATIENCE: Duration = Duration::from_secs(1);

/// Something that was really done.
#[derive(Debug)]
pub enum Event {
    Made(PathBuf),
    Moved(Move),
    Recycled {
        path: PathBuf,
        bin: Binned,
    },
    /// An empty folder, with the marks that it had.
    Removed {
        folder: PathBuf,
        attributes: u32,
    },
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
    /// Why it takes files away, if it does.
    wish: Option<Wish>,
    /// When the first file was touched. Every question comes before that.
    began: Instant,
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
            wish: None,
            began: Instant::now(),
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
        let job = self.running.id;
        self.remember(job, self.began);
        self.shared.has_taken(job, &self.gone);
        self.shared.overlay.end(job, self.gone);
        self.running.set_stage(Stage::Done(self.outcome));
        self.shared.tell_window(&self.running, self.app);
    }

    /// Puts what was done on the list for Ctrl+Z. That goes by when a job began, because a short one
    /// can begin and end while a long one goes on.
    fn remember(&mut self, job: u32, began: Instant) {
        let events = take(&mut self.events);
        if !events.is_empty() {
            let mut done = lock(&self.shared.done);
            let place = done.partition_point(|group| group.began <= began);
            done.insert(place, Group { began, job, events });
        }
    }

    fn act(&mut self, action: Action) -> Done {
        match action {
            Action::Copy { items, into } => {
                let files = self.files(items);
                self.bring(files, &into, false)
            }
            Action::Move { items, into } => {
                let files = self.files_to_take(items, Wish::Move(into.clone()));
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

    /// The same for an action that takes them away.
    fn files_to_take(&mut self, items: Items, wish: Wish) -> Vec<Chosen> {
        self.wish = Some(wish);
        let mut files = outermost(self.files(items));
        self.wait_for_others(files.iter().map(|file| &*file.path));
        files.retain(|file| self.may_take(&file.path));
        files
    }

    fn wait_for_others<'b>(&self, files: impl Iterator<Item = &'b Path> + Clone) {
        let start = Instant::now();
        while start.elapsed() < PATIENCE
            && !self.running.progress.is_stopped()
            && files.clone().any(|path| self.shared.overlay.is_busy(path))
        {
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Leaves out what another job is busy with. That is told, unless it does the same with it,
    /// because somebody who presses Delete twice means the same files. Only before this job has
    /// hidden anything itself.
    fn may_take(&mut self, path: &Path) -> bool {
        let overlay = &self.shared.overlay;
        if !overlay.is_going(path) && !overlay.is_busy(path) {
            return true;
        }
        if !self.is_double(path, false) {
            self.fail_as(path, Reason::Busy);
        }
        false
    }

    /// Another job does the same with this file, or has just done it.
    fn is_double(&self, path: &Path, or_was_done: bool) -> bool {
        let job = self.running.id;
        let is_same = |wish| self.shared.is_taken(path, wish, job, or_was_done);
        self.wish.as_ref().is_some_and(is_same)
    }

    /// Hides the rows of files that go away. Another job can have begun with some of them in the
    /// meantime, and then they are left out.
    fn hide<T>(&mut self, mut files: Vec<T>, path: impl Fn(&T) -> &Path) -> Vec<T> {
        let shared = self.shared.clone();
        let _only_this_job = lock(&shared.hiding);
        files.retain(|file| self.may_take(path(file)));
        let going = files.iter().map(|file| path(file).to_owned());
        self.show(going.collect(), Vec::new());
        files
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
        if let Some(wish) = &self.wish {
            self.shared.takes(self.running.id, wish, &going);
        }
        self.shared.overlay.set(self.running.id, going, coming);
    }

    /// From here on files are touched.
    fn start(&mut self, all: Amount) {
        self.began = Instant::now();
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

    /// A file couldn't be taken away. That is no mistake when another job has just done the same.
    fn fail_to_take(&mut self, path: &Path, why: FileError) {
        if !matches!(why, FileError::Gone) || !self.is_double(path, true) {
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

    /// What there is in all of these. The bytes come along when that is a single file, or something
    /// that Windows does in one step. Then nothing is looked up on the disk.
    fn amount<'b>(&self, files: impl Iterator<Item = (&'b Path, Option<u64>)>) -> Done<Amount> {
        let mut all = Amount::default();
        for (path, bytes) in files {
            self.go_on()?;
            match bytes {
                Some(bytes) => {
                    all.files += 1;
                    all.bytes += bytes;
                }
                None => all.add(measure(path, &self.running.progress)),
            }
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
        if clipped.paths.is_empty() {
            self.fail_as(Path::new(""), Reason::NotOnDisk);
            return Ok(());
        }
        let files = Items::Paths(clipped.paths);
        if !clipped.is_cut {
            let files = self.files(files);
            return self.bring(files, into, false);
        }
        self.running.set_kind(Kind::Move);
        let files = self.files_to_take(files, Wish::Move(into.to_owned()));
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
            self.fail_to_take(&path, why);
        }
        self.settle(&mut plan, is_move)?;
        let old = plan.replacing.iter().map(|(_, old)| old.clone());
        let for_good = self.check_for_bin(old.collect(), false)?.others;
        let mut for_good = by_path(for_good);

        let shared = self.shared.clone();
        let only_this_job = lock(&shared.hiding);
        if is_move {
            plan.puts.retain(|put| self.may_take(&put.from));
            plan.replacing.retain(|(put, _)| self.may_take(&put.from));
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
        let sizes = plan.all_puts().map(|put| {
            let bytes = if put.way == Way::Move {
                0
            } else {
                put.listed.size
            };
            let is_known = put.way == Way::Move || !is_real_folder(&put.listed);
            (&*put.from, is_known.then_some(bytes))
        });
        let all = self.amount(sizes)?;
        self.start(all);

        let mut stuck = self.put_all(plan.puts);
        for (put, old) in in_order(plan.replacing) {
            self.go_on()?;
            let from = put.from.clone();
            // What is in its way should have gone somewhere else itself
            let is_stuck = stuck.iter().any(|from| is_in(from, &old));
            if is_stuck {
                self.fail(&from, FileError::Exists);
            }
            let agreed = for_good.remove(&old);
            if is_stuck || !self.replace(put, old, agreed) {
                stuck.push(from);
            }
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
            if is_move && !self.may_take(from) {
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

    /// Gives back the files that haven't come to their new place.
    fn put_all(&mut self, puts: Vec<Put>) -> Vec<PathBuf> {
        let is_copy = puts.first().is_some_and(|put| put.way == Way::Copy);
        let paths = puts.iter().map(|put| (put.from.clone(), put.to.clone()));
        let (paths, progress) = (paths.collect::<Vec<_>>(), &self.running.progress);
        let arrived = match is_copy {
            true => copy_files(&paths, progress),
            false => move_files(&paths, progress),
        };
        let mut stuck = Vec::new();
        for (put, arrived) in puts.into_iter().zip(arrived) {
            let from = put.from.clone();
            if !self.has_arrived(put, arrived) {
                stuck.push(from);
            }
        }
        stuck
    }

    /// Says whether there is something at the new place now.
    fn put(&mut self, put: Put) -> bool {
        self.put_all(vec![put]).is_empty()
    }

    /// Writes down what came of it. Says whether there is something at the new place now.
    pub fn has_arrived(&mut self, put: Put, arrived: Result<Arrived, FileError>) -> bool {
        let Put { from, to, way, .. } = put;
        let at_once = way == Way::Move;
        match arrived {
            Ok(Arrived { to, left_out }) => {
                self.has_made(to.clone());
                if way != Way::Copy && left_out.is_empty() {
                    self.gone.push(from.clone());
                    self.events.push(Event::Moved(Move { from, to, at_once }));
                    return true;
                }
                // The original is still there, whole, so undo takes away the copy
                self.events.push(Event::Made(to));
                let is_stop = |one: &LeftOut| matches!(one.why, FileError::Stopped);
                if way != Way::Copy && !left_out.iter().all(is_stop) {
                    self.fail_as(&from, Reason::OnlyCopied);
                }
                self.fail_all(left_out);
                true
            }
            // The whole copy can be there when a part of the original couldn't be deleted. Then the
            // copy may be all that is left of a file, so undo brings it back
            Err(why) => {
                let has_come = way == Way::MoveByCopying && has_come(&why, &to);
                self.fail_to_take(&from, why);
                if has_come {
                    self.events.push(Event::Moved(Move { from, to, at_once }));
                }
                has_come
            }
        }
    }

    /// Puts a new file in the place of an old one. When that fails, the old one is back at once.
    /// `agreed` is the old one when somebody has agreed to lose it. Says whether the new one is there.
    // shortcut: in a protected folder this asks for admin rights twice for every file, until somebody
    // says no. Give Windows' engine all of them together when that happens to anybody
    pub fn replace(&mut self, put: Put, old: PathBuf, agreed: Option<Contents>) -> bool {
        if !is_there(&old) {
            return self.put(put);
        }
        if let Some(agreed) = agreed {
            return self.replace_for_good(put, agreed);
        }
        // Not the progress of the job, because a stop may not come between the two halves
        let alone = self.running.progress.alone();
        let checked = check_for_bin(vec![old.clone()], &alone);
        if let Some((_, why)) = checked.others.first() {
            self.fail(&old, no_longer(*why));
            return false;
        }
        match self.to_bin(checked.fitting, &alone).pop() {
            Some((_, Ok(bin))) => {
                let path = old.clone();
                self.events.push(Event::Recycled {
                    path,
                    bin: bin.clone(),
                });
                let has_come = self.put(put);
                if !has_come {
                    self.take_out_again(old, bin);
                }
                has_come
            }
            Some((_, Err(why))) => {
                self.fail(&old, why);
                false
            }
            None => self.put(put), // it has just gone
        }
    }

    fn take_out_again(&mut self, old: PathBuf, bin: Binned) {
        let alone = self.running.progress.alone();
        let restored = restore(vec![(bin, old.clone())], &alone).pop();
        match restored {
            Some(Err(why)) => self.fail(&old, why), // Ctrl+Z tries it once more
            _ => _ = self.events.pop(),
        }
    }

    /// The old one can't go to the Recycle Bin, and somebody has agreed to lose it. It only goes
    /// when the new one is there.
    fn replace_for_good(&mut self, put: Put, agreed: Contents) -> bool {
        let old = agreed.path().to_owned();
        let is_folder = put.listed.is_folder();
        let aside = Names::default().beside(&old, is_folder);
        let aside = match agreed.check_same().and_then(|()| rename(&old, &aside)) {
            Ok(aside) => aside,
            Err(why) => {
                self.fail(&old, why);
                return false;
            }
        };
        let at = self.events.len();
        self.events.push(Event::Moved(Move {
            from: old.clone(),
            to: aside.clone(),
            at_once: true,
        }));
        let (has_come, alone) = (self.put(put), self.running.progress.alone());
        let done = match has_come {
            true => delete_files(vec![agreed.moved_to(&aside)], &alone).pop(),
            false => Some(rename(&aside, &old).map(drop)),
        };
        match done {
            Some(Err(why)) => self.fail(&aside, why),
            _ => _ = self.events.remove(at),
        }
        has_come
    }

    /// Removes a folder after everything in it was moved. Something can be left that was skipped or
    /// that couldn't be moved, and the window knows about that.
    fn remove_if_empty(&mut self, folder: PathBuf) {
        if !read_folder(&folder).is_ok_and(|mut items| items.next().is_none()) {
            return;
        }
        // Such as the one that says that it has its own icon
        let attributes = details(&folder).map_or(0, |listed| listed.attributes);
        match remove_empty(&folder) {
            Ok(()) => {
                self.gone.push(folder.clone());
                self.events.push(Event::Removed { folder, attributes });
            }
            Err(why) => self.fail(&folder, why),
        }
    }
}

// Deleting, renaming and new files

impl Work<'_> {
    fn recycle(&mut self, items: Items) -> Done {
        let files = self.files_to_take(items, Wish::Delete);
        if files.is_empty() {
            return Ok(());
        }
        self.ask_about_system(&files)?;
        let paths = files.into_iter().map(|file| file.path).collect();
        let paths = self.hide(paths, |path: &PathBuf| path);
        let checked = self.check_for_bin(paths, true)?;
        for (path, why) in checked.failed {
            self.fail_to_take(&path, why);
        }
        let mut all = Amount {
            files: checked.fitting.files().count() as u64,
            bytes: 0,
        };
        for (contents, _) in &checked.others {
            all.add(contents.size());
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
        let agreed = checked.others.into_iter().map(|(contents, _)| contents);
        self.delete_all(agreed.collect())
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
    /// the others, the way they were in the question. When the rows of these are hidden, they come
    /// back while a question is open.
    fn check_for_bin(&mut self, mut paths: Vec<PathBuf>, are_hidden: bool) -> Done<Checked> {
        let mut agreed = HashMap::new();
        // Again after every question, because nobody knows how long the answer took
        loop {
            let mut checked = check_for_bin(paths.clone(), &self.running.progress);
            self.go_on()?;
            let others = checked.others.iter();
            let new = others.filter(|(contents, _)| !agreed.contains_key(contents.path()));
            let questions = questions_for_good(new);
            if questions.is_empty() {
                for (contents, _) in &mut checked.others {
                    if let Some(seen) = agreed.remove(contents.path()) {
                        *contents = seen;
                    }
                }
                return Ok(checked);
            }
            if are_hidden {
                self.show(Vec::new(), Vec::new());
            }
            for question in questions {
                self.ask(question)?;
            }
            if are_hidden {
                paths = self.hide(paths, |path: &PathBuf| path);
            }
            for (path, contents) in by_path(checked.others) {
                agreed.entry(path).or_insert(contents);
            }
        }
    }

    fn delete(&mut self, items: Items) -> Done {
        let files = self.files_to_take(items, Wish::Delete);
        self.ask_about_system(&files)?;
        let (mut all, mut seen) = (Amount::default(), Vec::new());
        for Chosen { path, .. } in files {
            match Contents::of(&path, &self.running.progress) {
                Ok(contents) => {
                    all.add(contents.size());
                    seen.push(contents);
                }
                // Nobody has to agree to lose what isn't there
                Err(why) => self.fail_to_take(&path, why),
            }
            self.go_on()?;
        }
        if seen.is_empty() {
            return Ok(());
        }
        let names: Vec<&Path> = seen.iter().map(Contents::path).collect();
        self.ask(Question::ForGood {
            all,
            names: first_names(&names),
            why: ForGood::Wanted,
        })?;
        let seen = self.hide(seen, Contents::path);
        self.start(all);
        self.delete_all(seen)
    }

    /// Everything that somebody has agreed to lose.
    fn delete_all(&mut self, files: Vec<Contents>) -> Done {
        let paths = files.iter().map(|contents| contents.path().to_owned());
        let paths: Vec<_> = paths.collect();
        let deleted = delete_files(files, &self.running.progress);
        for (path, deleted) in paths.into_iter().zip(deleted) {
            match deleted {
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
        self.wait_for_others([&*from].into_iter());
        if !self.may_take(&from) {
            return Ok(());
        }
        let coming = details(&from).map(|listed| Coming {
            path: to.clone(),
            listed,
        });
        self.show(vec![from.clone()], coming.into_iter().collect());
        match rename(&from, &to) {
            Ok(to) => {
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
                Ok(path) => {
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
        let last = lock(&shared.done).last().map(|group| group.job);
        if shared.is_going_since(last.unwrap_or_default(), self.running.id) {
            self.fail_as(Path::new(""), Reason::StillGoing);
            return Ok(());
        }
        let last = lock(&shared.done).pop();
        let Some(Group { began, job, events }) = last else {
            return Ok(());
        };
        shared.forget_taken();
        let (mut events, mut left) = (events, Vec::new());
        let done = self.take_back(&mut events, &mut left);
        left.extend(events.into_iter().rev());
        left.reverse();
        self.events = left;
        self.remember(job, began);
        done
    }

    /// From the last event to the first. `left` gets the ones that didn't work, the last one first.
    fn take_back(&mut self, events: &mut Vec<Event>, left: &mut Vec<Event>) -> Done {
        let made = events.iter().filter_map(|event| match event {
            Event::Made(path) if is_there(path) => Some(path.clone()),
            _ => None,
        });
        let agreed = self.check_for_bin(made.collect(), false)?.others;
        let mut agreed = by_path(agreed);
        self.show_taken_back(events);
        let sizes = events.iter().map(|event| match event {
            Event::Moved(Move { to, at_once, .. }) => (&**to, at_once.then_some(0)),
            Event::Made(path) | Event::Recycled { path, .. } => (&**path, Some(0)),
            Event::Removed { folder, .. } => (&**folder, Some(0)),
        });
        let all = self.amount(sizes)?;
        self.start(all);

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
                    Event::Removed { folder, attributes } => {
                        self.make_again(folder, attributes, left);
                    }
                }
            }
            self.take_away(made, &mut agreed, left);
            self.take_out(binned, left);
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
                Event::Removed { .. } => continue,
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
        agreed: &mut HashMap<PathBuf, Contents>,
        left: &mut Vec<Event>,
    ) {
        let (made, gone): (Vec<_>, Vec<_>) = made.into_iter().partition(|path| is_there(path));
        self.gone.extend(gone);
        let (for_good, binned): (Vec<_>, Vec<_>) =
            made.into_iter().partition(|path| agreed.contains_key(path));
        let seen = for_good.iter().filter_map(|path| agreed.remove(path));
        let deleted = delete_files(seen.collect(), &self.running.progress);
        let mut done: Vec<_> = for_good.into_iter().zip(deleted).collect();
        // After a stop the check would leave files out without a word
        let checked = check_for_bin(binned, &self.running.progress.alone());
        let others = checked.others.into_iter();
        done.extend(others.map(|(contents, why)| {
            let path = contents.path().to_owned();
            (path, Err(no_longer(why)))
        }));
        let failed = checked.failed.into_iter();
        done.extend(failed.map(|(path, why)| (path, Err(why))));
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
                    let renamed = rename(&one.to, &place).map(|to| Arrived {
                        to,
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
        moved: Result<Arrived, FileError>,
        left: &mut Vec<Event>,
    ) {
        match moved {
            Ok(Arrived { to, left_out }) if left_out.is_empty() => {
                self.gone.push(one.to);
                self.has_made(to);
            }
            // It was only copied. The next Ctrl+Z begins with taking away that copy
            Ok(Arrived { to, left_out }) => {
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

    fn make_again(&mut self, folder: PathBuf, attributes: u32, left: &mut Vec<Event>) {
        let made = match is_there(&folder) {
            true => Ok(()),
            false => make_way(&folder).and_then(|()| set_attributes(&folder, attributes)),
        };
        match made {
            Ok(()) => self.has_made(folder),
            Err(why) => {
                self.fail(&folder, why);
                left.push(Event::Removed { folder, attributes });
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
    make_folder(folder).map(drop)
}

fn by_path(files: Vec<(Contents, NoBin)>) -> HashMap<PathBuf, Contents> {
    let files = files.into_iter();
    files
        .map(|(contents, _)| (contents.path().to_owned(), contents))
        .collect()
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

/// One question for every reason that there is.
pub fn questions_for_good<'a>(
    files: impl Iterator<Item = &'a (Contents, NoBin)> + Clone,
) -> Vec<Question> {
    let reasons = [
        (NoBin::TooLarge, ForGood::TooLarge),
        (NoBin::BadPath, ForGood::BadPath),
        (NoBin::Unread, ForGood::Unread),
        (NoBin::NoBin, ForGood::NoBin),
    ];
    let mut questions = Vec::new();
    for (reason, why) in reasons {
        let (mut all, mut paths) = (Amount::default(), Vec::new());
        for (contents, _) in files.clone().filter(|(_, other)| *other == reason) {
            all.add(contents.size());
            paths.push(contents.path());
        }
        if !paths.is_empty() {
            let names = first_names(&paths);
            questions.push(Question::ForGood { all, names, why });
        }
    }
    questions
}

/// A file doesn't fit in the Recycle Bin any more, after nobody was asked about it. The next try
/// asks.
fn no_longer(why: NoBin) -> FileError {
    match why {
        NoBin::TooLarge => FileError::Full,
        NoBin::BadPath => FileError::BadName,
        NoBin::Unread | NoBin::NoBin => FileError::Forbidden,
    }
}

impl Amount {
    fn add(&mut self, size: Measured) {
        self.files += size.files;
        self.bytes += size.bytes;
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
            FileError::Changed => Self::Changed,
            FileError::Stopped | FileError::Windows(_) => Self::Refused(why.to_string()),
        }
    }
}
