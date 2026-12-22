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
}

/// The queue and the log, as stored.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    /// Task ids waiting, in order. Never started on open; see the header.
    #[serde(default)]
    pub queue: Vec<String>,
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
    let mut board = settled(db);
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
    store(db, &board)?;
    Ok(board)
}

/// Takes everything off the queue. Anything already going is left to finish.
///
/// Stopping the engine mid-run is not offered here because it would be a half-truth: the
/// command it started has already changed whatever it changed, and a checkpoint is the thing
/// that undoes that. What this promises is the only thing it can keep -- nothing else will
/// start.
pub fn clear_queue(db: &MemoryDb) -> Result<usize, String> {
    let mut board = settled(db);
    let dropped = board.queue.len();
    board.queue.clear();
    store(db, &board)?;
    Ok(dropped)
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
        let mut board = read(crew, settled);
        if board.queue.is_empty() {
            return done;
        }
        let id = board.queue.remove(0);

        let job =
            read(crew, |db| {
                Some(crate::code_tasks::resolve(db, Some(&id)).and_then(|task| {
                    what_to_do(db, &task).map(|prompt| (task.title.clone(), prompt))
                }))
            });
        let (title, prompt) = match job.unwrap_or_else(|| Err("the board went away".to_string())) {
            Ok(both) => both,
            Err(why) => {
                // Written down rather than dropped: a job that vanished between being queued
                // and its turn is exactly the thing an operator comes back to a quiet panel
                // wondering about.
                board.runs.push(Run {
                    task: id.clone(),
                    title: String::new(),
                    started_at: now(),
                    by: boot().to_string(),
                    ended: Some(Ended::Failed { why }),
                    ended_at: Some(now()),
                    noticed: false,
                });
                trim(&mut board);
                crew.with_db(&mut |db| {
                    let _ = store(db, &board);
                });
                done += 1;
                continue;
            }
        };

        // The start is written before the work begins, and that order is the point: if
        // AETHER1 dies in the middle, what is on disk says this was started and says nothing
        // about how it went, which is exactly what was known.
        let at = board.runs.len();
        board.runs.push(Run {
            task: id.clone(),
            title,
            started_at: now(),
            by: boot().to_string(),
            ended: None,
            ended_at: None,
            noticed: false,
        });
        trim(&mut board);
        let at = at.min(board.runs.len().saturating_sub(1));
        let started = board.runs[at].started_at;
        let saved = read(crew, |db| store(db, &board).is_ok());
        if !saved {
            return done;
        }

        let ended = match crew.work(&id, &prompt) {
            Ok(status) => Ended::Worked { status },
            Err(why) => Ended::Failed { why },
        };

        // Read again rather than reused: the operator may have queued more while this ran.
        let mut board = read(crew, settled);
        if let Some(run) = board
            .runs
            .iter_mut()
            .find(|run| run.task == id && run.started_at == started && run.ended.is_none())
        {
            run.ended = Some(ended);
            run.ended_at = Some(now());
        }
        crew.with_db(&mut |db| {
            let _ = store(db, &board);
        });
        done += 1;
    }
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
            drain(&crew);
            GOING.store(false, std::sync::atomic::Ordering::SeqCst);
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
            runs: vec![
                Run {
                    task: "t1".into(),
                    title: "Yesterday".into(),
                    started_at: 1000,
                    by: "an-older-aether1".into(),
                    ended: None,
                    ended_at: None,
                    noticed: false,
                },
                Run {
                    task: "t2".into(),
                    title: "Going now".into(),
                    started_at: 2000,
                    by: "this-one".into(),
                    ended: None,
                    ended_at: None,
                    noticed: false,
                },
                Run {
                    task: "t3".into(),
                    title: "Finished".into(),
                    started_at: 500,
                    by: "an-older-aether1".into(),
                    ended: Some(Ended::Worked { status: 0 }),
                    ended_at: Some(700),
                    noticed: false,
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
