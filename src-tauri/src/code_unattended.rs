//! Starting a piece of work when nobody is watching, and never claiming more than is known.
//!
//! Step D of the build order from the local-rig read, and the last of it. A (`llm::seats`)
//! gave this machine a model per kind of job, B a `kind` on a task that picks it, C
//! (`code_scratch`) somewhere for one job to leave a value for the next, and E
//! (`code_foreman`) something that fills the board. All of that still waited for a person to
//! press the button on each job. This is the button being pressed once for several.
//!
//! ## The rule this is built around
//!
//! Trident, on `code_tasks`: *"Stored, it survives a crash as a lie."* A `running` flag
//! written to the database is true for as long as the process lives and false the instant it
//! does not, and nothing writes the correction -- so the next open reads "running" about
//! work that stopped hours ago.
//!
//! So nothing here stores that a run **is** happening. What is stored is **what was started
//! and when**, together with the id of the process that started it, and `reconcile` turns
//! any unfinished run from a process that is no longer this one into what it actually is:
//! a run that never reported back, with the time AETHER1 *noticed* rather than a made-up
//! ending. `Run::noticed` is what keeps those two apart on screen.
//!
//! The queue is a different kind of fact and is stored without apology: a list of jobs
//! waiting is still true after a crash. **It is never started on open**, though. Picking the
//! work back up is a decision, and a decision belongs to the operator.
//!
//! ## One at a time
//!
//! The jobs run one after another, not together. Four workers on one 16 GB card is four
//! requests against one resident model, serialised by the server anyway -- so running them
//! in parallel would buy nothing and make the card thrash. The split that works is the one
//! already settled: a planner on a laptop harness, earmarked workers on the desktop host.
//!
//! ## What happens when something needs a person
//!
//! Nothing here loosens a gate, and the one that matters is already right: `code_proxy`
//! raises its card only when somebody is there to see it (`code_proxy::watched`), and
//! answers a question nobody can see with a refusal. Unattended work therefore fails closed
//! at the network boundary rather than hanging on a card in an empty room. Everything a job
//! does is inside `code_sandbox`, and a machine with no sandbox refuses before the queue is
//! allowed to start at all.

use serde::{Deserialize, Serialize};

use crate::llm::MemoryDb;

/// Where the queue and the record of what ran are kept.
pub const SETTING: &str = "unattended";

/// How many finished runs are kept. A log, not an archive: what the operator wants on
/// opening the panel is what happened while they were away, and the journal already holds
/// each task's actions in full.
pub const MAX_RUNS: usize = 50;

/// How many jobs may be waiting at once. The same reasoning as `code_foreman::MAX_BRIEFS`:
/// a queue longer than this is not a plan, and every job in it can edit the project.
pub const MAX_QUEUE: usize = 16;

/// This process, as a string.
///
/// Not a name or a pid -- a pid is reused, and a reused pid would make a dead run look
/// alive again. Just something that is different every time AETHER1 starts, which is all
/// `reconcile` needs to tell "this process started it" from "some earlier one did".
pub fn boot() -> &'static str {
    static BOOT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    BOOT.get_or_init(|| {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.as_nanos())
            .unwrap_or_default();
        format!("{at:x}-{}", std::process::id())
    })
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default()
}

/// How a run ended. There is no variant for "it is going", on purpose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "how", rename_all = "lowercase")]
pub enum Ended {
    /// The engine finished and said what it did. A non-zero status is still a finish: an
    /// engine that worked for ten minutes and then gave up has said something worth reading.
    Worked { status: i32 },
    /// It could not be started, or it failed in a way AETHER1 saw.
    Failed { why: String },
    /// AETHER1 stopped while this was going, so what it did is not known from here. The
    /// task's own journal and the project's checkpoints are where to look.
    Unknown,
}

/// One run that was started, and what is known about how it ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub task: String,
    /// What the task was called when it started, so a renamed or deleted task still reads.
    pub title: String,
    pub started_at: u64,
    /// Which process started it. See `boot`.
    pub by: String,
    #[serde(default)]
    pub ended: Option<Ended>,
    #[serde(default)]
    pub ended_at: Option<u64>,
    /// True when `ended_at` is when AETHER1 *noticed* rather than when the run ended -- the
    /// reconciled case. Shown, because "ended at 02:14" and "was gone by 02:14" are
    /// different claims and only one of them is true here.
    #[serde(default)]
    pub noticed: bool,
    /// Which time round this is for this piece of work, counting from one. A second round
    /// exists only because a reviewer found something in the first.
    #[serde(default)]
    pub round: u32,
    /// What the reviewer made of the work this run did, once it has been marked. `None`
    /// means it was not marked -- no model earmarked, no checkpoint, nothing changed -- and
    /// that is deliberately not the same value as a review that found nothing.
    #[serde(default)]
    pub marked: Option<Marked>,
}

/// A review, as the board keeps it.
///
/// The whole `code_review::Review` is not stored: fifty runs each holding a verdict per file
/// is a log turning into an archive, which `MAX_RUNS` exists to prevent. What is kept is what
/// the operator reads on the board and what the next round was told, both of which are
/// claims about the past and stay true.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marked {
    /// Nothing found, and something was read. Never true of a review that read nothing --
    /// see `code_review::Review::clean`.
    pub clean: bool,
    /// One line for the board: what was found, by which model.
    pub says: String,
    /// True when the work was sent back because of this. False with `clean` false means the
    /// rounds ran out, or the loop is switched off.
    pub sent_back: bool,
}

