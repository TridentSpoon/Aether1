//! What a person has to do next to get a model thinking behind the HUD.
//!
//! Aether1 ships with no model. That is the honest default -- it cannot bundle a
//! several-gigabyte download, and it should not quietly reach for a cloud key -- but it
//! leaves a fresh install in "offline standby", answering with canned text out of
//! `Persona::offline_reply`. The HUD looked finished and thought nothing, and the only way
//! out was to already know what Ollama is.
//!
//! This module is the way out. It answers one question -- *where is this machine, and what
//! is the single next thing to do?* -- and it answers it from what is actually on the
//! machine rather than from a wizard's memory of which page it is on. Every field below is
//! derived from a fresh probe, so re-asking after each step is the whole progress
//! mechanism: a stage cannot be skipped past, and cannot be claimed without being true.
//!
//! The presentation lives in the HUD. What lives here is the part worth testing: which
//! stage the machine is in, and which models it has the memory to run.

use serde::{Deserialize, Serialize};

use crate::model_scanner::ScanResult;

/// How far along this machine is. Ordered: each stage is the one before it, solved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    /// Nothing on this machine speaks a model API, and the Ollama command is not installed
    /// either. The next thing to do is install a program.
    NothingInstalled,
    /// The Ollama command exists but nothing answered on its port -- it is installed and not
    /// running. The next thing to do is start it.
    InstalledNotRunning,
    /// A server answered but has no models. The next thing to do is download one.
    RunningNoModel,
    /// A server answered and named at least one model. The next thing to do is select it,
    /// which the HUD can do without any further help from the operator.
    ReadyToSelect,
    /// The settings already name a working provider and model. Nothing to do.
    Configured,
}

impl Stage {
    /// The one-line answer to "where am I?", in the second person, no jargon.
    pub fn headline(self) -> &'static str {
        match self {
            Stage::NothingInstalled => "No AI is installed on this computer yet.",
            Stage::InstalledNotRunning => "Ollama is installed, but it isn't running.",
            Stage::RunningNoModel => "The AI program is running, but has no brain downloaded.",
            Stage::ReadyToSelect => "Everything is ready -- pick a model and start talking.",
            Stage::Configured => "Set up and ready. A model is connected and answering.",
        }
    }

    /// True while there is still something for the operator to do.
    pub fn needs_attention(self) -> bool {
        !matches!(self, Stage::Configured)
    }
}

/// Which family of instructions to show. Decided here rather than in JavaScript so the
/// steps match the machine Aether1 is actually running on, not the machine whose browser
/// happens to be pointed at it.
/// `Deserialize` as well as `Serialize` because a recorded observation carries the OS it was
/// taken on (see doctor.rs): a fault observed on Windows has to be readable on the Linux
/// runner that judges it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    Windows,
    Mac,
    Linux,
}

/// The machine asking, for a record that does not say which machine it came from. Only a
/// hand-written or truncated observation reaches this -- every one AETHER1 records names its
/// own OS -- and guessing at the local one is the reading least likely to mislead.
impl Default for Os {
    fn default() -> Os {
        Os::current()
    }
}

impl Os {
    pub fn current() -> Os {
        if cfg!(target_os = "windows") {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Mac
        } else {
            Os::Linux
        }
    }
}

/// One thing to do, written so it can be followed without knowing what any of it means.
///
/// `command` is text to paste into a terminal and `url` is a page to open. A step carries
/// at most one of them: a step that offers both is a step that has not decided what it is
/// asking for, and that is exactly where a first-timer stalls.
#[derive(Debug, Clone, Serialize)]
pub struct Step {
    /// The imperative, short enough to be a button's worth of instruction.
    pub title: String,
    /// Why, and what should happen. Full sentences.
    pub detail: String,
    /// A command to copy and paste, when that is what the step is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// A page to open, when that is what the step is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl Step {
    pub(crate) fn say(title: &str, detail: &str) -> Step {
        Step {
            title: title.to_string(),
            detail: detail.to_string(),
            command: None,
            url: None,
        }
    }

    pub(crate) fn run(title: &str, detail: &str, command: &str) -> Step {
        Step {
            command: Some(command.to_string()),
            ..Step::say(title, detail)
        }
    }

    pub(crate) fn open(title: &str, detail: &str, url: &str) -> Step {
        Step {
            url: Some(url.to_string()),
            ..Step::say(title, detail)
        }
    }
}

/// Where a row in the model list came from.
///
/// The hub used to answer this with a tab: Discover, On device, Hugging Face. Three tabs
/// meant three lists, and a list per source is the one arrangement that cannot answer the
/// question somebody actually opens the hub with -- *what should I run on this machine* --
/// because the answer may be in any of the three and nothing ranks them against each other.
///
/// So the tabs become one list, and the provenance each tab used to carry by position moves
/// here, onto the row, where a badge can show it. It is a fact about a model, not a place to
/// look for one.
///
/// Deliberately about **where the entry came from**, not about what will fetch it. Most of
/// the vetted catalogue pulls through Ollama, and that does not make those rows `Ollama`
/// ones: they are here because AETHER1 vouches for them, which is a different and stronger
/// claim than "the registry has it". `Ollama` is for what a live look at the registry turns
/// up *beyond* the vetted list -- which is the whole reason the badge is worth showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// On AETHER1's own shipped list: a model somebody here has run and written a blurb for.
    Aether1,
    /// From Ollama -- its library, or already pulled into the local server.
    Ollama,
    /// From an LM Studio server. Only ever reached by looking at what is installed: there is
    /// no catalogue to browse behind it, which is why it is not a source you can discover
    /// from.
    LmStudio,
    /// A Hugging Face repository, pulled with `hf.co/<repo>:<QUANT>`.
    HuggingFace,
}

