//! Browsing Hugging Face for a model to run locally.
//!
//! Until now the model picker offered two lists compiled into the binary -- nineteen chat
//! models and a handful of coding ones -- plus whatever the local server already had. That
//! is a reasonable starting point and a bad ceiling: the catalogue is as current as the
//! last release, it cannot answer "what is good this month", and every model anybody has
//! actually heard of arrives on Hugging Face first. Hugging Face appeared in this codebase
//! only for Piper voices and whisper weights, never for a language model.
//!
//! The mechanism that makes this cheap is Ollama's own: `ollama pull hf.co/<repo>:<quant>`
//! pulls a GGUF straight from a Hugging Face repository, through the same `/api/pull`
//! stream `downloads.rs` already drives and reports. So nothing here downloads anything.
//! It answers two questions -- which repositories exist, and which quantisations one has --
//! and hands back the name to pull.
//!
//! ## What "a model that works" means here, and what it cannot mean
//!
//! A repository holding a GGUF will load. Whether the model can *call a tool* -- which is
//! what decides whether AETHER1 can search the web for somebody -- depends on the chat
//! template baked into the file, and the listing API does not report it. Guessing from the
//! name is the only thing available before a download, so that is exactly what this does
//! and exactly what it says it is: `Support::Known` for a family whose instruct models ship
//! a tool template, `Support::None` for the families that are known not to, and
//! `Support::Unknown` for everything else, which is most of the hub.
//!
//! The authoritative answer arrives after the pull, from the server, for free:
//! `providers::ollama_facts` asks Ollama what the installed model can actually do. So a
//! wrong guess here misorders a list; it cannot make the companion claim a capability it
//! does not have.

use crate::fit;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The listing API. Documented, keyless, and rate-limited per address rather than per
/// token, which is what makes it usable from an app with no account behind it.
const API: &str = "https://huggingface.co/api/models";

/// How many repositories to ask for. The list is scrolled, not paged, and past about this
/// many the results stop being things anybody has heard of.
const LIMIT: usize = 40;

/// Pulling by `hf.co/...` needs a GGUF, and a repository can hold thirty of them at
/// different quantisations. Past this many the chooser is noise.
const MAX_QUANTS: usize = 12;

const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// Whether a family's instruct models can emit a tool call. Three states, because two
/// would mean recording a guess as a fact -- see the module note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Support {
    /// This family's instruct models ship a chat template that can emit a tool call.
    Known,
    /// This family is known not to. Picking one means a companion that cannot look
    /// anything up, however well it writes.
    None,
    /// Not recognised. It may well work; nothing here can say so before it is downloaded.
    Unknown,
}

/// Families whose instruct releases carry a tool template. Matched against a lowercased
/// repository id, so `bartowski/Qwen2.5-7B-Instruct-GGUF` matches on `qwen2.5`.
const CAN_CALL_TOOLS: &[&str] = &[
    "qwen3",
    "qwen2.5",
    "qwen2-5",
    "llama-3.1",
    "llama-3.2",
    "llama-3.3",
    "llama3.1",
    "llama3.2",
    "llama3.3",
    "mistral-7b-instruct-v0.3",
    "mistral-small",
    "mistral-nemo",
    "ministral",
    "hermes-3",
    "hermes-2-pro",
    "functionary",
    "firefunction",
    "watt-tool",
    "granite-3",
    "command-r",
    "smollm2",
    "phi-4-mini",
    "glm-4",
    "devstral",
];

/// Families that do not, and that somebody is likely to pick anyway because they are good
/// at everything else. Checked before `CAN_CALL_TOOLS` is, so a DeepSeek R1 distill of a
/// Qwen is reported as what it is rather than as its base.
const CANNOT_CALL_TOOLS: &[&str] = &[
    "deepseek-r1-distill",
    "deepseek-r1",
    "gemma-2",
    "gemma-3",
    "gemma2",
    "gemma3",
    "codegemma",
    "mixtral",
    "phi-3",
    "tinyllama",
    "stablelm",
];

/// **What a repository is for**, guessed from its name, the same way and with the same
/// honesty as `tool_support` above.
///
/// This exists because of a hole somebody could fall straight down. The listing is
/// `filter=gguf&sort=downloads`, and embedding models ship as GGUF and are among the most
/// downloaded repositories on the hub -- `all-MiniLM`, `bge`, `nomic-embed` are each
/// pulled more often than any chat model. None of them can answer a question. Worse, they
/// are tiny, so every figure the fit panel prints about one is flattering: it fits, it
/// leaves the whole window, it sits alongside what is loaded, and the speed estimate --
/// bandwidth over weights -- comes out very high. A confident, inviting row for a model
/// that cannot say hello.
///
/// `tool_support` does not catch them: an embedding repository matches no family in either
/// list, so it comes back `Unknown`, and the tab's "hide models that can't use tools" box
/// keeps unknowns on purpose. So the tab needs to know what a repository is *for* as well
/// as what it can call.
///
/// Guessed from the name, because the listing reports nothing else, and carrying the same
/// caveat the rest of this module does: the server settles it after the pull.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Purpose {
    /// Turns text into a vector. Cannot hold a conversation; cannot write code.
    Embedding,
    /// Scores a document against a query. Same: not something to talk to.
    Rerank,
    /// Speech: a transcriber or a voice. `whisper.cpp` ships GGUFs and sits in the same
    /// listing, and a repository of Whisper weights is no more something to talk to than
    /// an embedder is. Aurora1 has its own way in for both -- Settings has a voice pane
    /// that installs Piper voices and Whisper weights -- so offering one here as a
    /// companion is offering the wrong door to the right thing.
    Speech,
    /// Built for code. Still a chat model -- a coder answers in a conversation -- but the
    /// thing it is *for* is AETHER CODE, and until now nothing said so.
    Code,
    /// Everything else, which on this hub means "a model to talk to" -- the default the
    /// tab was built around and the only one it used to admit existed.
    Chat,
}

impl Purpose {
    /// Whether this is something an operator can hold a conversation with. The question
    /// the Hugging Face tab is mostly being asked.
    pub fn talks(self) -> bool {
        matches!(self, Purpose::Chat | Purpose::Code)
    }
}

/// Names that mean "this turns text into numbers". Deliberately the markers that appear in
/// the *name*, because that is all a listing gives: `bge-large-en`, `nomic-embed-text`,
/// `e5-mistral-7b-instruct`, `all-MiniLM-L6-v2`.
const EMBEDDING_MARKERS: &[&str] = &[
    "embed",
    "embedding",
    "bge-",
    "bge_",
    "gte-",
    "gte_",
    "e5-",
    "minilm",
    "sentence-transformers",
    "sfr-embedding",
    "stella_en",
    "jina-embeddings",
];

/// Rerankers, checked first: `bge-reranker-v2-m3` contains `bge-` and is not an embedder.
const RERANK_MARKERS: &[&str] = &["rerank", "reranker", "cross-encoder"];

/// Transcribers and voices. Narrow on purpose: `whisper` is the only one of these common
/// enough in a GGUF listing to matter, and widening it would start catching models whose
/// authors merely liked the word.
const SPEECH_MARKERS: &[&str] = &[
    "whisper",
    "piper-voices",
    "faster-whisper",
    "distil-whisper",
    "parakeet",
    "kokoro",
    "xtts",
];