/// A piece of work a reviewer sent back, and what it is to be told.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Again {
    pub task: String,
    /// Which round this will be, counting from one. The first run of a piece of work is 1.
    pub round: u32,
    /// What the reviewer found, as the worker will be given it.
    pub say: String,
    /// The checkpoint this piece of work is marked against, from the first round. Carried
    /// because each run takes a checkpoint of its own and overwrites the task's -- see
    /// `code_review::Review::since`.
    pub since: String,
}

/// The queue and the log, as stored.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    /// Task ids waiting, in order. Never started on open; see the header.
    #[serde(default)]
    pub queue: Vec<String>,
    /// Work a reviewer sent back, waiting for its next round. Taken before `queue`, because
    /// it is the continuation of something already started rather than a new job -- finishing
    /// one piece of work beats starting a fifth. Stored for the same reason the queue is: a
    /// list of what is waiting is still true after a crash. Cleared by the same stop.
    #[serde(default)]
    pub again: Vec<Again>,
    #[serde(default)]
    pub runs: Vec<Run>,
}

pub fn board(db: &MemoryDb) -> Board {
    db.get_setting(SETTING)
        .ok()
        .flatten()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

fn store(db: &MemoryDb, board: &Board) -> Result<(), String> {
    let value =
        serde_json::to_value(board).map_err(|why| format!("that could not be written: {why}"))?;
    db.set_setting(SETTING, &value)
        .map_err(|why| format!("the unattended board could not be saved: {why}"))
}

/// Turns every unfinished run from a process that is no longer this one into what it is.
///
/// Pure, because this is the whole of the rule the module exists for and it should be
/// testable without a database, a thread or a clock. Returns the board and how many runs it
/// had to correct, so the panel can say so once rather than leaving the operator to spot it.
pub fn reconciled(mut board: Board, boot: &str, now: u64) -> (Board, usize) {
    let mut corrected = 0;
    for run in &mut board.runs {
        if run.ended.is_none() && run.by != boot {
            run.ended = Some(Ended::Unknown);
            run.ended_at = Some(now);
            run.noticed = true;
            corrected += 1;
        }
    }
    (board, corrected)
}

/// Reads the board, correcting anything an earlier process left behind.
///
/// Called wherever the board is read for the operator, rather than once at startup: a
/// correction written at startup would be right, and a correction written here is right even
/// when AETHER1 was killed before startup finished.
pub fn settled(db: &MemoryDb) -> Board {
    let (board, corrected) = reconciled(board(db), boot(), now());
    if corrected > 0 {
        let _ = store(db, &board);
    }
    board
}

/// What a job is given to do: its brief if the foreman wrote one, otherwise the last thing
/// asked in it.
///
/// A task with neither is refused rather than started on nothing, which is the shape an
/// unattended loop goes wrong in -- a worker handed an empty prompt still costs a run, a
/// checkpoint and whatever it decides to do with the silence.
pub fn what_to_do(db: &MemoryDb, task: &crate::code_tasks::Task) -> Result<String, String> {
    if let Some(brief) = task
        .brief
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty())
    {
        return Ok(brief.to_string());
    }
    let said = crate::code_chat::transcript_in(db, &task.session());
    said.iter()
        .rev()
        .find(|message| message.sender == "user" && !message.text.trim().is_empty())
        .map(|message| message.text.trim().to_string())
        .ok_or_else(|| {
            "there is nothing to do in this task yet -- give it a brief, or ask it something \
             once, before setting it going on its own"
                .to_string()
        })
}

/// Held across every read-modify-write of the board.
///
/// Three callers change it -- the operator queueing work, the operator stopping it, and the
/// loop taking the next job -- and all three read it, change it and write it back. Without
/// this, stopping the queue while the loop is between its read and its write leaves the
/// loop's write restoring the jobs that were just taken off, so work the operator asked to
/// stop goes ahead. Found by Codex on #376.
static CHANGING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Reads the board, changes it, and writes it back, with nobody else able to change it in
/// between. The only way the board is written outside of `settled`'s own correction.
///
/// A closure that refuses leaves the board exactly as it was, so a half-applied change is
/// not written: queueing five jobs where the fourth is empty queues none of them.
fn change<R>(
    db: &MemoryDb,
    by: impl FnOnce(&MemoryDb, &mut Board) -> Result<R, String>,
) -> Result<R, String> {
    // A panic in another caller's closure must not make the board unchangeable for the rest
    // of the session: the data behind the lock is the database's, not the lock's.
    let _held = CHANGING.lock().unwrap_or_else(|held| held.into_inner());
    let mut board = settled(db);
    let out = by(db, &mut board)?;
    store(db, &board)?;
    Ok(out)
}

/// Everything the loop needs from the rest of AETHER1, as one thing it can be handed.
///
/// A trait rather than a function so the loop can be driven in a test with a stub that
/// counts what it was asked to do, and so the loop itself never has to know whether it is
/// running under the desktop app or the server.
pub trait Crew: Send + Sync {
    /// Lends the database for the length of one call.
    ///
    /// Lent rather than returned because of where the desktop app keeps it: the engine is
    /// Tauri-managed state, reached through an app handle, and what comes back from that is
    /// borrowed from the handle rather than from `self`. A `fn db(&self) -> &MemoryDb` can
    /// be written for the server and not for the desktop app, and the desktop app is the
    /// case this feature is *for*.
    fn with_db(&self, hand: &mut dyn FnMut(&MemoryDb));
    /// Does one job and says how the engine exited. The implementation is
    /// `commands::code_engine_run`, which takes the checkpoint, picks the model from the
    /// task's kind and writes the exchange into the task's transcript -- the same path the
    /// button takes, which is the point: unattended is *when*, not *what*.
    fn work(&self, task: &str, prompt: &str) -> Result<i32, String>;
    /// Marks what that job did, with the model in the Review seat. See `code_review`.
    ///
    /// On the trait beside `work` for the same reason `work` is: the loop can then be driven
    /// in a test with a reviewer that answers to order, and the decision about what to do
    /// with a verdict is tested without a model server anywhere near it.
    fn review(&self, task: &str, since: Option<&str>)
        -> Result<crate::code_review::Review, String>;
}