impl Source {
    /// Which source an already-installed model should be badged with, from the key of the
    /// server holding it.
    ///
    /// The installed list arrives as bare names -- the server reports nothing else -- so the
    /// provenance of those rows is a property of the *server*, and this is the one place
    /// that knows it. Deciding it in the panel instead would mean the browser matching
    /// provider strings, which is how `lmstudio` ends up wearing an Ollama badge.
    ///
    /// Anything unrecognised is `Ollama`, because that is what `can_install_from_here` and
    /// the whole pull path already assume about a local server, and an unfamiliar key is far
    /// more likely to be an Ollama-compatible endpoint than a fourth kind of thing.
    pub fn of_local_provider(provider_key: &str) -> Source {
        match provider_key {
            "lmstudio" => Source::LmStudio,
            _ => Source::Ollama,
        }
    }
}

/// A model this machine has the memory to run, with what it is good for in plain words.
#[derive(Debug, Clone, Serialize)]
pub struct ModelChoice {
    /// What to pass to `ollama pull`, and what goes in the model box.
    pub name: String,
    /// The name a person would recognise.
    pub label: String,
    /// One sentence: what it is like to talk to.
    pub blurb: String,
    /// Roughly how much disk the download takes, for the "will this finish today?" question.
    pub download: String,
    /// Free RAM this wants, in gigabytes. Also what the hub prints as the memory figure
    /// on a model's detail panel, which is why it is on the wire rather than skipped: the
    /// list used to only need it to decide `fits`, and a browser that shows the figure
    /// cannot re-derive it from "about 4.7 GB" (a download size is not a memory need).
    pub needs_gb: f64,
    /// Whether this machine has the memory to run it comfortably.
    ///
    /// The list is long enough now that showing every entry at once is its own kind of
    /// unhelpful, so the HUD folds the ones that do not fit away behind a "show the
    /// bigger ones" line. They are still offered -- someone who knows their hardware
    /// better than a heuristic does gets to pick past it -- just not shouted.
    pub fits: bool,
    /// Video memory this wants for the whole model to sit on the card, in gigabytes.
    pub needs_vram_gb: f64,
    /// Whether a dedicated graphics card on this machine has room for the whole thing.
    ///
    /// Separate from `fits`, and deliberately not part of what gets recommended: a model
    /// over the card's line still runs -- the layers that do not fit are worked out by the
    /// processor -- it is just slower. The recommendation stays a memory decision; this is
    /// the extra fact the hub shows beside it, the same one the coding list already showed.
    ///
    /// Unlike the coding catalogue, the figures here are each model's own and do not climb
    /// monotonically down the list: nothing picks by them, so an entry that is smaller than
    /// the one above it says so rather than being rounded up to keep an ordering nothing
    /// reads.
    pub fits_on_gpu: bool,
    /// The one pre-selected for this machine.
    pub recommended: bool,
    /// Whether this model can call a tool at all -- see `Entry::tools`.
    ///
    /// On the wire because it is the single most consequential thing about a choice here
    /// and the one a person cannot see from the name. A model without it is a companion
    /// that cannot search the web, read a file or look at the machine, however good its
    /// answers are when it is only talking.
    pub tools: bool,
    /// Where this row came from, for the badge beside its name. See `Source`.
    ///
    /// Always `Aether1` for anything built from `CATALOGUE`, and not a parameter: a row
    /// that came off the shipped list is on the shipped list, and letting a caller say
    /// otherwise would only let the badge lie.
    pub source: Source,
}

/// Every model the guided install offers, grouped by the memory a machine needs for it
/// and, inside each group, ending with the one worth recommending there.
///
/// Two rules hold this list together and `catalogue_is_ordered_by_memory` enforces the
/// first of them:
///
/// 1. `needs_gb` never decreases down the list, because `models_for` picks the *last*
///    entry that fits.
/// 2. So the last entry of each memory group is the recommendation for that class of
///    machine. Ordering inside a group is a decision, not a formatting choice.
///
/// The RAM figures are deliberately generous. A model that technically loads in its
/// theoretical minimum and then swaps for forty seconds per sentence is, to the person
/// who followed this wizard, a broken program -- and they will blame Aether1, correctly.
/// Better to recommend something small that answers immediately.
/// One entry. A struct rather than the tuple this used to be: the sixth and seventh fields
/// were already hard to read at the call site, and `tools` is the one field a wrong value
/// in actively misleads somebody choosing a model.
struct Entry {
    /// What to pass to `ollama pull`, and what goes in the model box.
    name: &'static str,
    label: &'static str,
    blurb: &'static str,
    download: &'static str,
    needs_gb: f64,
    needs_vram_gb: f64,
    /// Whether this model ships a template that can emit a tool call.
    ///
    /// This is the field that decides whether AETHER1 can search the web for somebody, and
    /// it is not a matter of degree: a model without a tool template cannot produce a call
    /// at all, and attaching schemas to the request or explaining the protocol in the
    /// system prompt does not change that. `gemma3`, `gemma2` and the `deepseek-r1`
    /// distills are the ones most likely to be picked by accident -- they are good models
    /// and several of them were recommended here, and every one of them left the companion
    /// unable to look anything up.
    ///
    /// It is only ever used to choose what to *recommend* and what to warn about. What a
    /// turn actually does is decided by asking the server at the time
    /// (`providers::ollama_facts`), so a stale value here cannot make a working model fail
    /// or a broken one be trusted -- it can only put the wrong name at the top of a list.
    tools: bool,
}

const fn entry(
    name: &'static str,
    label: &'static str,
    blurb: &'static str,
    download: &'static str,
    needs_gb: f64,
    needs_vram_gb: f64,
    tools: bool,
) -> Entry {
    Entry {
        name,
        label,
        blurb,
        download,
        needs_gb,
        needs_vram_gb,
        tools,
    }
}