/// Built for code. `code` alone is too loose -- it matches `codename`, `decoder` and
/// `Codestral`'s unrelated namesakes -- so the markers are the ones that actually name a
/// coding family, mirroring `code_setup::is_coding_model` so the hub and the coding panel
/// cannot disagree about what a coding model is.
const CODE_MARKERS: &[&str] = &[
    "coder",
    "-code",
    "codestral",
    "devstral",
    "codellama",
    "code-llama",
    "codegemma",
    "starcoder",
    "deepseek-coder",
    "codeqwen",
    "granite-code",
    "opencoder",
];

/// What a repository is for, from its name alone.
///
/// Ordered deliberately: a reranker before an embedder (`bge-reranker` is both strings),
/// and both before code, because `jina-embeddings-v2-base-code` is an embedder of code and
/// not a model that writes any.
pub fn purpose(repo_id: &str) -> Purpose {
    let id = repo_id.to_lowercase();
    if RERANK_MARKERS.iter().any(|marker| id.contains(marker)) {
        return Purpose::Rerank;
    }
    if EMBEDDING_MARKERS.iter().any(|marker| id.contains(marker)) {
        return Purpose::Embedding;
    }
    if SPEECH_MARKERS.iter().any(|marker| id.contains(marker)) {
        return Purpose::Speech;
    }
    if CODE_MARKERS.iter().any(|marker| id.contains(marker)) {
        return Purpose::Code;
    }
    Purpose::Chat
}

/// What this knows about one family, from its name alone.
pub fn tool_support(repo_id: &str) -> Support {
    let id = repo_id.to_lowercase();
    if CANNOT_CALL_TOOLS.iter().any(|family| id.contains(family)) {
        return Support::None;
    }
    if CAN_CALL_TOOLS.iter().any(|family| id.contains(family)) {
        return Support::Known;
    }
    Support::Unknown
}

/// One repository, as much as a listing says about it.
#[derive(Debug, Clone, Serialize)]
pub struct Repo {
    /// `owner/name`, which is both the display name and half of the pull name.
    pub id: String,
    /// Who published it, split out because for GGUF conversions the owner is most of the
    /// signal -- `bartowski` and `unsloth` are repackagers of other people's models, and
    /// knowing that is how a list of forty near-identical names becomes readable.
    pub owner: String,
    pub downloads: u64,
    pub likes: u64,
    /// When it was last touched, as the API spells it. Shown rather than parsed: a stale
    /// repository is worth noticing and the exact day is not worth a date library.
    pub updated: Option<String>,
    pub tools: Support,
    /// What the name says it is for. See `purpose`.
    pub purpose: Purpose,
    /// Whether that is something to hold a conversation with. Sent rather than left for
    /// the panel to work out, so a purpose added here cannot be one the panel forgets.
    pub talks: bool,
    /// The parameter count out of the name, when it is in there -- "7B", "30B-A3B". Most
    /// GGUF repositories put it in the title and nowhere machine-readable.
    pub params: Option<String>,
    pub gated: bool,
    /// Where this row came from, for the badge beside its name.
    ///
    /// Constant, and on the wire anyway rather than assumed by the panel. The hub now draws
    /// one list out of three sources, so a row that does not carry its own provenance is a
    /// row the renderer has to guess about from which request it arrived on -- which is the
    /// arrangement the tabs already were.
    pub source: crate::setup::Source,
}

/// One downloadable file, and the name that pulls it.
#[derive(Debug, Clone, Serialize)]
pub struct Quant {
    /// The quantisation as the filename spells it: `Q4_K_M`, `IQ3_XXS`, `BF16`.
    pub label: String,
    pub file: String,
    /// What to hand `ollama pull`.
    pub pull: String,
    /// Whether this is the one to take unless there is a reason not to. Q4_K_M is the
    /// default for the same reason every local-model guide says so: it is the smallest
    /// quantisation that does not visibly cost quality.
    pub preferred: bool,
    /// The download, in bytes, as the repository reports it. `None` when it does not --
    /// and then every figure below is `None` too rather than estimated from nothing.
    pub bytes: Option<u64>,
    /// What this needs in memory to run, in gigabytes.
    ///
    /// The weights have to be resident, plus room for the context and the runtime's own
    /// working set. A fifth on top of the file, with a floor, is the rule of thumb every
    /// local-model guide uses and it is close enough for the question being asked -- which
    /// is "will this fit on my machine", not "how many bytes exactly".
    pub needs_gb: Option<f64>,
    /// Whether this machine has the memory, and whether a card here has room for the whole
    /// thing. Both `None` when the size is unknown; `fits_on_gpu` is also `None` when there
    /// is no discrete card to speak of -- which is not the same as "it does not fit", and
    /// the panel says so differently.
    pub fits: Option<bool>,
    pub fits_on_gpu: Option<bool>,
    /// **How much room this leaves the model to read**, in tokens.
    ///
    /// The half of the question the picker used to leave out. A quantisation that fits is
    /// not thereby a quantisation worth running: what decides that is the window it leaves
    /// once the weights are paid for, and until now that was chosen somewhere else, out of
    /// a different number, by code that had never heard of this one. See `fit`.
    ///
    /// `None` when the repository reports no size, and also when nothing fits: a window
    /// below `fit::CTX_FLOOR` is one the model overflows on the first real question, and
    /// saying so is better than offering it.
    pub context: Option<u32>,
    /// What the cache costs at that window. Shown beside the total because it is the term
    /// that moves: on a 30B it is gigabytes, and an operator wondering why a 5GB file wants
    /// 9GB of card deserves to see which part is which.
    pub kv_gb: Option<f64>,
    /// **What loading this would do to what is already on the card.**
    ///
    /// The sentence a picker that knows only arithmetic cannot write, and the reason
    /// AETHER1 asking the server what it is holding is worth the round trip: "it fits" and
    /// "it fits as well" are different answers, and so is "it fits, once the model you are
    /// talking to is turned out". See `fit::Residency`.
    pub residency: Option<fit::Residency>,
    /// Roughly how many tokens a second, when the whole model fits the card and the card is
    /// one whose bandwidth is known. `None` otherwise, and that refusal is deliberate --
    /// see `fit::speed_estimate`.
    pub tokens_per_second: Option<f64>,
}

/// What this machine has to judge a model against. Defined in `fit`, which is where the
/// arithmetic that uses it lives, and re-exported here because this is where callers
/// looking at a model listing expect to find it.
pub use crate::fit::Machine;

/// What the browse tab knows about the graphics card beyond how big it is.
///
/// Two facts that are not part of `Machine` because they are not part of the fit: the
/// card's name only ever feeds the speed estimate, and what is resident only ever feeds
/// the sentence about what loading this would turn out. Passed in as data, so
/// `parse_quants` stays a pure function and can be tested without a card or a server.
#[derive(Debug, Clone, Copy, Default)]
pub struct Card<'a> {
    /// As the driver spells it. `None` for a machine with no dedicated card.
    pub name: Option<&'a str>,
    /// What the local server is already holding in video memory, in gigabytes. Zero when
    /// nothing is loaded, nothing answered, or there is no server.
    pub resident_gb: f64,
}