/// Reads something out of the lent database.
fn read<R: Default>(crew: &dyn Crew, from: impl FnOnce(&MemoryDb) -> R) -> R {
    let mut from = Some(from);
    let mut out = R::default();
    crew.with_db(&mut |db| {
        if let Some(from) = from.take() {
            out = from(db);
        }
    });
    out
}

/// Puts jobs on the queue. Starts nothing by itself -- `go` does that.
pub fn queue(db: &MemoryDb, tasks: &[String]) -> Result<Board, String> {
    if tasks.is_empty() {
        return Err("there are no pieces of work to set going".to_string());
    }
    change(db, |db, board| {
        for id in tasks {
            let task = crate::code_tasks::resolve(db, Some(id))?;
            // Asked now rather than when its turn comes, so a task with nothing in it is
            // refused while the operator is still here to read why.
            what_to_do(db, &task)?;
            if board.queue.iter().any(|waiting| waiting == id) {
                continue;
            }
            if board.queue.len() >= MAX_QUEUE {
                return Err(format!(
                    "{MAX_QUEUE} pieces of work are already waiting -- let those finish first"
                ));
            }
            board.queue.push(task.id);
        }
        Ok(board.clone())
    })
}

/// Takes everything off the queue. Anything already going is left to finish.
///
/// Stopping the engine mid-run is not offered here because it would be a half-truth: the
/// command it started has already changed whatever it changed, and a checkpoint is the thing
/// that undoes that. What this promises is the only thing it can keep -- nothing else will
/// start.
pub fn clear_queue(db: &MemoryDb) -> Result<usize, String> {
    change(db, |_db, board| {
        // Work sent back for another round is work the operator is stopping too. It is in a
        // different list only because it is taken first, and a stop that left it running
        // would be a stop that did not stop.
        let dropped = board.queue.len() + board.again.len();
        board.queue.clear();
        board.again.clear();
        Ok(dropped)
    })
}

/// Works through the queue, one job at a time, until it is empty.
///
/// Takes its `Crew` rather than reaching for a global, so the loop is driven directly in the
/// tests with no thread and no engine. A job that cannot be started is a finished run with
/// the reason on it rather than a stop: one task missing its brief should not strand the
/// four behind it.
pub fn drain(crew: &dyn Crew) -> usize {
    let mut done = 0;
    loop {
        // Taking the next job and writing down that it started is one change, not two: if
        // the operator clears the queue in between, that stop must not be undone by this
        // loop writing back a board it read before the stop. `change` holds the lock across
        // the whole of it, so the queue this reads is the queue as it is now.
        // `read` wants a `Default` to fall back on and there is no honest default here --
        // "nothing was taken" and "the board could not be read" are different answers -- so
        // the database is borrowed directly and what came of it is carried out.
        type Job = (String, String, u64, u32, Option<String>);
        let mut taken: Option<Result<Job, ()>> = None;
        let mut looked = false;
        crew.with_db(&mut |db| {
            looked = true;
            taken = change(db, |db, board| {
                // Work sent back comes before work not started: finishing one job beats
                // beginning a fifth, and a review round left waiting behind four fresh jobs
                // is a round the operator will read hours after the thing it is about.
                let (id, round, sent_back, since) = if !board.again.is_empty() {
                    let again = board.again.remove(0);
                    (again.task, again.round, Some(again.say), Some(again.since))
                } else if !board.queue.is_empty() {
                    (board.queue.remove(0), 1, None, None)
                } else {
                    return Ok(None);
                };
                let job = crate::code_tasks::resolve(db, Some(&id)).and_then(|task| {
                    what_to_do(db, &task).map(|brief| {
                        // A second round starts from the brief and then says what was
                        // found: the worker needs to know what it was asked for before it
                        // is told what is wrong with what it did.
                        let prompt = match &sent_back {
                            Some(say) => format!("{brief}\n\n{say}"),
                            None => brief,
                        };
                        (task.title.clone(), prompt)
                    })
                });
                let started = now();
                match job {
                    Ok((title, prompt)) => {
                        // The start is written before the work begins, and that order is the
                        // point: if AETHER1 dies in the middle, what is on disk says this was
                        // started and says nothing about how it went, which is exactly what
                        // was known.
                        board.runs.push(Run {
                            task: id.clone(),
                            title,
                            started_at: started,
                            by: boot().to_string(),
                            ended: None,
                            ended_at: None,
                            noticed: false,
                            round,
                            marked: None,
                        });
                        trim(board);
                        Ok(Some(Ok((id, prompt, started, round, since))))
                    }
                    Err(why) => {
                        // Written down rather than dropped: a job that vanished between being
                        // queued and its turn is exactly the thing an operator comes back to a
                        // quiet panel wondering about.
                        board.runs.push(Run {
                            task: id,
                            title: String::new(),
                            started_at: started,
                            by: boot().to_string(),
                            ended: Some(Ended::Failed { why }),
                            ended_at: Some(started),
                            noticed: false,
                            round,
                            marked: None,
                        });
                        trim(board);
                        Ok(Some(Err(())))
                    }
                }
            })
            .unwrap_or(None);
        });

        let (id, prompt, started, round, since) = match taken {
            Some(Ok(job)) => job,
            Some(Err(())) => {
                done += 1;
                continue;
            }
            // Nothing waiting, or the board could not be read or written at all. Either way
            // this loop stops rather than spinning on a database that is not answering.
            None => {
                let _ = looked;
                return done;
            }
        };

        let ended = match crew.work(&id, &prompt) {
            Ok(status) => Ended::Worked { status },
            Err(why) => Ended::Failed { why },
        };

        // Marked only when the engine actually ran. A job that could not be started has
        // changed nothing, so there is nothing to mark and a reviewer asked anyway would be
        // marking the round before it.
        let marked = match ended {
            Ended::Worked { .. } => mark(crew, &id, round, since.as_deref()),
            _ => None,
        };
        let send_back = marked
            .as_ref()
            .and_then(|(_, back)| back.clone())
            .map(|(say, since)| Again {
                task: id.clone(),
                round: round + 1,
                say,
                since,
            });
        let marked = marked.map(|(marked, _)| marked);

        // Read again rather than reused: the operator may have queued or stopped more while
        // this ran, and only this run's own row is this loop's to write.
        crew.with_db(&mut |db| {
            let _ =
                change(db, |_db, board| {
                    if let Some(run) = board.runs.iter_mut().find(|run| {
                        run.task == id && run.started_at == started && run.ended.is_none()
                    }) {
                        run.ended = Some(ended.clone());
                        run.ended_at = Some(now());
                        run.marked = marked.clone();
                    }
                    // Queued inside the same change as the verdict that caused it, so a stop
                    // between the two cannot leave a board that says "sent back" with nothing
                    // coming. If the operator cleared the queue while this ran, `again` is
                    // empty here and this adds the one round that was already decided -- which
                    // is the same thing the queue does with a job taken before a stop.
                    if let Some(again) = send_back.clone() {
                        board.again.push(again);
                    }
                    Ok(())
                });
        });
        done += 1;
    }
}