const CATALOGUE: &[Entry] = &[
    // Runs on almost anything, including an old laptop or a mini PC.
    entry(
        "qwen2.5:0.5b",
        "Qwen 2.5 (tiny)",
        "The smallest thing here that still holds a conversation, and it can still use tools. For machines with very little memory.",
        "about 400 MB",
        2.0,
        1.0,
        true,
    ),
    entry(
        "gemma3:1b",
        "Gemma 3 (tiny)",
        "Google's small one. Writes more naturally than its size suggests, but it cannot use tools, so it cannot look anything up.",
        "about 815 MB",
        2.0,
        1.5,
        false,
    ),
    entry(
        "deepseek-r1:1.5b",
        "DeepSeek R1 (small)",
        "Thinks a problem through before answering, so it is slower but better at puzzles and maths. Cannot use tools.",
        "about 1.1 GB",
        2.0,
        1.8,
        false,
    ),
    entry(
        "llama3.2:1b",
        "Llama 3.2 (small)",
        "Quick and light. Good for chatting and simple questions; it will get hard facts wrong sometimes.",
        "about 1.3 GB",
        2.0,
        1.8,
        true,
    ),
    entry(
        "qwen2.5:1.5b",
        "Qwen 2.5 (small)",
        "Fast, and noticeably better at following instructions than most models this size.",
        "about 1 GB",
        2.0,
        1.8,
        true,
    ),
    // The ordinary 8 GB desktop or laptop.
    entry(
        "gemma2:2b",
        "Gemma 2 (medium)",
        "A step up in writing quality for a small step up in size. Cannot use tools.",
        "about 1.6 GB",
        5.0,
        2.5,
        false,
    ),
    entry(
        "gemma3:4b",
        "Gemma 3 (medium)",
        "The best writing of the medium models, and a little slower for it. Cannot use tools.",
        "about 3.3 GB",
        5.0,
        4.5,
        false,
    ),
    entry(
        "phi4-mini",
        "Phi 4 (mini)",
        "Microsoft's small one. Strong at reasoning and maths for its size, and it can call tools.",
        "about 2.5 GB",
        5.0,
        3.5,
        true,
    ),
    entry(
        "qwen2.5:3b",
        "Qwen 2.5 (medium)",
        "Careful with instructions and good at code for something this small.",
        "about 1.9 GB",
        5.0,
        3.0,
        true,
    ),
    entry(
        "llama3.2:3b",
        "Llama 3.2 (medium)",
        "Handles longer conversations and keeps track of what was said.",
        "about 2 GB",
        5.0,
        3.0,
        true,
    ),
    entry(
        "qwen3:4b",
        "Qwen 3 (medium)",
        "The newest of the small ones, and the most reliable at this size at actually calling a tool rather than talking about calling one. The best all-rounder for an ordinary laptop.",
        "about 2.6 GB",
        5.0,
        3.5,
        true,
    ),
    // A 16 GB machine.
    entry(
        "deepseek-r1:8b",
        "DeepSeek R1 (large)",
        "Works through its reasoning before answering. Slow, and hard to beat on tricky questions -- but it cannot use tools, so it cannot look anything up.",
        "about 5.2 GB",
        10.0,
        6.5,
        false,
    ),
    entry(
        "mistral",
        "Mistral (large)",
        "Clearly better answers than the medium models, and slower. Can call tools.",
        "about 4.1 GB",
        10.0,
        5.5,
        true,
    ),
    entry(
        "llama3.1:8b",
        "Llama 3.1 (large)",
        "The most widely used model on this list and a dependable all-rounder, though it is noticeably less willing to call a tool than the Qwen 3 of the same size.",
        "about 4.9 GB",
        10.0,
        6.5,
        true,
    ),
    entry(
        "qwen2.5:7b",
        "Qwen 2.5 (large)",
        "Very good at code and at doing exactly what it was asked.",
        "about 4.7 GB",
        10.0,
        6.0,
        true,
    ),
    entry(
        "lfm2.5:8b",
        "LFM2.5 8B (mixture of experts)",
        "Eight billion parameters but only one and a half billion active per token, so it \
         answers several times faster than its size suggests and leaves most of a 16 GB card \
         free for something else. Good with tools, though it needs telling twice as often as \
         Qwen to answer in a particular format. Liquid AI's own licence, not an open-source \
         one: free to use commercially below ten million a year in revenue.",
        "about 5.2 GB",
        10.0,
        6.0,
        true,
    ),
    entry(
        "qwen3:8b",
        "Qwen 3 (large)",
        "Reliable at using tools and at holding a conversation, which is what makes the difference between a companion that can look something up and one that explains why it cannot. The best pick for an ordinary gaming PC.",
        "about 5.2 GB",
        10.0,
        6.5,
        true,
    ),
    // A 32 GB workstation.
    entry(
        "gemma3:12b",
        "Gemma 3 (very large)",
        "Writes about as well as anything you can run at home. Needs a serious machine, and cannot use tools.",
        "about 8.1 GB",
        20.0,
        10.0,
        false,
    ),
    entry(
        "deepseek-r1:14b",
        "DeepSeek R1 (very large)",
        "The reasoning one, at a size where the reasoning really shows. Takes its time, and cannot use tools.",
        "about 9 GB",
        20.0,
        11.0,
        false,
    ),
    entry(
        "qwen2.5:14b",
        "Qwen 2.5 (very large)",
        "Excellent all-round answers, and solid with tools.",
        "about 9 GB",
        20.0,
        11.0,
        true,
    ),
    entry(
        "qwen3:14b",
        "Qwen 3 (very large)",
        "The best all-round answers you can get without a workstation-class machine, and the most dependable tool user on this list. Fits on a 16 GB graphics card.",
        "about 9.3 GB",
        20.0,
        11.0,
        true,
    ),
    entry(
        "qwen3:30b-a3b",
        "Qwen 3 30B (mixture of experts)",
        "Thirty billion parameters but only three billion active per token, so it answers about as fast as an 8B while thinking like something much larger. Good with tools.",
        "about 19 GB",
        36.0,
        20.0,
        true,
    ),
    entry(
        "qwen2.5:32b-instruct-q4_K_M",
        "Qwen 2.5 32B (Q4_K_M)",
        "A quantised 32 billion parameter chat model for high-memory computers. Check the memory estimate before downloading.",
        "about 20 GB",
        36.0,
        22.0,
        true,
    ),
    // 64 GB and up, or a machine with a lot of video memory.
    entry(
        "mixtral:8x7b",
        "Mixtral (huge)",
        "Splits the work between several smaller experts, so it answers faster than its size suggests. Its Ollama template cannot emit a tool call.",
        "about 26 GB",
        48.0,
        30.0,
        false,
    ),
    entry(
        "llama3.3:70b",
        "Llama 3.3 (huge)",
        "As close to a commercial cloud assistant as a home machine gets. Only for very large amounts of memory.",
        "about 43 GB",
        48.0,
        44.0,
        true,
    ),
];