/// What one quantisation needs in memory, from the size of the file alone.
///
/// Kept for the case this module cannot do better in: a repository whose name says nothing
/// about how big the model is. A fifth on top of the file with a one-gigabyte floor is the
/// rule of thumb every local-model guide gives, and with no parameter count there is
/// nothing better available -- the cache term needs a figure this has not got.
///
/// Everywhere the parameter count *is* known, `fit::plan` answers instead, and answers the
/// second half of the question too. See the note at the top of `fit` for why the fifth was
/// never the right shape: the cache is linear in the context and in the active parameters,
/// and is not a fraction of anything.
pub fn memory_needed_gb(bytes: u64) -> f64 {
    let weights = bytes as f64 / 1_000_000_000.0;
    (weights * 1.2).max(weights + 1.0)
}

#[derive(Deserialize)]
struct ListedRepo {
    #[serde(default)]
    id: String,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    likes: u64,
    #[serde(default, rename = "lastModified")]
    last_modified: Option<String>,
    #[serde(default)]
    gated: Value,
}

/// The URL for one search. `filter=gguf` is the whole reason this is usable: it is the tag
/// Hugging Face puts on a repository holding GGUF files, which is exactly the set Ollama
/// can pull from, so a listing never offers something that cannot be installed.
pub fn search_url(query: &str, limit: usize) -> String {
    let query = query.trim();
    let mut url = format!(
        "{API}?filter=gguf&sort=downloads&direction=-1&limit={}",
        limit.clamp(1, 100)
    );
    if !query.is_empty() {
        url.push_str(&format!("&search={}", urlencoding::encode(query)));
    }
    url
}

/// Searches Hugging Face for GGUF repositories.
///
/// An empty query is the hub's front page: the most downloaded GGUF repositories there
/// are. That is a deliberate default rather than an empty box -- somebody who does not
/// know what to search for is precisely the person this is for.
pub fn search(query: &str) -> Result<Vec<Repo>, String> {
    let url = search_url(query, LIMIT);
    let body: Value = crate::net::get(&url, "Hugging Face was not searched")?
        .config()
        .timeout_global(Some(PROBE_TIMEOUT))
        .build()
        .call()
        .map_err(|e| format!("cannot reach Hugging Face: {e}"))?
        .into_body()
        .read_json()
        .map_err(|e| format!("cannot read what Hugging Face sent: {e}"))?;

    Ok(parse_listing(&body))
}

/// Pulled out of the request so the shape of the answer can be tested without one.
pub fn parse_listing(body: &Value) -> Vec<Repo> {
    let Some(listed) = body.as_array() else {
        return Vec::new();
    };
    listed
        .iter()
        .filter_map(|entry| serde_json::from_value::<ListedRepo>(entry.clone()).ok())
        .filter(|repo| !repo.id.trim().is_empty())
        .map(|repo| Repo {
            owner: repo.id.split('/').next().unwrap_or_default().to_string(),
            tools: tool_support(&repo.id),
            purpose: purpose(&repo.id),
            talks: purpose(&repo.id).talks(),
            params: parameter_size(&repo.id),
            // `gated` is `false` or a string naming the kind of gate, so anything that is
            // not literally false is a repository that will refuse an anonymous pull.
            gated: repo.gated != Value::Bool(false) && !repo.gated.is_null(),
            downloads: repo.downloads,
            likes: repo.likes,
            updated: repo.last_modified,
            id: repo.id,
            source: crate::setup::Source::HuggingFace,
        })
        .collect()
}

/// The parameter count out of a repository name.
///
/// Reads `7B`, `0.5B`, `30B-A3B` and `8x7B`, and stops at the first one, because a name
/// like `Qwen3-30B-A3B-GGUF` has the interesting number first and a quantisation after it.
pub fn parameter_size(id: &str) -> Option<String> {
    let name = id.rsplit('/').next().unwrap_or(id);
    let chars: Vec<char> = name.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if !chars[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        while index < chars.len() && (chars[index].is_ascii_digit() || chars[index] == '.') {
            index += 1;
        }
        // `8x7B`: the multiplier is part of the figure, not a separator.
        if index < chars.len() && (chars[index] == 'x' || chars[index] == 'X') {
            index += 1;
            while index < chars.len() && chars[index].is_ascii_digit() {
                index += 1;
            }
        }
        if index < chars.len() && (chars[index] == 'b' || chars[index] == 'B') {
            // A digit immediately after the B is a version string, not a size: `3b1` is
            // not three billion anything.
            let after = chars.get(index + 1);
            if !after.is_some_and(|c| c.is_ascii_alphanumeric()) {
                let figure: String = chars[start..index].iter().collect();
                // "1" out of "Llama-1B" is a size; "1" out of "v1B" is not worth the risk
                // of being wrong about, and a leading dot is a parse that went wrong.
                if !figure.starts_with('.') {
                    return Some(format!("{}B", figure.to_uppercase()));
                }
            }
        }
        index += 1;
    }
    None
}

/// The parameter count out of a repository name, as a number, and the fraction of it a
/// token actually routes through.
///
/// Two figures rather than one, because the second is what the cache is sized by and on a
/// mixture-of-experts model it is a tenth of the first. Getting that wrong is not a
/// rounding error: costing `Qwen3-30B-A3B` at thirty billion would refuse a model that
/// runs comfortably on a card it fits on with room to spare.
///
/// Three forms, all read off the name because no listing reports them:
///
///   * `30B-A3B` -- the `A` figure is the model telling you its own active count. Trust it.
///   * `8x7B` -- Mixtral's form. The experts are the feed-forward blocks and the attention
///     is shared, so the cache is sized by one expert's worth and not by eight.
///   * `7B` -- dense. Active is total.
///
/// `None` when the name claims no size, which is most of the hub's oddities and every
/// repository whose author put the figure only in the README. A model that did not say is
/// not thereby any particular size, and guessing one would put a made-up number into a
/// memory figure somebody is about to decide on.
pub fn parameters_billions(id: &str) -> Option<(f64, f64)> {
    let name = id.rsplit('/').next().unwrap_or(id).to_uppercase();
    let total_text = parameter_size(&name)?;
    let figure = |text: &str| text.trim_end_matches('B').parse::<f64>().ok();

    // `8x7B`: the written figure is the multiplication, and one expert is what the cache
    // is sized by.
    if let Some((left, right)) = total_text.trim_end_matches('B').split_once(['X', 'x']) {
        let experts: f64 = left.parse().ok()?;
        let each: f64 = right.parse().ok()?;
        return Some((experts * each, each));
    }

    let total = figure(&total_text)?;
    // `-A3B`: an explicit active count, which overrides everything the name does not say.
    let active = name
        .split(['-', '_', '.'])
        .filter_map(|piece| piece.strip_prefix('A')?.strip_suffix('B'))
        .filter_map(|digits| digits.parse::<f64>().ok())
        .find(|active| *active > 0.0 && *active <= total);
    // ...except a published figure for a family this build knows. See `published_active_b`.
    Some((
        total,
        published_active_b(id, total).or(active).unwrap_or(total),
    ))
}