/// Marks one finished run, and says what the worker should be told if anything.
///
/// Returns `None` when the work was not marked at all -- no model earmarked for reviewing,
/// no checkpoint to compare against, the reviewer unreachable. That is deliberately not the
/// same value as a review that found nothing: a board that showed "nothing to fix" for a
/// piece of work nobody looked at would be the one lie this whole feature exists to avoid.
/// The reason is not thrown away; it goes on the run as a line that says it was not marked.
fn mark(
    crew: &dyn Crew,
    task: &str,
    round: u32,
    since: Option<&str>,
) -> Option<(Marked, Option<(String, String)>)> {
    let rounds = read(crew, crate::code_review::rounds);
    let review = match crew.review(task, since) {
        Ok(review) => review,
        Err(why) => {
            return Some((
                Marked {
                    clean: false,
                    says: format!("not marked: {why}"),
                    sent_back: false,
                },
                None,
            ))
        }
    };
    // Rounds left, not rounds used: `round` is the one that just finished, so the next one
    // is `round + 1` and it has to be within the operator's number. With rounds at zero the
    // work is still marked and the verdict still shown -- knowing is useful even when
    // nothing acts on it.
    let may_go_again = round < rounds;
    let back = if may_go_again {
        review
            .for_the_worker()
            .map(|say| (say, review.since.clone()))
    } else {
        None
    };
    let mut says = review.line();
    if !review.clean() && !review.gaps().is_empty() && back.is_none() {
        says.push_str(if rounds == 0 {
            " -- not sent back, rounds are off"
        } else {
            " -- not sent back, out of rounds"
        });
    }
    Some((
        Marked {
            clean: review.clean(),
            says,
            sent_back: back.is_some(),
        },
        back,
    ))
}

fn trim(board: &mut Board) {
    if board.runs.len() > MAX_RUNS {
        let cut = board.runs.len() - MAX_RUNS;
        board.runs.drain(0..cut);
    }
}