/// The models worth offering on a machine with `ram_total_gb` of memory.
///
/// The whole list is always returned -- hiding the big one from someone who knows their
/// machine better than a heuristic does is worse than letting them pick it -- but only
/// models that comfortably fit are marked `recommended`, and the best fitting one is the
/// single pre-selection.
pub fn models_for(ram_total_gb: f64, vram_gb: Option<f64>) -> Vec<ModelChoice> {
    // The OS, the browser and the HUD are already resident, and the figure is total rather
    // than free. Seventy percent is what is realistically spendable on a model -- and the
    // thresholds it is measured against are themselves generous, so this is not the only
    // margin protecting a machine from being promised something that swaps.
    let usable = ram_total_gb * 0.7;
    // The same tenth `code_setup::models_for` holds back, for the same reason: a card is not
    // also running the desktop and the webview, but it is holding the compositor's
    // framebuffers and the HUD's own three.js scene.
    let usable_vram = vram_gb.map(|gb| gb * 0.9);

    /* What the machine can spend in total, which is what `fits` is actually asking about.
    It used to be measured against system memory alone, so a 16GB card counted for nothing:
    on a 16GB/16GB desktop every entry over 11.2GB was marked as not fitting while the card
    sat there holding 14.4GB of it. A server given a model too big for the card keeps what
    fits there and runs the rest from RAM, so the two pools add up -- the same correction
    `fit::plan` makes, and made here too because this list is the one the panel ranks by. */
    let capacity = usable + usable_vram.unwrap_or(0.0);

    let mut choices: Vec<ModelChoice> = CATALOGUE
        .iter()
        .map(|entry| ModelChoice {
            name: entry.name.to_string(),
            label: entry.label.to_string(),
            blurb: entry.blurb.to_string(),
            download: entry.download.to_string(),
            needs_gb: entry.needs_gb,
            fits: entry.needs_gb <= capacity,
            needs_vram_gb: entry.needs_vram_gb,
            fits_on_gpu: usable_vram.is_some_and(|room| entry.needs_vram_gb <= room),
            recommended: false,
            tools: entry.tools,
            source: Source::Aether1,
        })
        .collect();

    /* The largest that fits *and can call a tool*, or the smallest that can if nothing
    fits -- a machine below the floor still gets a recommendation, because "your computer
    is unsuitable" is not a next step and the smallest model is genuinely worth a try.

    The tool condition is the correction. This used to pick the largest that fit, full
    stop, and the list is ordered so that the last entry of a memory group is the one
    recommended for that class of machine -- which meant a group ending in a Gemma or a
    DeepSeek distill recommended a model physically unable to search the web. Somebody
    then followed the wizard, took its recommendation, asked their companion to look
    something up and was told it could not. Everything about that was working as built.

    Models that cannot are still listed, with blurbs that say so: they are good at what
    they are good at, and somebody who only wants to talk should be able to pick one. */
    let can_use_tools = |choice: &ModelChoice| choice.tools;
    let best = choices
        .iter()
        .rposition(|choice| choice.needs_gb <= usable && can_use_tools(choice))
        .or_else(|| choices.iter().position(can_use_tools))
        .unwrap_or(0);
    choices[best].recommended = true;
    choices
}

/// Everything the HUD needs to draw the setup wizard, from one probe.
#[derive(Debug, Clone, Serialize)]
pub struct Advice {
    pub stage: Stage,
    pub headline: String,
    pub os: Os,
    /// What to do now. Empty once there is nothing to do.
    pub steps: Vec<Step>,
    /// Models to offer, once there is somewhere to put one.
    pub models: Vec<ModelChoice>,
    /// The endpoint a found server is answering on, so the HUD can fill the field in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// The provider key that drives that server.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Models that server already has.
    pub installed_models: Vec<String>,
    /// The source to badge those with -- which server is holding them. See
    /// `Source::of_local_provider`. `Ollama` when no server answered, where the list is
    /// empty and the badge is moot.
    pub installed_source: Source,
    /// True when a cloud key was found in the environment -- an alternative route, offered
    /// but never taken automatically.
    pub cloud_key_found: bool,
    /// Whether `ollama pull` can be driven from inside the app on this machine. Without the
    /// command there is nothing to drive and the HUD must not show a button that cannot work.
    pub can_install_from_here: bool,
    /// Whether anything is still owed from the operator. Sent rather than left for the HUD
    /// to work out from the stage name, so "is there something to do?" has one answer and
    /// one place that decides it.
    pub needs_attention: bool,
}