/// The active parameter count a *name* cannot be trusted for, for the families whose
/// published figure this build carries.
///
/// Two separate faults send a reader of `parameters_billions` to the wrong number, and
/// Liquid's LFM2.5 has both of them at once.
///
/// **The tag often does not carry the `A` figure at all.** `ollama pull lfm2.5` gives you
/// `lfm2.5:8b`, and that tag is what `/api/show` is then asked about and what the hub row
/// is named after. Read as a name it is a dense 8B, so its cache is costed at 8B when a
/// token routes through 1.5B -- 1.05 GB against 0.20 GB at a 16K window. That is the error
/// this module's own doc comment calls "the one mistake in this file that would refuse a
/// model that fits comfortably", pointing the wrong way round for once: not a refusal, but
/// five sixths of a cache charged to a model that never spends it.
///
/// **And where the tag does carry an `A` figure, it is rounded down.** `8b-a1b` is a model
/// whose card says 1.5B active, and `24b-a2b` one whose card says 2.45B. A rounded-down
/// active count under-sizes the cache, which is the #249 direction -- declared to fit,
/// loaded, and then not fitting -- so the published figure wins over the tag's rather than
/// the other way about.
///
/// ## Why a table is not the guessing this file refuses elsewhere
///
/// `parameters_billions` returns `None` for a name that claims no size, deliberately, and
/// nothing here changes that: a family absent from this table is answered exactly as before.
/// What the table adds is not an inference from a name but a figure read off the model's own
/// card, carried the way `setup::CATALOGUE`'s `tools` flag is carried -- vetted data shipped
/// in the binary, with the same safety property. It is matched on the family *and* the total
/// the name states, so a tag naming a size this build has never heard of falls through to
/// the name's own answer instead of being handed its sibling's figure.
///
/// Entries, with where each number comes from:
///
///   * `LFM2.5` at 8B -- 1.5B active, 8.3B total, from
///     <https://huggingface.co/LiquidAI/LFM2.5-8B-A1B> ("Active parameters: 1.5B").
///   * `LFM2.5` at 24B -- 2.45B active, from
///     <https://huggingface.co/LiquidAI/LFM2.5-24B-A2B> ("Active parameters: 2.45B").
///
/// A family here needs a published active count that the tags understate or omit. A model
/// whose tag already states its own figure correctly -- `qwen3:30b-a3b`, `inkling-2-mini:26b-a5b`
/// -- does not belong in it and would only be a second copy of a number waiting to disagree
/// with the first.
/// `total` is matched against both the figure the *tag* states and the figure the *card*
/// states, because the two callers arrive with different ones: the hub reads `8B` off the
/// name, and `providers::model_size_of` reads `8.3B` out of an `/api/show` body. One entry
/// has to answer both or `lfm2.5:latest` -- the tag `ollama pull lfm2.5` actually leaves on
/// the machine -- goes on being costed as a dense model.
pub fn published_active_b(name: &str, total: f64) -> Option<f64> {
    /// Family prefix, the totals its tag and its card state, and the active count off the
    /// card.
    const PUBLISHED: &[(&str, &[f64], f64)] =
        &[("LFM2.5", &[8.0, 8.3], 1.5), ("LFM2.5", &[24.0], 2.45)];
    let upper = name.rsplit('/').next().unwrap_or(name).to_uppercase();
    PUBLISHED
        .iter()
        .find(|(family, totals, _)| {
            upper.starts_with(family) && totals.iter().any(|t| (total - t).abs() < 0.05)
        })
        .map(|(_, _, active)| *active)
}

/// Lists the GGUF files in one repository, with the name that pulls each and what each
/// one costs to download and to run.
///
/// `?blobs=true` is the whole reason the sizes are here: the plain repository document
/// lists filenames and nothing else, so a picker built on it could offer twelve
/// quantisations between 400 MB and 30 GB with no way to tell which was which. The
/// operator asking "will this run on my machine" was being asked to guess.
pub fn quants(repo_id: &str, machine: Machine, card: Card) -> Result<Vec<Quant>, String> {
    let repo_id = repo_id.trim().trim_matches('/');
    if repo_id.is_empty() || !repo_id.contains('/') {
        return Err("a Hugging Face model is named owner/repository".to_string());
    }
    let url = format!("{API}/{repo_id}?blobs=true");
    let body: Value = crate::net::get(&url, "the model's files were not listed")?
        .config()
        .timeout_global(Some(PROBE_TIMEOUT))
        .build()
        .call()
        .map_err(|e| format!("cannot reach Hugging Face: {e}"))?
        .into_body()
        .read_json()
        .map_err(|e| format!("cannot read what Hugging Face sent: {e}"))?;

    Ok(parse_quants(repo_id, &body, machine, card))
}