/// Starts the loop on its own thread, unless one is already going.
///
/// The flag is in memory and nowhere else, which is the same rule as the rest of this
/// module: "a loop is running" is true only while this process lives, so storing it would
/// be storing something that stops being true without anything writing the correction. A
/// process that dies holding this simply does not have it when it starts again.
pub fn go<C: Crew + 'static>(crew: C) {
    static GOING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if GOING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        // Already working, and it reads the queue each time round, so what was just added
        // is picked up without a second thread.
        return;
    }
    let started = std::thread::Builder::new()
        .name("aether1-unattended".to_string())
        .spawn(move || {
            loop {
                drain(&crew);
                GOING.store(false, std::sync::atomic::Ordering::SeqCst);
                // Work queued between `drain` seeing an empty queue and this flag being
                // cleared would have been told a loop was already going, and then this loop
                // would exit -- leaving it waiting with nothing coming for it. So look once
                // more after letting go, and pick the flag back up if there is something
                // there. Found by Codex on #376.
                let waiting = read(&crew, |db| !settled(db).queue.is_empty());
                if !waiting || GOING.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    // Either nothing is waiting, or a new start request got the flag first
                    // and is now the loop that will work through it.
                    break;
                }
            }
        });
    if started.is_err() {
        GOING.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A crew over a real temporary database with a stub for the engine, so the loop is
    /// driven for real -- the queue, the records and the order -- without one installed.
    struct Stub {
        db: MemoryDb,
        asked: std::sync::Mutex<Vec<(String, String)>>,
        answer: std::sync::Mutex<Vec<Result<i32, String>>>,
        /// What the reviewer says, one entry per marking, oldest first. Empty means nothing
        /// is marked at all, which is every test written before there was a reviewer.
        verdicts: std::sync::Mutex<Vec<Result<crate::code_review::Review, String>>>,
        /// Which checkpoint each marking was asked to read against, in order. `None` is the
        /// first round, which reads against the task's own.
        marked_against: std::sync::Mutex<Vec<Option<String>>>,
    }

    impl Crew for Stub {
        fn with_db(&self, hand: &mut dyn FnMut(&MemoryDb)) {
            hand(&self.db);
        }

        fn work(&self, task: &str, prompt: &str) -> Result<i32, String> {
            self.asked
                .lock()
                .unwrap()
                .push((task.to_string(), prompt.to_string()));
            let mut answers = self.answer.lock().unwrap();
            if answers.is_empty() {
                Ok(0)
            } else {
                answers.remove(0)
            }
        }

        fn review(
            &self,
            _task: &str,
            since: Option<&str>,
        ) -> Result<crate::code_review::Review, String> {
            self.marked_against
                .lock()
                .unwrap()
                .push(since.map(str::to_string));
            let mut verdicts = self.verdicts.lock().unwrap();
            if verdicts.is_empty() {
                Err("nothing is earmarked for reviewing a change".to_string())
            } else {
                verdicts.remove(0)
            }
        }
    }

    fn stub(name: &str) -> Stub {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "aether1_unattended_{name}_{}_{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Stub {
            db: MemoryDb::open(dir.join("aether1_memory.db")).expect("temp db should open"),
            asked: std::sync::Mutex::new(Vec::new()),
            answer: std::sync::Mutex::new(Vec::new()),
            verdicts: std::sync::Mutex::new(Vec::new()),
            marked_against: std::sync::Mutex::new(Vec::new()),
        }
    }

    /// A review that found what is listed, in files named after the findings.
    fn found(gaps: &[&str]) -> crate::code_review::Review {
        crate::code_review::Review {
            model: "a-reviewer".to_string(),
            since: "refs/aether1/checkpoints/000000000001".to_string(),
            done_when: "the tests pass".to_string(),
            looked: gaps
                .iter()
                .enumerate()
                .map(|(n, says)| crate::code_review::Look {
                    file: format!("src/f{n}.rs"),
                    saw: crate::code_review::Saw::Gap,
                    says: (*says).to_string(),
                })
                .collect(),
        }
    }

    /// A review that read something and found nothing.
    fn found_nothing() -> crate::code_review::Review {
        crate::code_review::Review {
            model: "a-reviewer".to_string(),
            since: "refs/aether1/checkpoints/000000000001".to_string(),
            done_when: "the tests pass".to_string(),
            looked: vec![crate::code_review::Look {
                file: "src/a.rs".to_string(),
                saw: crate::code_review::Saw::Nothing,
                says: String::new(),
            }],
        }
    }

    fn job(db: &MemoryDb, title: &str, brief: &str) -> String {
        let task = crate::code_tasks::create(db, title).unwrap();
        crate::code_tasks::set_brief(db, &task.id, Some(brief)).unwrap();
        task.id
    }

    /// The rule the module exists for, and the one thing that must never be got wrong: an
    /// unfinished run from a process that is gone is a run nobody knows the end of, not a
    /// run that is going.
    #[test]
    fn a_run_from_a_process_that_is_gone_is_not_a_run_that_is_going() {
        let board = Board {
            queue: Vec::new(),
            again: Vec::new(),
            runs: vec![
                Run {
                    task: "t1".into(),
                    title: "Yesterday".into(),
                    started_at: 1000,
                    by: "an-older-aether1".into(),
                    ended: None,
                    ended_at: None,
                    noticed: false,
                    round: 1,
                    marked: None,
                },
                Run {
                    task: "t2".into(),
                    title: "Going now".into(),
                    started_at: 2000,
                    by: "this-one".into(),
                    ended: None,
                    ended_at: None,
                    noticed: false,
                    round: 1,
                    marked: None,
                },
                Run {
                    task: "t3".into(),
                    title: "Finished".into(),
                    started_at: 500,
                    by: "an-older-aether1".into(),
                    ended: Some(Ended::Worked { status: 0 }),
                    ended_at: Some(700),
                    noticed: false,
                    round: 1,
                    marked: None,
                },
            ],
        };
        let (settled, corrected) = reconciled(board, "this-one", 3000);
        assert_eq!(corrected, 1);
        assert_eq!(settled.runs[0].ended, Some(Ended::Unknown));
        assert_eq!(settled.runs[0].ended_at, Some(3000));
        // The point of the flag: 3000 is when this was noticed, not when it ended, and the
        // panel must not be able to say otherwise.
        assert!(settled.runs[0].noticed);
        // This process's own run is left alone -- it really is going.
        assert_eq!(settled.runs[1].ended, None);
        // And a finished run keeps its real ending.
        assert_eq!(settled.runs[2].ended_at, Some(700));
        assert!(!settled.runs[2].noticed);

        // Running it twice changes nothing, which matters because it runs on every read.
        let again = reconciled(settled.clone(), "this-one", 9999);
        assert_eq!(again.1, 0);
        assert_eq!(again.0.runs[0].ended_at, Some(3000));
    }

    /// The ordinary pass: three jobs queued, three run in the order they were queued, each
    /// one given its own brief, and the record saying how each ended.
    #[test]
    fn the_queue_is_worked_in_order_and_what_happened_is_written_down() {
        let crew = stub("inorder");
        let first = job(&crew.db, "First", "Do the first thing.");
        let second = job(&crew.db, "Second", "Do the second thing.");
        *crew.answer.lock().unwrap() = vec![Ok(0), Err("the engine fell over".to_string())];

        queue(&crew.db, &[first.clone(), second.clone()]).unwrap();
        assert_eq!(drain(&crew), 2);

        let asked = crew.asked.lock().unwrap().clone();
        assert_eq!(
            asked,
            vec![
                (first.clone(), "Do the first thing.".to_string()),
                (second.clone(), "Do the second thing.".to_string())
            ]
        );

        let board = board(&crew.db);
        assert!(
            board.queue.is_empty(),
            "the queue is emptied as it is worked"
        );
        assert_eq!(board.runs.len(), 2);
        assert_eq!(board.runs[0].ended, Some(Ended::Worked { status: 0 }));
        assert_eq!(
            board.runs[1].ended,
            Some(Ended::Failed {
                why: "the engine fell over".to_string()
            })
        );
        assert!(board.runs.iter().all(|run| run.by == boot()));
        assert!(board.runs.iter().all(|run| !run.noticed));
    }

    /// A job with nothing to do is refused while the operator is still there to read why,
    /// rather than becoming a run that starts the engine on an empty prompt.
    #[test]
    fn a_task_with_nothing_to_do_is_refused_before_it_is_queued() {
        let crew = stub("empty");
        let bare = crate::code_tasks::create(&crew.db, "Nothing in it").unwrap();
        let refused = queue(&crew.db, &[bare.id]).unwrap_err();
        assert!(refused.contains("nothing to do"), "{refused}");
        assert!(board(&crew.db).queue.is_empty());
        assert_eq!(drain(&crew), 0);
    }

    /// The last thing asked stands in for a brief, so a task somebody has been talking to
    /// can be set going without writing the instruction out again.
    #[test]
    fn the_last_thing_asked_is_what_a_task_with_no_brief_is_given() {
        let crew = stub("lastasked");
        let task = crate::code_tasks::create(&crew.db, "Talked to").unwrap();
        crew.db
            .add_message(&task.session(), "user", "find the leak")
            .unwrap();
        crew.db
            .add_message(&task.session(), "assistant", "I had a look")
            .unwrap();

        queue(&crew.db, std::slice::from_ref(&task.id)).unwrap();
        drain(&crew);
        assert_eq!(
            crew.asked.lock().unwrap().clone(),
            vec![(task.id, "find the leak".to_string())]
        );
    }

    /// One job going wrong must not strand the ones behind it, and a task deleted between
    /// being queued and its turn is written down rather than silently skipped.
    #[test]
    fn a_job_that_disappeared_is_recorded_and_the_rest_still_run() {
        let crew = stub("vanished");
        let going = job(&crew.db, "Still here", "Carry on.");
        let doomed = job(&crew.db, "Deleted", "Never happens.");
        queue(&crew.db, &[doomed.clone(), going.clone()]).unwrap();
        crate::code_tasks::delete(&crew.db, &doomed).unwrap();

        assert_eq!(drain(&crew), 2);
        let board = board(&crew.db);
        assert!(matches!(board.runs[0].ended, Some(Ended::Failed { .. })));
        assert_eq!(board.runs[1].task, going);
        assert_eq!(board.runs[1].ended, Some(Ended::Worked { status: 0 }));
        assert_eq!(crew.asked.lock().unwrap().len(), 1);
    }

    /// Stopping is only a promise about what has not started yet, and it says so by doing
    /// exactly that: the queue goes, the record of what ran stays.
    #[test]
    fn stopping_empties_the_queue_and_keeps_the_record() {
        let crew = stub("stop");
        let one = job(&crew.db, "One", "Do it.");
        let two = job(&crew.db, "Two", "Do it.");
        queue(&crew.db, std::slice::from_ref(&one)).unwrap();
        drain(&crew);
        queue(&crew.db, &[two]).unwrap();

        assert_eq!(clear_queue(&crew.db).unwrap(), 1);
        let board = board(&crew.db);
        assert!(board.queue.is_empty());
        assert_eq!(
            board.runs.len(),
            1,
            "what already ran is still on the record"
        );
        assert_eq!(drain(&crew), 0);
    }

    /// Queueing the same task twice leaves one entry: pressing a button twice should not
    /// run a piece of work twice.
    #[test]
    fn a_task_already_waiting_is_not_queued_again() {
        let crew = stub("twice");
        let task = job(&crew.db, "One", "Do it.");
        queue(&crew.db, std::slice::from_ref(&task)).unwrap();
        let board = queue(&crew.db, &[task.clone(), task]).unwrap();
        assert_eq!(board.queue.len(), 1);
    }

    /// Queueing five jobs where one of them is empty queues none of them: a refusal that
    /// half-applied would leave the operator pressing the button again on a list they can no
    /// longer read off the panel.
    #[test]
    fn a_refused_queue_leaves_the_board_exactly_as_it_was() {
        let crew = stub("partial");
        let good = job(&crew.db, "Fine", "Do it.");
        let bare = crate::code_tasks::create(&crew.db, "Nothing in it").unwrap();
        let refused = queue(&crew.db, &[good.clone(), bare.id]).unwrap_err();
        assert!(refused.contains("nothing to do"), "{refused}");
        assert!(
            board(&crew.db).queue.is_empty(),
            "the job before the refusal must not be left waiting"
        );
    }

    /// Stopping the queue while the loop is picking its next job must not be undone by the
    /// loop writing back a board it read before the stop. Taking a job and writing down that
    /// it started is therefore one change under one lock, and this is the test of it: the
    /// stop and the take are raced against each other, and whenever the stop reports that it
    /// dropped the job, that job must never have been worked.
    ///
    /// Reproduced the hole before fixing it -- with the take and the write as two changes,
    /// this fails within a few rounds with a job that ran after being dropped.
    #[test]
    fn a_stop_during_the_loops_next_job_is_not_undone() {
        let crew = std::sync::Arc::new(stub("race"));
        for round in 0..60 {
            let first = job(&crew.db, &format!("First {round}"), "Do it.");
            let second = job(&crew.db, &format!("Second {round}"), "Do it.");
            queue(&crew.db, &[first.clone(), second.clone()]).unwrap();
            crew.asked.lock().unwrap().clear();

            let worker = {
                let crew = std::sync::Arc::clone(&crew);
                std::thread::spawn(move || drain(crew.as_ref() as &dyn Crew))
            };
            let dropped = clear_queue(&crew.db).unwrap();
            worker.join().unwrap();

            let worked = crew.asked.lock().unwrap().len();
            // Two jobs, and the stop lands somewhere in the loop: it either dropped both,
            // dropped the one still waiting, or arrived too late to drop either. However it
            // fell, nothing it reported as dropped may have been worked.
            assert_eq!(
                worked + dropped,
                2,
                "round {round}: {worked} worked and {dropped} dropped is not the two jobs"
            );
            clear_queue(&crew.db).unwrap();
            for id in [first, second] {
                crate::code_tasks::delete(&crew.db, &id).unwrap();
            }
        }
    }

    /// The whole point of the loop: a gap found by the reviewer sends the work back, once,
    /// and the worker is told what was found on top of what it was asked for.
    #[test]
    fn a_gap_sends_the_work_back_with_the_finding_on_it() {
        let crew = stub("sent-back");
        let task = job(&crew.db, "Resolve the SID", "Use the principal identity.");
        *crew.verdicts.lock().unwrap() = vec![
            Ok(found(&["the new branch never calls save()"])),
            Ok(found_nothing()),
        ];
        queue(&crew.db, std::slice::from_ref(&task)).unwrap();
        drain(&crew);

        let asked = crew.asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 2, "the work went round twice and then stopped");
        assert_eq!(
            asked[0].1, "Use the principal identity.",
            "the first round is the brief and nothing else"
        );
        assert!(
            asked[1].1.starts_with("Use the principal identity."),
            "the second round starts from what was asked for"
        );
        assert!(
            asked[1].1.contains("never calls save()"),
            "and carries what the reviewer found: {}",
            asked[1].1
        );

        let runs = board(&crew.db).runs;
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].round, 1);
        assert_eq!(runs[1].round, 2, "the second run says which round it is");
        let first = runs[0].marked.clone().expect("the first run was marked");
        assert!(!first.clean);
        assert!(first.sent_back);
        assert!(first.says.contains("1 thing to fix"), "{}", first.says);
        let second = runs[1]
            .marked
            .clone()
            .expect("the second run was marked too");
        assert!(second.clean);
        assert!(!second.sent_back, "nothing was found, so nothing goes back");
        assert!(board(&crew.db).again.is_empty());
    }

    /// Every round is marked against where the *job* started, not against what the last
    /// round alone changed. Each engine run takes a checkpoint of its own and overwrites the
    /// task's, so without this a second round would be judged on its own small edit and a
    /// fix that left the real gap untouched would read as finished.
    #[test]
    fn later_rounds_are_marked_against_where_the_work_began() {
        let crew = stub("since");
        let task = job(&crew.db, "Two rounds", "Do it.");
        *crew.verdicts.lock().unwrap() = vec![Ok(found(&["not yet"])), Ok(found_nothing())];
        queue(&crew.db, std::slice::from_ref(&task)).unwrap();
        drain(&crew);

        let against = crew.marked_against.lock().unwrap().clone();
        assert_eq!(against.len(), 2);
        assert_eq!(
            against[0], None,
            "the first round reads the task's own checkpoint"
        );
        assert_eq!(
            against[1].as_deref(),
            Some("refs/aether1/checkpoints/000000000001"),
            "and the second is told to read against where the first one started"
        );
    }

    /// The bound. Titus does ten rounds on a hosted model; whatever the number is here, the
    /// loop stops at it and says why rather than going quiet.
    #[test]
    fn the_rounds_run_out_and_the_board_says_so() {
        let crew = stub("rounds-out");
        crew.db
            .set_setting(crate::code_review::ROUNDS_SETTING, &serde_json::json!(2))
            .unwrap();
        let task = job(&crew.db, "Never happy", "Do it.");
        *crew.verdicts.lock().unwrap() = vec![
            Ok(found(&["still wrong"])),
            Ok(found(&["still wrong"])),
            Ok(found(&["still wrong"])),
            Ok(found(&["still wrong"])),
        ];
        queue(&crew.db, std::slice::from_ref(&task)).unwrap();
        drain(&crew);

        assert_eq!(
            crew.asked.lock().unwrap().len(),
            2,
            "two rounds is two runs, not three"
        );
        let runs = board(&crew.db).runs;
        let last = runs[1].marked.clone().expect("marked");
        assert!(!last.sent_back);
        assert!(last.says.contains("out of rounds"), "{}", last.says);
        assert!(board(&crew.db).again.is_empty());
    }

    /// Zero rounds is a real setting and not the same as no reviewer: the work is still
    /// marked, and the verdict is still on the board for the operator to read.
    #[test]
    fn with_rounds_off_the_work_is_still_marked() {
        let crew = stub("rounds-off");
        crew.db
            .set_setting(crate::code_review::ROUNDS_SETTING, &serde_json::json!(0))
            .unwrap();
        let task = job(&crew.db, "Once only", "Do it.");
        *crew.verdicts.lock().unwrap() = vec![Ok(found(&["a thing"]))];
        queue(&crew.db, std::slice::from_ref(&task)).unwrap();
        drain(&crew);

        assert_eq!(crew.asked.lock().unwrap().len(), 1);
        let marked = board(&crew.db).runs[0].marked.clone().expect("marked");
        assert!(!marked.clean);
        assert!(!marked.sent_back);
        assert!(marked.says.contains("rounds are off"), "{}", marked.says);
    }

    /// A review that could not read anything must not read as a pass, and must not send the
    /// work round again either -- there is nothing to act on. The abstain rule, as the loop
    /// sees it.
    #[test]
    fn a_review_that_checked_nothing_neither_passes_nor_loops() {
        let crew = stub("checked-nothing");
        let task = job(&crew.db, "Too big", "Do it.");
        *crew.verdicts.lock().unwrap() = vec![Ok(crate::code_review::Review {
            model: "a-reviewer".to_string(),
            since: "refs/aether1/checkpoints/000000000001".to_string(),
            done_when: "the tests pass".to_string(),
            looked: vec![crate::code_review::Look {
                file: "src/huge.rs".to_string(),
                saw: crate::code_review::Saw::NotChecked,
                says: "too big to look at in one question".to_string(),
            }],
        })];
        queue(&crew.db, std::slice::from_ref(&task)).unwrap();
        drain(&crew);

        assert_eq!(crew.asked.lock().unwrap().len(), 1);
        let marked = board(&crew.db).runs[0].marked.clone().expect("marked");
        assert!(!marked.clean, "nothing read is not a pass");
        assert!(!marked.sent_back, "and there is nothing to send back");
        assert!(
            marked.says.contains("nothing could be checked"),
            "{}",
            marked.says
        );
    }

    /// With no reviewer the loop behaves exactly as it did before this existed, and says on
    /// the board that the work was not marked -- rather than leaving a blank that reads like
    /// a pass.
    #[test]
    fn with_nothing_earmarked_the_run_says_it_was_not_marked() {
        let crew = stub("unmarked");
        let task = job(&crew.db, "Unmarked", "Do it.");
        queue(&crew.db, std::slice::from_ref(&task)).unwrap();
        drain(&crew);

        assert_eq!(crew.asked.lock().unwrap().len(), 1);
        let marked = board(&crew.db).runs[0]
            .marked
            .clone()
            .expect("a line about it");
        assert!(!marked.clean);
        assert!(!marked.sent_back);
        assert!(marked.says.starts_with("not marked:"), "{}", marked.says);
    }

    /// A job that could not even start has changed nothing, so there is nothing to mark --
    /// and asking a reviewer anyway would have it marking the round before it.
    #[test]
    fn work_that_never_ran_is_not_marked() {
        let crew = stub("never-ran");
        let task = job(&crew.db, "Fails", "Do it.");
        *crew.answer.lock().unwrap() = vec![Err("no engine".to_string())];
        *crew.verdicts.lock().unwrap() = vec![Ok(found(&["should never be asked"]))];
        queue(&crew.db, std::slice::from_ref(&task)).unwrap();
        drain(&crew);

        let runs = board(&crew.db).runs;
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].marked, None);
        assert_eq!(
            crew.verdicts.lock().unwrap().len(),
            1,
            "the reviewer was never asked"
        );
    }

    /// Stopping stops both lists. Work sent back for another round is work the operator is
    /// stopping too; it is in a list of its own only because it is taken first.
    #[test]
    fn stopping_clears_the_work_that_was_sent_back() {
        let crew = stub("stop-again");
        let task = job(&crew.db, "Sent back", "Do it.");
        change(&crew.db, |_db, board| {
            board.again.push(Again {
                task: task.clone(),
                round: 2,
                say: "fix this".to_string(),
                since: "refs/aether1/checkpoints/000000000001".to_string(),
            });
            Ok(())
        })
        .unwrap();
        assert_eq!(clear_queue(&crew.db).unwrap(), 1);
        assert!(board(&crew.db).again.is_empty());
        drain(&crew);
        assert!(crew.asked.lock().unwrap().is_empty());
    }

    /// Work sent back is picked up before work that has not started: finishing one job beats
    /// beginning a fifth.
    #[test]
    fn a_second_round_is_taken_before_a_fresh_job() {
        let crew = stub("order");
        let waiting = job(&crew.db, "Fresh", "Start me.");
        let going = job(&crew.db, "Half done", "Finish me.");
        queue(&crew.db, std::slice::from_ref(&waiting)).unwrap();
        change(&crew.db, |_db, board| {
            board.again.push(Again {
                task: going.clone(),
                round: 2,
                say: "fix this".to_string(),
                since: "refs/aether1/checkpoints/000000000001".to_string(),
            });
            Ok(())
        })
        .unwrap();
        drain(&crew);
        let asked = crew.asked.lock().unwrap().clone();
        assert_eq!(asked[0].0, going, "the round in flight goes first");
        assert_eq!(asked[1].0, waiting);
    }

    /// The log is a log. Fifty runs is what the panel can be read in; the journal holds
    /// each task's actions in full.
    #[test]
    fn the_record_does_not_grow_without_end() {
        let crew = stub("trim");
        let task = job(&crew.db, "Again", "Do it.");
        for _ in 0..MAX_RUNS + 5 {
            queue(&crew.db, std::slice::from_ref(&task)).unwrap();
            drain(&crew);
        }
        assert_eq!(board(&crew.db).runs.len(), MAX_RUNS);
    }
}