/// Reads the machine and says what to do next.
///
/// `configured` is whether the settings already name a non-offline provider *and* a model;
/// it is passed in rather than read here so this stays a pure function of the scan and the
/// two facts, which is what makes the table of cases below testable.
pub fn advise(
    scan: &ScanResult,
    ram_total_gb: f64,
    gpus: &[crate::gpu::Gpu],
    configured: bool,
) -> Advice {
    let os = Os::current();

    // Any server that answered, preferring one that actually has models: a running server
    // with an empty model list is a worse thing to point the HUD at than one with a model,
    // even though both are "up".
    let running = scan
        .local_servers
        .iter()
        .find(|server| !server.models.is_empty())
        .or_else(|| scan.local_servers.first());

    let installed_models: Vec<String> = running.map(|s| s.models.clone()).unwrap_or_default();
    let endpoint = running.map(|s| s.endpoint.clone());
    let provider = running.map(|s| s.provider_key.to_string());

    let stage = if configured && scan.has_local_provider {
        Stage::Configured
    } else if running.is_some() && !installed_models.is_empty() {
        Stage::ReadyToSelect
    } else if running.is_some() {
        Stage::RunningNoModel
    } else if scan.ollama.cli_installed {
        Stage::InstalledNotRunning
    } else {
        Stage::NothingInstalled
    };

    let steps = match stage {
        Stage::NothingInstalled => install_steps(os),
        Stage::InstalledNotRunning => start_steps(os),
        Stage::RunningNoModel => vec![Step::say(
            "Download a brain",
            "Pick one from the list below and press Download. It is a big file, so this takes \
             a few minutes -- you can watch it count up. Nothing is sent anywhere; the model \
             lands on this computer and stays there.",
        )],
        Stage::ReadyToSelect => vec![Step::say(
            "Choose which one answers",
            "Pick a model below and press Finish. You can change it later in Settings, under \
             The Brain.",
        )],
        Stage::Configured => Vec::new(),
    };

    Advice {
        stage,
        needs_attention: stage.needs_attention(),
        headline: stage.headline().to_string(),
        os,
        steps,
        models: models_for(
            ram_total_gb,
            crate::gpu::dedicated(gpus).and_then(|gpu| gpu.vram_gb),
        ),
        endpoint,
        installed_source: Source::of_local_provider(provider.as_deref().unwrap_or("")),
        provider,
        installed_models,
        cloud_key_found: scan.has_cloud_key,
        // Ollama's own port is the one `ollama pull` fills, so the in-app download is only
        // offered when that is the server in play. An OpenAI-compatible server on some other
        // port loads its models its own way and this button would lie.
        can_install_from_here: scan.ollama.cli_installed,
    }
}

/// How to install Ollama, per OS.
///
/// Ollama and not something else because it is the only one of these that installs a
/// *service* -- it comes up with the machine and answers on a known port, with no window to
/// leave open and no "start server" button to find again next week. Everything else here
/// is an app you must remember to run.
fn install_steps(os: Os) -> Vec<Step> {
    match os {
        Os::Windows => vec![
            Step::open(
                "Download Ollama",
                "This opens the Ollama website in your browser. Click the big Download button, \
                 then choose Windows. You will get a file called OllamaSetup.exe.",
                "https://ollama.com/download/windows",
            ),
            Step::say(
                "Run the file you downloaded",
                "Double-click OllamaSetup.exe and click through it. There is nothing to choose. \
                 When it finishes, Ollama is running in the background -- you will not see a \
                 window, and that is correct.",
            ),
            Step::say(
                "Come back here and press Check again",
                "Aether1 looks for it on this computer. Once it finds it, this page moves on to \
                 picking a brain by itself.",
            ),
        ],
        Os::Mac => vec![
            Step::open(
                "Download Ollama",
                "This opens the Ollama website. Click Download, then macOS. You will get a file \
                 called Ollama.dmg.",
                "https://ollama.com/download/mac",
            ),
            Step::say(
                "Open it and drag Ollama into Applications",
                "Double-click Ollama.dmg, drag the Ollama icon onto the Applications folder next \
                 to it, then open Ollama from Applications once. macOS will ask whether you are \
                 sure -- say yes. After that it starts on its own every time.",
            ),
            Step::say(
                "Come back here and press Check again",
                "Aether1 looks for it on this computer and moves on by itself once it answers.",
            ),
        ],
        Os::Linux => vec![
            Step::run(
                "Paste this into a terminal",
                "Open a terminal and paste this line, then press Enter. It downloads Ollama and \
                 sets it up to start with the computer. It will ask for your password, because \
                 installing a program does.",
                "curl -fsSL https://ollama.com/install.sh | sh",
            ),
            Step::run(
                "Start it",
                "On most systems the line above already started it. If Aether1 still cannot find \
                 it, paste this one too.",
                "systemctl --user start ollama || sudo systemctl start ollama",
            ),
            Step::say(
                "Come back here and press Check again",
                "Aether1 looks for it on this computer and moves on by itself once it answers.",
            ),
        ],
    }
}