/// The GGUF files out of a repository document.
///
/// Each one is costed with `fit::plan` where the name says how big the model is, and so
/// carries the window it leaves as well as the memory it wants. Where the name says
/// nothing, the old file-size rule of thumb still answers the first half and the second
/// half is left `None` rather than guessed -- a context figure derived from no parameter
/// count would be arithmetic over an invented number.
pub fn parse_quants(repo_id: &str, body: &Value, machine: Machine, card: Card) -> Vec<Quant> {
    let params = parameters_billions(repo_id);
    let mut quants: Vec<Quant> = body
        .get("siblings")
        .and_then(|s| s.as_array())
        .map(|files| {
            files
                .iter()
                .filter_map(|file| {
                    let name = file.get("rfilename").and_then(Value::as_str)?;
                    // `size` only appears with `?blobs=true`, and an older cached document
                    // or a repository that does not report it leaves this None rather than
                    // producing a figure out of nothing.
                    Some((name, file.get("size").and_then(Value::as_u64)))
                })
                .filter(|(name, _)| name.to_lowercase().ends_with(".gguf"))
                // A model split across several files is listed once, under its first part:
                // Ollama takes the whole set from the one name, and listing `-00002-of-
                // 00009` as a thing to download would be a choice nobody should make.
                .filter(|(name, _)| !is_later_shard(name))
                // A projector or a drafter is not a model, however ordinary the
                // quantisation in its name looks. See `is_an_accessory`.
                .filter(|(name, _)| !is_an_accessory(name))
                .filter_map(|(name, bytes)| {
                    let label = quant_label(name)?;
                    /* The whole fit, where there is enough to compute one: the weights off
                    the file, the cache off the active parameter count, and the window out
                    of what is left. Both halves from one call, which is the point -- two
                    functions answering this would be two answers waiting to disagree, and
                    that disagreement is what #249 was. */
                    let plan = match (bytes, params) {
                        (Some(bytes), Some((total, active))) => Some(crate::fit::plan(
                            crate::fit::Model::from_file(bytes, total, active),
                            machine,
                        )),
                        _ => None,
                    };
                    // Falls back to the file-size rule of thumb for a repository whose name
                    // never said how big the model is.
                    let needs_gb = plan
                        .map(|plan| plan.needs_gb)
                        .or_else(|| bytes.map(memory_needed_gb));
                    Some(Quant {
                        pull: pull_name(repo_id, &label),
                        preferred: label.eq_ignore_ascii_case("Q4_K_M"),
                        label,
                        file: name.to_string(),
                        bytes,
                        needs_gb,
                        fits: plan
                            .map(|plan| plan.fits)
                            .or_else(|| needs_gb.map(|gb| gb <= machine.usable_ram())),
                        // None rather than false with no card: "there is no card here" and
                        // "it will not fit on the card" are different sentences.
                        fits_on_gpu: plan.map(|plan| plan.on_gpu).unwrap_or_else(|| {
                            needs_gb.and_then(|gb| machine.usable_vram().map(|room| gb <= room))
                        }),
                        context: plan.and_then(|plan| plan.context),
                        kv_gb: plan.map(|plan| plan.kv_gb),
                        residency: plan
                            .map(|plan| fit::residency(&plan, machine, card.resident_gb)),
                        tokens_per_second: plan
                            .zip(card.name)
                            .and_then(|(plan, name)| fit::speed_estimate(&plan, name)),
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    // Smallest first is the order somebody deciding reads in, and the label sorts that way
    // for the common quantisations by luck rather than by design -- so sort on the leading
    // bit count and fall back to the label.
    quants.sort_by(|a, b| {
        bit_width(&a.label)
            .cmp(&bit_width(&b.label))
            .then_with(|| a.label.cmp(&b.label))
    });
    quants.dedup_by(|a, b| a.label.eq_ignore_ascii_case(&b.label));
    quants.truncate(MAX_QUANTS);
    quants
}

/// The pull name for one quantisation. Ollama's documented form for a Hugging Face GGUF.
pub fn pull_name(repo_id: &str, label: &str) -> String {
    format!("hf.co/{repo_id}:{label}")
}

fn is_later_shard(name: &str) -> bool {
    let lowered = name.to_lowercase();
    lowered.contains("-of-") && !lowered.contains("00001-of-")
}

/// The parts of a repository that are shipped *beside* a model rather than being one.
///
/// A GGUF repository used to hold one thing in several precisions. It increasingly holds
/// three: the weights, a `mmproj-` multimodal projector that has to be loaded alongside
/// them before the model can see an image, and a `dflash-`/`draft-` drafter that a server
/// runs in front of them for speculative decoding. All three are `.gguf`, and all three
/// carry an ordinary quantisation in the filename -- so without this, a projector and a
/// drafter arrive here indistinguishable from the model and are offered as things to
/// download and talk to.
///
/// Meta's Muse Glimmer 1.5 is the case that found it, and found it the expensive way round.
/// Unsloth's model files there are `UD-Q4_K_XL` and `UD-IQ4_XS`, so the repository contains
/// **no `Q4_K_M` model at all** -- and `Quant::preferred`, which is the row the panel marks
/// as the one to take unless there is a reason not to, keys on exactly that label. The only
/// candidates for it were the 1.66GB projector and the 1.88GB drafter. On a 16GB card the
/// drafter won it, as the one row in the repository that fits with a full window, while
/// every real four-bit row correctly said it did not. Follow the recommendation and you
/// download 1.88GB and hold a conversation with a speculative drafter.
///
/// A deny-list rather than a rule for recognising a model, and deliberately: there is no
/// positive mark that says "these are weights you can talk to". Every GGUF in a repository
/// is a model unless its name says which accessory it is, and the names that say so are a
/// short and well-established list. The cost of being wrong runs the safe way too -- an
/// unknown accessory is offered, which is today's behaviour, and a model whose name happens
/// to carry one of these words is hidden, which is visible immediately.
fn is_an_accessory(name: &str) -> bool {
    /// Matched as whole dash- or dot-separated pieces, so `mmproj-Qwen-Q8_0.gguf` and
    /// `Qwen-mmproj-Q8_0.gguf` are both caught and a model that merely contains the letters
    /// is not.
    const ACCESSORY: &[&str] = &[
        "mmproj",
        "mmprojector",
        "projector",
        "proj",
        "dflash",
        "draft",
        "drafter",
    ];
    let Some(base) = name.rsplit('/').next() else {
        return false;
    };
    base.split(['-', '.'])
        .any(|piece| ACCESSORY.contains(&piece.to_lowercase().as_str()))
}

/// The quantisation out of a filename.
///
/// Conventionally the last dash-separated piece before `.gguf`, and conventionally is as
/// strong as it gets -- so this accepts only pieces that look like a quantisation
/// (`Q4_K_M`, `IQ3_XXS`, `F16`, `BF16`) and returns None for anything else rather than
/// offering `final` or `v2` as something to download.
pub fn quant_label(filename: &str) -> Option<String> {
    let stem = filename
        .rsplit('/')
        .next()?
        .strip_suffix(".gguf")
        .or_else(|| filename.strip_suffix(".GGUF"))?;
    let piece = stem.rsplit(['-', '.']).next()?;
    let upper = piece.to_uppercase();
    let looks_like_a_quant = (upper.starts_with('Q') || upper.starts_with("IQ"))
        && upper.chars().any(|c| c.is_ascii_digit())
        || matches!(upper.as_str(), "F16" | "F32" | "BF16" | "FP16");
    looks_like_a_quant.then_some(upper)
}

/// The leading bit count of a quantisation label, for ordering. 16-bit floats sort last
/// because they are the biggest download in the repository.
fn bit_width(label: &str) -> u32 {
    if matches!(label, "F16" | "FP16" | "BF16") {
        return 16;
    }
    if label == "F32" {
        return 32;
    }
    label
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .unwrap_or(99)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The names the accessory filter has to catch, and the ones it must not.
    #[test]
    fn a_projector_and_a_drafter_are_not_models() {
        for accessory in [
            "mmproj-Muse-Glimmer-1.5-30B-Q4_K_M.gguf",
            "mmproj-Muse-Glimmer-1.5-30B-BF16.gguf",
            "dflash-Muse-Glimmer-1.5-30B-Q4_K_M.gguf",
            "dflash/dflash-Muse-Glimmer-1.5-30B-NVFP4.gguf",
            "Qwen2-VL-7B-mmproj-f16.gguf",
            "draft-Llama-3-1B-Q4_K_M.gguf",
        ] {
            assert!(is_an_accessory(accessory), "{accessory} is not a model");
        }
        for model in [
            "Muse-Glimmer-1.5-30B-UD-Q4_K_XL.gguf",
            "Muse-Glimmer-1.5-30B-Q8_0.gguf",
            "Qwen3-8B-Q4_K_M.gguf",
            // The letters appear, but not as a piece of their own.
            "Projectile-7B-Q4_K_M.gguf",
        ] {
            assert!(!is_an_accessory(model), "{model} is a model");
        }
    }

    /// Meta's Muse Glimmer 1.5, which found this: the repository ships the weights, a
    /// `mmproj` projector and a `dflash` drafter, and the model files are `UD-Q4_K_XL` and
    /// `UD-IQ4_XS` -- so there is **no `Q4_K_M` model in it**, and `preferred` keys on that
    /// label. Before the accessory filter the drafter took the recommended row, and on a
    /// 16GB card it was the only row in the whole repository reported as fitting.
    #[test]
    fn the_recommended_row_is_never_a_drafter_or_a_projector() {
        let body = json!({
            "siblings": [
                { "rfilename": "Muse-Glimmer-1.5-30B-UD-Q4_K_XL.gguf", "size": 15_686_273_120u64 },
                { "rfilename": "Muse-Glimmer-1.5-30B-UD-IQ4_XS.gguf", "size": 15_678_766_368u64 },
                { "rfilename": "Muse-Glimmer-1.5-30B-UD-IQ2_XXS.gguf", "size": 10_740_580_128u64 },
                { "rfilename": "mmproj-Muse-Glimmer-1.5-30B-Q4_K_M.gguf", "size": 1_664_293_824u64 },
                { "rfilename": "dflash-Muse-Glimmer-1.5-30B-Q4_K_M.gguf", "size": 1_883_987_232u64 },
                { "rfilename": "README.md", "size": 13_935u64 },
            ]
        });
        let desktop = fit::Machine {
            ram_total_gb: 16.0,
            vram_gb: Some(16.0),
        };
        let quants = parse_quants(
            "unsloth/Muse-Glimmer-1.5-30B-GGUF",
            &body,
            desktop,
            Card::default(),
        );

        for quant in &quants {
            assert!(
                !is_an_accessory(&quant.file),
                "{} is offered as a model",
                quant.file
            );
        }
        assert!(
            !quants.iter().any(|q| q.preferred),
            "nothing in this repository is Q4_K_M, so nothing should be recommended: {:?}",
            quants.iter().map(|q| &q.file).collect::<Vec<_>>()
        );
        // And the three real rows survive, so the filter has not eaten the repository.
        assert_eq!(quants.len(), 3, "{quants:?}");
    }

    #[test]
    fn a_family_that_cannot_call_tools_is_reported_before_its_base_model() {
        // The trap this ordering exists for: an R1 distill of a Qwen contains "qwen" and
        // cannot call a tool.
        assert_eq!(
            tool_support("unsloth/DeepSeek-R1-Distill-Qwen-7B-GGUF"),
            Support::None
        );
        assert_eq!(tool_support("bartowski/gemma-3-12b-it-GGUF"), Support::None);
        assert_eq!(
            tool_support("bartowski/Qwen2.5-7B-Instruct-GGUF"),
            Support::Known
        );
        assert_eq!(tool_support("unsloth/Qwen3-14B-GGUF"), Support::Known);
        assert_eq!(
            tool_support("NousResearch/Hermes-3-Llama-3.1-8B-GGUF"),
            Support::Known
        );
    }

    /// Everything unrecognised stays unrecognised. The honest answer is the whole point --
    /// the hub is mostly models nothing here has heard of, and calling them all broken
    /// would hide the good ones while calling them all fine would be a lie.
    #[test]
    fn an_unknown_family_is_unknown_rather_than_either_answer() {
        assert_eq!(
            tool_support("somebody/Experiment-7B-GGUF"),
            Support::Unknown
        );
    }

    /// The hole this closes. Every one of these is among the hub's most-downloaded GGUF
    /// repositories, every one comes back `Support::Unknown` from `tool_support`, and not
    /// one of them can answer a question.
    #[test]
    fn an_embedding_repository_is_not_something_to_talk_to() {
        for id in [
            "second-state/All-MiniLM-L6-v2-Embedding-GGUF",
            "CompendiumLabs/bge-large-en-v1.5-gguf",
            "nomic-ai/nomic-embed-text-v1.5-GGUF",
            "ChristianAzinn/gte-large-gguf",
            "dranger003/e5-mistral-7b-instruct-GGUF",
        ] {
            assert_eq!(purpose(id), Purpose::Embedding, "{id}");
            assert!(!purpose(id).talks(), "{id}");
            // The point of the whole thing: the tool guess says nothing useful here.
            assert_eq!(tool_support(id), Support::Unknown, "{id}");
        }
    }

    /// Whisper weights are in this listing too, and were being offered as a companion.
    #[test]
    fn transcription_weights_are_not_something_to_talk_to() {
        for id in [
            "ggml-org/whisper.cpp-GGUF",
            "distil-whisper/distil-large-v3-GGUF",
            "rhasspy/piper-voices",
        ] {
            assert_eq!(purpose(id), Purpose::Speech, "{id}");
            assert!(!purpose(id).talks(), "{id}");
        }
    }

    /// `bge-reranker-v2-m3` contains `bge-`, so the order of the two checks is the test.
    #[test]
    fn a_reranker_is_read_as_a_reranker_and_not_as_an_embedder() {
        assert_eq!(purpose("gpustack/bge-reranker-v2-m3-GGUF"), Purpose::Rerank);
        assert!(!purpose("gpustack/bge-reranker-v2-m3-GGUF").talks());
    }

    /// An embedder *of* code is still an embedder. Checked before the code markers for
    /// exactly this name.
    #[test]
    fn an_embedder_of_code_is_not_a_model_that_writes_code() {
        assert_eq!(
            purpose("jina-ai/jina-embeddings-v2-base-code-GGUF"),
            Purpose::Embedding
        );
    }

    #[test]
    fn a_coding_model_says_so() {
        for id in [
            "bartowski/Qwen2.5-Coder-14B-Instruct-GGUF",
            "unsloth/Qwen3-Coder-30B-A3B-Instruct-GGUF",
            "bartowski/Codestral-22B-v0.1-GGUF",
            "mradermacher/deepseek-coder-6.7b-instruct-GGUF",
            "bartowski/codegemma-7b-it-GGUF",
        ] {
            assert_eq!(purpose(id), Purpose::Code, "{id}");
            // A coder is still something you talk to -- it answers in a conversation.
            assert!(purpose(id).talks(), "{id}");
        }
    }

    /// The default has to stay the default: the hub is mostly chat models and a guess that
    /// started hiding them would be worse than the fault it fixes.
    #[test]
    fn an_ordinary_chat_repository_is_still_a_chat_repository() {
        for id in [
            "bartowski/Qwen2.5-7B-Instruct-GGUF",
            "meta-llama/Llama-3.3-70B-Instruct-GGUF",
            "somebody/Qwythos-9B-v2-GGUF",
            "bartowski/gemma-3-12b-it-GGUF",
        ] {
            assert_eq!(purpose(id), Purpose::Chat, "{id}");
            assert!(purpose(id).talks(), "{id}");
        }
    }

    /// Every marker, not just the names somebody happened to think of: a family added to
    /// `CODE_MARKERS` that the coding panel does not recognise is a "Use for coding"
    /// button over a model `code_set_model_preference` refuses.
    #[test]
    fn every_coding_marker_is_a_coding_model_to_both() {
        for marker in CODE_MARKERS {
            let id = format!("someone/Model{marker}-7B-GGUF");
            assert_eq!(purpose(&id), Purpose::Code, "{id}");
            assert!(crate::code_setup::is_coding_model(&id), "{id}");
        }
    }

    /// The hub and the coding panel have to agree about what a coding model is, or the
    /// tab offers "Use for coding" on something `code_setup` will not accept.
    #[test]
    fn what_the_hub_calls_a_coding_model_is_what_the_coding_panel_calls_one() {
        for id in [
            "bartowski/Qwen2.5-Coder-14B-Instruct-GGUF",
            "bartowski/Codestral-22B-v0.1-GGUF",
            "bartowski/codegemma-7b-it-GGUF",
            "mistralai/Devstral-Small-2505-GGUF",
        ] {
            assert_eq!(purpose(id), Purpose::Code, "{id}");
            assert!(
                crate::code_setup::is_coding_model(id),
                "{id} is a coding model to the hub but not to code_setup"
            );
        }
    }

    /// The listing carries it, so the panel does not have to guess a second time in
    /// JavaScript -- the mistake that put a size filter on one tab and not the other.
    #[test]
    fn the_listing_carries_the_purpose() {
        let body = json!([
            { "id": "bartowski/Qwen2.5-Coder-14B-Instruct-GGUF", "downloads": 1, "likes": 1 },
            { "id": "nomic-ai/nomic-embed-text-v1.5-GGUF", "downloads": 1, "likes": 1 },
        ]);
        let repos = parse_listing(&body);
        assert_eq!(repos[0].purpose, Purpose::Code);
        assert_eq!(repos[1].purpose, Purpose::Embedding);
        assert!(repos[0].talks);
        assert!(!repos[1].talks);
    }

    #[test]
    fn the_search_url_only_ever_asks_for_gguf() {
        let url = search_url("qwen3 instruct", 40);
        assert!(url.contains("filter=gguf"), "{url}");
        assert!(url.contains("search=qwen3%20instruct"), "{url}");
        assert!(url.contains("limit=40"), "{url}");
        // An empty query is the front page, not a search for nothing.
        assert!(!search_url("  ", 40).contains("search="));
        // A limit out of range is clamped rather than sent -- the API rejects a big one.
        assert!(search_url("", 500).contains("limit=100"));
    }

    #[test]
    fn a_listing_gives_up_what_it_knows_and_guesses_the_rest() {
        let body = json!([
            {
                "id": "bartowski/Qwen3-8B-GGUF",
                "downloads": 91_000,
                "likes": 412,
                "lastModified": "2026-09-01T10:00:00.000Z",
                "gated": false,
            },
            {
                "id": "meta-llama/Llama-3.1-8B-Instruct-GGUF",
                "downloads": 12,
                "likes": 3,
                "gated": "auto",
            },
            // No id: nothing can be done with it, so it is not offered.
            {"downloads": 5},
        ]);
        let repos = parse_listing(&body);
        assert_eq!(repos.len(), 2);
        assert_eq!(repos[0].owner, "bartowski");
        assert_eq!(repos[0].params.as_deref(), Some("8B"));
        assert_eq!(repos[0].tools, Support::Known);
        assert!(!repos[0].gated);
        assert!(
            repos[1].gated,
            "a gated repository refuses an anonymous pull, and saying so beforehand is the \
             difference between a choice and a failed download"
        );
    }

    #[test]
    fn the_parameter_count_comes_out_of_the_name() {
        assert_eq!(
            parameter_size("bartowski/Qwen3-8B-GGUF").as_deref(),
            Some("8B")
        );
        assert_eq!(
            parameter_size("x/Qwen2.5-0.5B-Instruct").as_deref(),
            Some("0.5B")
        );
        assert_eq!(
            parameter_size("x/Qwen3-30B-A3B-GGUF").as_deref(),
            Some("30B")
        );
        assert_eq!(
            parameter_size("x/Mixtral-8x7B-v0.1").as_deref(),
            Some("8X7B")
        );
        assert_eq!(parameter_size("x/some-model-GGUF"), None);
    }

    #[test]
    fn only_things_that_look_like_a_quantisation_are_offered() {
        assert_eq!(
            quant_label("Qwen3-8B-Q4_K_M.gguf").as_deref(),
            Some("Q4_K_M")
        );
        assert_eq!(
            quant_label("model.IQ3_XXS.gguf").as_deref(),
            Some("IQ3_XXS")
        );
        assert_eq!(quant_label("model-f16.gguf").as_deref(), Some("F16"));
        assert_eq!(quant_label("model-final.gguf"), None, "not a quantisation");
        assert_eq!(quant_label("README.md"), None);
    }

    #[test]
    fn the_files_of_a_repository_become_things_to_pull_smallest_first() {
        let body = json!({
            "siblings": [
                {"rfilename": "README.md"},
                {"rfilename": "Qwen3-8B-f16.gguf"},
                {"rfilename": "Qwen3-8B-Q4_K_M.gguf"},
                {"rfilename": "Qwen3-8B-Q8_0.gguf"},
                {"rfilename": "Qwen3-8B-Q2_K.gguf"},
                {"rfilename": "big-Q4_K_M-00002-of-00009.gguf"},
            ]
        });
        let quants = parse_quants(
            "bartowski/Qwen3-8B-GGUF",
            &body,
            Machine::default(),
            Card::default(),
        );
        let labels: Vec<&str> = quants.iter().map(|q| q.label.as_str()).collect();
        assert_eq!(labels, ["Q2_K", "Q4_K_M", "Q8_0", "F16"]);
        assert_eq!(
            quants[1].pull, "hf.co/bartowski/Qwen3-8B-GGUF:Q4_K_M",
            "the pull name is Ollama's documented Hugging Face form"
        );
        assert!(
            quants[1].preferred,
            "Q4_K_M unless there is a reason not to"
        );
        assert!(!quants[0].preferred);
    }

    #[test]
    fn a_repository_with_no_gguf_offers_nothing_rather_than_something_broken() {
        let body = json!({"siblings": [{"rfilename": "config.json"}]});
        assert!(parse_quants("x/y", &body, Machine::default(), Card::default()).is_empty());
        assert!(parse_quants("x/y", &json!({}), Machine::default(), Card::default()).is_empty());
    }

    #[test]
    fn a_name_that_is_not_a_repository_is_refused_without_a_request() {
        assert!(quants("qwen3", Machine::default(), Card::default()).is_err());
        assert!(quants("", Machine::default(), Card::default()).is_err());
    }

    /// The sizes are the whole point of the blobs request: a repository offers a dozen
    /// quantisations between half a gigabyte and thirty, and without them the operator was
    /// being asked to guess which one their machine could run.
    #[test]
    fn a_quantisation_says_what_it_costs_to_download_and_to_run() {
        let body = json!({
            "siblings": [
                {"rfilename": "Qwen3-14B-Q4_K_M.gguf", "size": 9_000_000_000u64},
                {"rfilename": "Qwen3-14B-Q8_0.gguf", "size": 15_700_000_000u64},
            ]
        });
        // A 32 GB machine with a 16 GB card: the Q4 fits on the card, the Q8 fits in
        // memory but not on the card, which is exactly the distinction worth drawing.
        let machine = Machine {
            ram_total_gb: 32.0,
            vram_gb: Some(16.0),
        };
        let quants = parse_quants("x/Qwen3-14B-GGUF", &body, machine, Card::default());
        assert_eq!(quants[0].bytes, Some(9_000_000_000));
        assert_eq!(quants[0].fits, Some(true));
        assert_eq!(quants[0].fits_on_gpu, Some(true));
        assert_eq!(quants[1].fits, Some(true));
        assert_eq!(
            quants[1].fits_on_gpu,
            Some(false),
            "15.7 GB of weights does not fit in 14.4 GB of usable card"
        );
    }

    /// The second half of the question, which this picker used to leave out: a
    /// quantisation that fits is not thereby one worth running, and what decides that is
    /// the window it leaves once the weights are paid for.
    #[test]
    fn a_quantisation_says_how_much_room_it_leaves_to_read() {
        let body = json!({
            "siblings": [
                {"rfilename": "Qwen3-14B-Q4_K_M.gguf", "size": 9_000_000_000u64},
                {"rfilename": "Qwen3-14B-Q6_K.gguf", "size": 12_500_000_000u64},
            ]
        });
        let machine = Machine {
            ram_total_gb: 32.0,
            vram_gb: Some(16.0),
        };
        let quants = parse_quants("x/Qwen3-14B-GGUF", &body, machine, Card::default());

        let roomy = &quants[0];
        assert_eq!(roomy.context, Some(fit::CTX_BASELINE));
        assert!(
            roomy.kv_gb.unwrap() > 1.0,
            "a 14B's cache at 16K is gigabytes, which is the term the old fifth missed: {roomy:?}"
        );
        assert!(
            roomy.needs_gb.unwrap() > 9.0 + roomy.kv_gb.unwrap(),
            "and the memory figure includes it"
        );

        // The bigger file still fits the card, but only with a shorter window -- and the
        // picker now says which, instead of saying "fits" and leaving it there.
        let tight = &quants[1];
        assert_eq!(tight.fits_on_gpu, Some(true));
        assert!(
            tight.context < roomy.context,
            "12.5 GB of weights leaves less room than 9 GB: {tight:?}"
        );
    }

    /// A repository whose name never said how big the model is gets the old rule of thumb
    /// for the memory and no window figure at all -- a context derived from no parameter
    /// count would be arithmetic over an invented number.
    #[test]
    fn a_model_that_never_said_its_size_gets_no_window_figure() {
        let body = json!({"siblings": [{"rfilename": "m-Q4_K_M.gguf", "size": 4_000_000_000u64}]});
        let quants = parse_quants(
            "someone/mystery-gguf",
            &body,
            Machine::default(),
            Card::default(),
        );
        assert_eq!(quants[0].context, None);
        assert_eq!(quants[0].kv_gb, None);
        assert_eq!(
            quants[0].needs_gb,
            Some(memory_needed_gb(4_000_000_000)),
            "the file-size rule of thumb still answers the first half"
        );
    }

    /// A repository that does not report sizes leaves every figure absent rather than
    /// estimated from nothing -- the same rule the rest of this module follows.
    #[test]
    fn a_quantisation_with_no_reported_size_claims_nothing() {
        let body = json!({"siblings": [{"rfilename": "model-Q4_K_M.gguf"}]});
        let quants = parse_quants(
            "x/y",
            &body,
            Machine {
                ram_total_gb: 64.0,
                vram_gb: Some(24.0),
            },
            Card::default(),
        );
        assert_eq!(quants[0].bytes, None);
        assert_eq!(quants[0].needs_gb, None);
        assert_eq!(quants[0].fits, None);
        assert_eq!(quants[0].fits_on_gpu, None);
    }

    /// No dedicated card is not the same answer as "it does not fit on the card".
    #[test]
    fn a_machine_with_no_card_says_nothing_about_the_card() {
        let body = json!({"siblings": [{"rfilename": "m-Q4_K_M.gguf", "size": 1_000_000_000u64}]});
        let quants = parse_quants(
            "x/y",
            &body,
            Machine {
                ram_total_gb: 16.0,
                vram_gb: None,
            },
            Card::default(),
        );
        assert_eq!(quants[0].fits, Some(true));
        assert_eq!(quants[0].fits_on_gpu, None);
    }

    #[test]
    fn a_mixture_of_experts_is_costed_on_what_a_token_routes_through() {
        assert_eq!(parameters_billions("Qwen/Qwen3-8B-GGUF"), Some((8.0, 8.0)));
        assert_eq!(
            parameters_billions("Qwen/Qwen3-30B-A3B-GGUF"),
            Some((30.0, 3.0)),
            "the A figure is the model naming its own active count"
        );
        assert_eq!(
            parameters_billions("TheBloke/Mixtral-8x7B-Instruct-GGUF"),
            Some((56.0, 7.0)),
            "the experts are the feed-forward blocks; the attention is shared"
        );
        assert_eq!(
            parameters_billions("someone/mystery-gguf"),
            None,
            "a name that claims no size is not thereby any size"
        );
    }

    /// `inkling-2-mini` is the name this parser was always going to be tested by, because
    /// the interesting number is not the first digit in it.
    ///
    /// Ollama's tags for Thinking Machines' looped mixture-of-experts are `26b-a5b` and
    /// friends, hung off a name that already contains a `2`. Three things have to go right
    /// at once and all three already do -- this test is here so they keep doing it, because
    /// it is as much luck as design: the `2` carries no `B` and so is not a size; the `26B`
    /// is found before the quantisation suffix; and the `A5B` is read as the active count.
    ///
    /// That last one matters more than it looks. The `a5b` in Ollama's tag is the model's
    /// **loop-effective** active count -- 5.4B, what a token costs once the middle blocks'
    /// three passes are counted -- rather than the 3.4B of weights it routes through. For
    /// sizing a cache the larger figure is the conservative one, so the tag hands over the
    /// right number of the two without AETHER1 having to know anything about looping.
    #[test]
    fn a_version_number_in_the_name_is_not_a_parameter_count() {
        assert_eq!(
            parameters_billions("inkling-2-mini:26b-a5b"),
            Some((26.0, 5.0)),
            "the 2 in the name is not two billion anything"
        );
        assert_eq!(
            parameters_billions("inkling-2-mini:26b-a5b-iq4_NL"),
            Some((26.0, 5.0)),
            "a quantisation suffix comes after the figure that matters"
        );
        assert_eq!(
            parameters_billions("inkling-2-mini:26b-a5b-nvfp4"),
            Some((26.0, 5.0))
        );
        assert_eq!(
            parameters_billions("inkling-2-mini:latest"),
            None,
            "a tag that names no size is not thereby any size -- true of every :latest, \
             and the reason a fit needs /api/show as well as the name"
        );
    }

    /// The tag `ollama pull lfm2.5` actually leaves on the machine says nothing about
    /// routing, and the tag that does says the wrong thing.
    ///
    /// Both halves of this were measured before they were fixed. `lfm2.5:8b` read as a
    /// dense 8B, so a 16K cache was costed at 1.05 GB against the 0.20 GB it really wants;
    /// `lfm2.5:8b-a1b` read as 1.0B active, under-sizing that cache, which is the direction
    /// that gets a model declared to fit and then not fitting. The card says 1.5B
    /// (<https://huggingface.co/LiquidAI/LFM2.5-8B-A1B>) and the card is what wins.
    #[test]
    fn a_published_active_count_beats_what_the_tag_says_or_omits() {
        assert_eq!(
            parameters_billions("lfm2.5:8b"),
            Some((8.0, 1.5)),
            "the tag a plain pull leaves behind carries no routing at all"
        );
        assert_eq!(
            parameters_billions("lfm2.5:8b-a1b-q4_K_M"),
            Some((8.0, 1.5)),
            "a1b is the card's 1.5B rounded down, and rounding an active count down \
             under-sizes the cache"
        );
        assert_eq!(
            parameters_billions("LiquidAI/LFM2.5-8B-A1B-GGUF"),
            Some((8.0, 1.5)),
            "the same model arriving as a Hugging Face repository"
        );
        assert_eq!(
            parameters_billions("lfm2.5:24b-a2b-bf16"),
            Some((24.0, 2.45)),
            "the 24B's card says 2.45B, not the 2B its tag rounds to"
        );
        assert_eq!(
            parameters_billions("lfm2.5:latest"),
            None,
            "a tag that names no size is still not thereby any size -- that one is \
             answered from the /api/show body, in providers::model_size_of"
        );
    }

    /// The table is keyed on a size as well as a family, so a size nobody vetted is
    /// answered by the name rather than handed its sibling's figure.
    #[test]
    fn a_family_in_the_table_does_not_speak_for_sizes_it_was_never_asked_about() {
        assert_eq!(
            parameters_billions("lfm2.5:3b"),
            Some((3.0, 3.0)),
            "no entry for a 3B, so it is read as the name reads"
        );
        assert_eq!(published_active_b("qwen3:30b-a3b", 30.0), None);
        assert_eq!(
            published_active_b("lfm2.5:8b", 8.3),
            Some(1.5),
            "the figure an /api/show body reports as the total"
        );
    }

    /// Overhead is a fifth on top, with a floor -- a fifth of a small file is not enough
    /// room for a context window and a runtime.
    #[test]
    fn the_memory_estimate_has_a_floor_as_well_as_a_fraction() {
        assert!((memory_needed_gb(10_000_000_000) - 12.0).abs() < 0.01);
        // 0.4 GB of weights: a fifth is 80 MB, which is not the answer.
        assert!((memory_needed_gb(400_000_000) - 1.4).abs() < 0.01);
    }
}