/// Ollama is installed and nothing answered -- how to start it.
fn start_steps(os: Os) -> Vec<Step> {
    match os {
        Os::Windows => vec![Step::say(
            "Start Ollama",
            "Press the Start button, type Ollama, and open it. No window appears -- it runs in \
             the background, which is what it is supposed to do. Then press Check again here.",
        )],
        Os::Mac => vec![Step::say(
            "Start Ollama",
            "Open your Applications folder and double-click Ollama. No window appears; look for \
             its icon in the menu bar at the top of the screen. Then press Check again here.",
        )],
        Os::Linux => vec![
            Step::run(
                "Start the Ollama service",
                "Paste this into a terminal. The second half runs if the first does not apply to \
                 your system, so it is safe to paste the whole line either way.",
                "systemctl --user start ollama || sudo systemctl start ollama",
            ),
            Step::run(
                "Or run it in a terminal window",
                "If your system does not use systemd, this works instead -- but the window has to \
                 stay open for as long as you want Aether1 to think.",
                "ollama serve",
            ),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_scanner::{
        CloudKeys, LmStudioStatus, LocalApi, LocalServer, OllamaStatus, ScanResult,
    };

    /// A scan with nothing on the machine, which each test then bends into its own case.
    fn empty_scan() -> ScanResult {
        ScanResult {
            cloud_keys: CloudKeys {
                detected_env_keys: Vec::new(),
                detected_key: String::new(),
                detected_provider: String::new(),
            },
            ollama: OllamaStatus {
                available: false,
                cli_installed: false,
                endpoint: "http://localhost:11434".to_string(),
                models: Vec::new(),
                recommended_model: "llama3.2:1b".to_string(),
            },
            lmstudio: LmStudioStatus {
                available: false,
                endpoint: "http://localhost:1234/v1".to_string(),
                models: Vec::new(),
                recommended_model: "local-model".to_string(),
            },
            local_servers: Vec::new(),
            has_local_provider: false,
            has_cloud_key: false,
        }
    }

    fn server(port: u16, models: &[&str]) -> LocalServer {
        LocalServer {
            endpoint: format!("http://localhost:{port}"),
            port,
            api: LocalApi::Native,
            provider_key: LocalApi::Native.provider_key(),
            models: models.iter().map(|m| m.to_string()).collect(),
            label: format!("Local server on port {port}"),
        }
    }

    #[test]
    fn a_bare_machine_is_told_to_install_something() {
        let advice = advise(&empty_scan(), 16.0, &[], false);
        assert_eq!(advice.stage, Stage::NothingInstalled);
        assert!(!advice.steps.is_empty());
        assert!(!advice.can_install_from_here);
    }

    /// The distinction the old scanner could not draw, and the one that matters most: having
    /// the program and having it running are different problems with different fixes.
    #[test]
    fn an_installed_but_silent_ollama_is_told_to_start_it() {
        let mut scan = empty_scan();
        scan.ollama.cli_installed = true;
        let advice = advise(&scan, 16.0, &[], false);
        assert_eq!(advice.stage, Stage::InstalledNotRunning);
        assert!(advice.can_install_from_here);
    }

    #[test]
    fn a_running_server_with_no_models_is_told_to_download_one() {
        let mut scan = empty_scan();
        scan.ollama.cli_installed = true;
        scan.local_servers = vec![server(11434, &[])];
        scan.has_local_provider = true;
        let advice = advise(&scan, 16.0, &[], false);
        assert_eq!(advice.stage, Stage::RunningNoModel);
        assert_eq!(advice.endpoint.as_deref(), Some("http://localhost:11434"));
        assert_eq!(advice.provider.as_deref(), Some("ollama"));
    }

    #[test]
    fn a_server_with_a_model_is_ready_to_select() {
        let mut scan = empty_scan();
        scan.local_servers = vec![server(11434, &["llama3.2:1b"])];
        scan.has_local_provider = true;
        let advice = advise(&scan, 16.0, &[], false);
        assert_eq!(advice.stage, Stage::ReadyToSelect);
        assert_eq!(advice.installed_models, vec!["llama3.2:1b"]);
    }

    /// Settings alone are not enough to claim "configured": a saved provider pointing at a
    /// server that is no longer up is exactly the state the wizard exists to catch.
    #[test]
    fn settings_alone_do_not_make_a_machine_configured() {
        let advice = advise(&empty_scan(), 16.0, &[], true);
        assert_eq!(advice.stage, Stage::NothingInstalled);

        let mut scan = empty_scan();
        scan.local_servers = vec![server(11434, &["llama3.2:1b"])];
        scan.has_local_provider = true;
        assert_eq!(advise(&scan, 16.0, &[], true).stage, Stage::Configured);
    }

    /// A server with models is preferred over one without, so the HUD fills its fields in
    /// from the machine that can actually answer.
    #[test]
    fn a_server_with_models_wins_over_an_empty_one() {
        let mut scan = empty_scan();
        scan.local_servers = vec![server(8080, &[]), server(11434, &["qwen2.5:1.5b"])];
        scan.has_local_provider = true;
        let advice = advise(&scan, 16.0, &[], false);
        assert_eq!(advice.endpoint.as_deref(), Some("http://localhost:11434"));
    }

    #[test]
    fn every_stage_but_the_last_has_something_to_do() {
        for stage in [
            Stage::NothingInstalled,
            Stage::InstalledNotRunning,
            Stage::RunningNoModel,
            Stage::ReadyToSelect,
        ] {
            assert!(stage.needs_attention(), "{stage:?} should need attention");
        }
        assert!(!Stage::Configured.needs_attention());
    }

    /// 8 GB is the ordinary desktop, so it is the case worth pinning: it should land on a
    /// 3B model, not be talked down to a 1B one.
    #[test]
    fn an_ordinary_machine_is_recommended_a_middling_model() {
        let models = models_for(8.0, None);
        let pick = models.iter().find(|m| m.recommended).unwrap();
        assert_eq!(pick.name, "qwen3:4b");
    }

    #[test]
    fn a_small_machine_is_recommended_a_small_model() {
        let models = models_for(4.0, None);
        let pick = models.iter().find(|m| m.recommended).unwrap();
        assert_eq!(pick.name, "qwen2.5:1.5b");
    }

    #[test]
    fn a_big_machine_is_recommended_a_big_model() {
        let models = models_for(64.0, None);
        let pick = models.iter().find(|m| m.recommended).unwrap();
        assert_eq!(pick.name, "qwen2.5:32b-instruct-q4_K_M");
    }

    /// 16 GB is the ordinary gaming PC, and the class of machine most likely to be running
    /// a HUD with a 3D avatar in it. It should land on an 8B model -- and specifically on
    /// the 8B most willing to actually call a tool, which is not the one that used to be
    /// recommended here.
    #[test]
    fn a_gaming_pc_is_recommended_a_large_model() {
        let models = models_for(16.0, None);
        let pick = models.iter().find(|m| m.recommended).unwrap();
        assert_eq!(pick.name, "qwen3:8b");
        assert!(pick.tools);
    }

    /// A machine below every threshold still gets one pick. "Nothing here will run" is not a
    /// next step, and the smallest model on the list is worth trying anyway.
    #[test]
    fn a_tiny_machine_still_gets_one_recommendation() {
        let models = models_for(1.0, None);
        let picked: Vec<_> = models.iter().filter(|m| m.recommended).collect();
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].name, "qwen2.5:0.5b");
    }

    /// `models_for` picks the *last* entry that fits, which is only the largest fitting one
    /// while the list stays sorted by memory. Adding a model in the wrong place would
    /// silently recommend it to machines that cannot run it, so the order is a test.
    #[test]
    fn catalogue_is_ordered_by_memory() {
        let mut previous = 0.0;
        for Entry { name, needs_gb, .. } in CATALOGUE {
            assert!(
                *needs_gb >= previous,
                "{name} needs {needs_gb} GB, less than the entry above it ({previous} GB) -- \
                 the catalogue must not go backwards",
            );
            previous = *needs_gb;
        }
    }

    /// Every model is offered, but the HUD folds away the ones this machine cannot run, so
    /// `fits` has to be honest about which is which.
    #[test]
    fn only_models_the_machine_can_run_are_marked_as_fitting() {
        let models = models_for(8.0, None);
        assert!(models.iter().any(|m| m.fits), "8 GB fits something");
        assert!(
            models.iter().any(|m| !m.fits),
            "8 GB does not fit the big ones"
        );
        // The recommendation is always one of the ones that fit.
        let pick = models.iter().find(|m| m.recommended).unwrap();
        assert!(pick.fits);
        // And nothing below the pick is marked as not fitting: fits is a prefix of the list.
        let last_fitting = models.iter().rposition(|m| m.fits).unwrap();
        assert!(models[..=last_fitting].iter().all(|m| m.fits));
    }

    /// The blurb and the download size are the only things a first-timer reads, and a model
    /// with a name but no explanation is a dead end in the one place that cannot afford one.
    #[test]
    fn every_model_explains_itself() {
        for Entry {
            name,
            label,
            blurb,
            download,
            ..
        } in CATALOGUE
        {
            assert!(!label.is_empty(), "{name} has no label");
            assert!(blurb.len() > 30, "{name} has no real blurb");
            assert!(
                download.contains("GB") || download.contains("MB"),
                "{name} has no size"
            );
        }
    }

    /// The video-memory figure is what a model needs to sit entirely on the card, and the
    /// weights are a subset of what the whole thing needs in memory -- so an entry claiming
    /// to want more video memory than memory is a typo, and a silent one: it would simply
    /// never light the "fits on the graphics card" line on a machine where it should.
    ///
    /// Unlike the coding catalogue there is deliberately no ordering rule here. Nothing
    /// picks by this column, so each entry states its own need.
    /// Where a row says it came from, which is what the badge beside its name draws.
    ///
    /// Every catalogue row is `Aether1` and not a parameter: these are the models somebody
    /// here has run and written a blurb for, which is a stronger claim than "the registry
    /// has it". Most of them pull through Ollama, and that does not make them Ollama rows.
    #[test]
    fn a_catalogue_row_is_badged_as_aether1s_own() {
        let choices = models_for(32.0, Some(16.0));
        assert!(!choices.is_empty());
        assert!(
            choices
                .iter()
                .all(|choice| choice.source == Source::Aether1),
            "the shipped list is AETHER1's own, whatever fetches it"
        );
    }

    /// An installed model arrives as a bare name, so its provenance is the server's.
    #[test]
    fn an_installed_model_is_badged_with_the_server_holding_it() {
        assert_eq!(Source::of_local_provider("ollama"), Source::Ollama);
        assert_eq!(Source::of_local_provider("lmstudio"), Source::LmStudio);
        assert_eq!(
            Source::of_local_provider(""),
            Source::Ollama,
            "no server answered: the list is empty and the badge is moot"
        );
        assert_eq!(
            Source::of_local_provider("something-else"),
            Source::Ollama,
            "an unfamiliar key is far likelier to be an Ollama-compatible endpoint than a \
             fourth kind of thing, and the whole pull path already assumes so"
        );
    }

    /// The badge is on the wire under a name the panel reads, in snake case like the rest.
    #[test]
    fn the_source_serialises_as_the_panel_spells_it() {
        let json = |source| serde_json::to_string(&source).unwrap();
        assert_eq!(json(Source::Aether1), "\"aether1\"");
        assert_eq!(json(Source::Ollama), "\"ollama\"");
        assert_eq!(json(Source::LmStudio), "\"lm_studio\"");
        assert_eq!(json(Source::HuggingFace), "\"hugging_face\"");
    }

    #[test]
    fn no_model_wants_more_video_memory_than_memory() {
        for Entry {
            name,
            needs_gb,
            needs_vram_gb,
            ..
        } in CATALOGUE
        {
            assert!(
                needs_vram_gb < needs_gb,
                "{name} wants {needs_vram_gb} GB of video memory but only {needs_gb} GB of \
                 memory -- the weights cannot be bigger than the whole model",
            );
        }
    }

    /// A machine with no card and a machine with a card too small are different facts, and
    /// the hub prints a different line for each. Collapsing them would tell someone with a
    /// 16 GB card that nothing fits on it.
    #[test]
    fn the_graphics_card_answer_is_separate_from_the_memory_one() {
        // No card: nothing claims to fit on one, whatever the memory.
        assert!(models_for(64.0, None).iter().all(|m| !m.fits_on_gpu));
        // A big card on a small machine: the card answer says yes where memory says no.
        let models = models_for(4.0, Some(16.0));
        assert!(
            models.iter().any(|m| m.fits_on_gpu && !m.fits),
            "a 16 GB card holds models a 4 GB machine has no memory for",
        );
        // A card too small for anything does not pretend otherwise.
        assert!(models_for(64.0, Some(0.5)).iter().all(|m| !m.fits_on_gpu));
    }

    /// The card is memory too, and this list is the one the panel ranks by.
    ///
    /// `fits` was measured against system memory alone, so a 16 GB card counted for nothing
    /// in the only column an operator reads. On a 16/16 machine that marked every entry over
    /// 11.2 GB as not fitting while the card sat there holding 14.4 GB of it -- and the model
    /// hub ranks by exactly this field, so the mistake was visible rather than internal.
    #[test]
    fn the_catalogue_counts_the_card_as_memory_the_machine_has() {
        let ram_only = models_for(16.0, None);
        let with_card = models_for(16.0, Some(16.0));

        assert!(
            with_card.iter().filter(|m| m.fits).count()
                > ram_only.iter().filter(|m| m.fits).count(),
            "the same 16 GB of RAM plus a 16 GB card fits strictly more than the RAM alone",
        );
        // And it is the entries between the two figures that moved, not everything: a model
        // past 25.6 GB is still past this machine.
        for choice in &with_card {
            if choice.needs_gb > 16.0 * 0.7 + 16.0 * 0.9 {
                assert!(
                    !choice.fits,
                    "{} wants {} GB, which is past both pools together",
                    choice.name, choice.needs_gb
                );
            }
        }
    }

    /// Two entries with the same ollama name would draw two radio buttons that do the same
    /// thing, and one of them would be wrong.
    #[test]
    fn no_model_is_listed_twice() {
        let mut names: Vec<&str> = CATALOGUE.iter().map(|entry| entry.name).collect();
        names.sort_unstable();
        let before = names.len();
        names.dedup();
        assert_eq!(before, names.len(), "a model is listed twice");
    }

    /// The recommendation must be a model that can actually use a tool.
    ///
    /// This is the bug the `tools` column exists for. The pick is the last entry that fits,
    /// and the last entry of a memory group used to be whichever one read best -- so an
    /// 8 GB machine was recommended a Gemma and a 32 GB one a Gemma 3 12B, both of which
    /// are unable to emit a tool call, which means unable to search the web or look at the
    /// machine they are installed on. Checked across the whole range rather than at one
    /// size, because every group has at least one entry that cannot.
    #[test]
    fn the_recommended_model_can_always_use_tools() {
        for (ram, vram) in [
            (1.0, None),
            (4.0, None),
            (8.0, Some(4.0)),
            (16.0, Some(8.0)),
            (32.0, Some(16.0)),
            (64.0, Some(24.0)),
            (128.0, Some(48.0)),
        ] {
            let models = models_for(ram, vram);
            let pick = models
                .iter()
                .find(|m| m.recommended)
                .expect("every machine gets a recommendation");
            assert!(
                pick.tools,
                "{ram} GB was recommended {}, which cannot call a tool",
                pick.name
            );
        }
    }

    /// Exactly one, still: the recommendation is a pre-selection in a radio group.
    #[test]
    fn exactly_one_model_is_recommended() {
        for ram in [1.0, 8.0, 16.0, 64.0] {
            assert_eq!(
                models_for(ram, None)
                    .iter()
                    .filter(|m| m.recommended)
                    .count(),
                1,
                "{ram} GB",
            );
        }
    }

    /// A model that cannot use tools is still offered -- it is good at what it is good at,
    /// and somebody who only wants to talk should be able to choose one. The catalogue
    /// steers, it does not gate.
    #[test]
    fn models_without_tools_are_still_listed_and_say_so() {
        let models = models_for(32.0, Some(16.0));
        let mute: Vec<&ModelChoice> = models.iter().filter(|m| !m.tools).collect();
        assert!(!mute.is_empty(), "the ones that cannot are still offered");
        for model in mute {
            let blurb = model.blurb.to_lowercase();
            assert!(
                blurb.contains("cannot use tools")
                    || blurb.contains("cannot emit a tool call")
                    || blurb.contains("cannot look anything up"),
                "{} does not say in its blurb that it cannot use tools",
                model.name
            );
        }
    }

    /// The biggest thing a 16 GB graphics card can hold and still use tools is what a
    /// machine like that should be pointed at. Pinned because the recommendation for the
    /// most common enthusiast configuration is the one worth noticing a regression in.
    #[test]
    fn a_32_gb_machine_with_a_16_gb_card_is_recommended_a_14b() {
        let models = models_for(32.0, Some(16.0));
        let pick = models.iter().find(|m| m.recommended).unwrap();
        assert_eq!(pick.name, "qwen3:14b");
        assert!(pick.fits_on_gpu, "it has to fit on the card to be worth it");
    }

    /// The whole catalogue is always offered, whatever the machine: the list is advice, not
    /// a gate, and someone who knows their hardware may pick past the recommendation.
    #[test]
    fn every_machine_is_offered_the_whole_list() {
        assert_eq!(models_for(2.0, None).len(), CATALOGUE.len());
        assert_eq!(models_for(128.0, None).len(), CATALOGUE.len());
    }

    /// A step that both says "paste this" and "open that" has not decided what it is asking
    /// for, and a first-timer stalls exactly there.
    #[test]
    fn no_step_asks_for_two_things_at_once() {
        for os in [Os::Windows, Os::Mac, Os::Linux] {
            for step in install_steps(os).iter().chain(start_steps(os).iter()) {
                assert!(
                    step.command.is_none() || step.url.is_none(),
                    "{:?} step {:?} carries both a command and a url",
                    os,
                    step.title
                );
                assert!(!step.detail.trim().is_empty());
            }
        }
    }
}
