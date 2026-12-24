//! What a model costs to run, and how much room that leaves it to read.
//!
//! ## The two answers that were one question
//!
//! Until now AETHER1 decided those separately. `hf::memory_needed_gb` took the size of a
//! GGUF file, added a fifth with a one-gigabyte floor, and called that what the model
//! needs. `providers::local_context_window` clamped whatever the model reported to a fixed
//! ceiling of 16K. Neither knew about the other, and the fifth was doing the work of a
//! term that is not a fifth of anything: the KV cache is linear in the context length and
//! in the model's *active* parameter count, and at 16K on a 30B it is gigabytes.
//!
//! So a quantisation that "fits" could fit only with a context too small to be useful, or
//! be declared to fit and then not fit once the window was opened. #249 is what that looks
//! like from the operator's chair: a 27B at IQ2_XS, about 8GB of weights, on a 16GB card,
//! with a context sized from *system RAM* -- the KV cache did not fit, Ollama put layers on
//! the processor, and a greeting took 167 seconds. The post-mortem's conclusion was that
//! RAM "was the wrong question twice over: it is not what runs out (VRAM is), and even VRAM
//! cannot settle it without the model's size". This module is that conclusion as
//! arithmetic.
//!
//! One function answers both halves: given a card and a model, `plan` returns the memory it
//! needs **and** the context that leaves. The picker shows the pair, and the per-request
//! `num_ctx` is the same number the picker promised.
//!
//! ## The whole machine, not the larger half of it
//!
//! For its first year this module answered "does it fit" with `needs <= ram.max(vram)` --
//! the *larger* of the two pools, never the two together. That is a question no server asks.
//! Every local engine AETHER1 drives keeps on the card what fits there and runs the rest
//! from system memory, so a model bigger than the card is slower, not impossible.
//!
//! What it cost is measurable rather than hypothetical. A 16GB card beside 16GB of RAM is
//! 14.4 + 11.2 = 25.6GB of spendable memory, and the old form refused anything over 14.4 --
//! including, on 2026-12-20, a model the operator's own engine had just *planned* on that
//! machine, at a 128K window, with pictures on. `fits` was false and `context` was `None`
//! for something already proven to run. So `Placement` replaces the bool's two answers with
//! three, and `fits` is now a sum.
//!
//! The honesty this buys has to be paid for in the other direction too: `Shared` says it
//! runs, not that it runs well, and `speed_estimate` still answers `None` for anything not
//! wholly on the card. "It will run, slower, and I will not pretend to know how much" is a
//! true sentence. "It does not fit" was not.
//!
//! ## A baseline window, not a hard limit
//!
//! The same mistake in the other dimension: `CTX_CEILING` was one number standing for two
//! facts -- how much window is worth asking for, and how much the *server* will hold without
//! reloading the model. Those belong to different owners. 16K is right for Ollama, which
//! keys a loaded instance on its options, and wrong for an engine that takes its context per
//! launch and defaults to 128K. So the constant is now `CTX_BASELINE`, the ladder reaches
//! past it, and `ContextPolicy` is how an engine says it can hold more. `plan` is unchanged
//! for everyone who does not ask.
//!
//! ## Why it is all pure
//!
//! Every figure here is arithmetic over tables with no I/O, for the reason `hf::Machine`
//! already gives: the sizing has to be testable without a graphics card, and CI has
//! neither a card nor a model server. What the machine *is* arrives from `gpu.rs` and what
//! the model is arrives from `/api/show`; this module only does sums on them.
//!
//! ## What it will not claim
//!
//! Tokens per second for a model partly on the processor. The speed of a partial offload is
//! bound by the slowest part of the path and that is not predictable from a specification
//! sheet, so `speed_estimate` answers `None` the moment the whole thing does not fit on the
//! card, rather than printing an encouraging number that the machine will then disprove.
//! Where AETHER1 has measured a model's real speed, that measurement is the better answer
//! and this is only the fallback for a model not yet downloaded.

/// How much room a model wants beyond its weights and its context: the runtime's own
/// working set, the compute buffers, and the fragmentation that stops a card that is
/// exactly full from being usable.
///
/// A flat figure rather than a fraction, because it is a property of the runtime rather
/// than of the model: a 1B and a 70B both allocate roughly this much to run at all.
pub const RUNTIME_BUFFER_GB: f64 = 0.6;

/// The smallest context worth opening a conversation with.
///
/// Matches `providers::LOCAL_CTX_FLOOR`, and deliberately: a model that cannot be given
/// this much is a model that will forget the top of the question, and the honest answer is
/// to say it does not fit rather than to serve a window nobody can use. The two constants
/// are asserted equal in `providers`' own tests.
pub const CTX_FLOOR: u32 = 8_192;

/// The window AETHER1 asks a local model for unless something says it may ask for more.
///
/// **A baseline, not a ceiling** -- it was `CTX_CEILING` until the engines stopped agreeing
/// about what a ceiling meant. 16K is comfortably more than a persona, a tool round and the
/// history AETHER1 sends, so it is the right thing to start a basic machine on, and it is
/// what Ollama gets because Ollama keys a loaded instance on its options and a different
/// window is a second copy of the model. It is not a statement that no engine can do better:
/// Strata plans a 128K window by itself and takes its context per launch, so capping it here
/// would cut a window eight-fold for a reason that belongs to a different server.
///
/// So this is where the ladder starts, and `ContextPolicy` is how an engine that can hold
/// more says so. Matches `providers::LOCAL_CTX_BASELINE`, asserted in that module's tests.
pub const CTX_BASELINE: u32 = 16_384;

/// The context sizes to consider, largest first.
///
/// A ladder rather than a continuous figure because Ollama keys a loaded instance partly on
/// its context size: two nearby values are two model loads, and a window that drifts with
/// the conversation is the second-copy trap `providers` documents. Rungs are far enough
/// apart that the answer is stable for a given model on a given card.
///
/// The three rungs above `CTX_BASELINE` are only reachable through a `ContextPolicy` that
/// allows them *and* a machine with the memory for them -- `plan` alone never climbs past
/// the baseline, so no existing caller's answer moves.
const CTX_LADDER: [u32; 7] = [131_072, 65_536, 32_768, 16_384, 12_288, 10_240, 8_192];

/// How large a window the engine behind this plan will accept.
///
/// The per-engine half of the sizing question. Memory decides what fits; this decides what
/// is worth asking for, and the two are different questions with different owners: the card
/// belongs to the machine, the reload behaviour belongs to the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ContextPolicy {
    /// Stop at `CTX_BASELINE`, because nothing said otherwise. What a server that reports no
    /// limit of its own gets.
    #[default]
    Baseline,
    /// Hold up to this many tokens -- a figure something *reported*, never one guessed here.
    /// Still bounded by what the machine has room for, which is the whole reason the two are
    /// separate: a policy says what is worth asking for and the memory says what is possible.
    ///
    /// Below `CTX_FLOOR` it is raised to the floor, matching `local_context_window`, which
    /// has always served the floor to a model that reports something tiny and let the picker
    /// explain. Above the baseline it is the per-engine lift: an engine that takes its
    /// context per launch, and reports 128K, is asking for 128K and not for 16K.
    UpTo(u32),
}

impl ContextPolicy {
    /// The largest rung this policy permits, before memory is consulted.
    fn cap(self) -> u32 {
        match self {
            ContextPolicy::Baseline => CTX_BASELINE,
            ContextPolicy::UpTo(tokens) => tokens.max(CTX_FLOOR),
        }
    }
}

/// Bytes per parameter, by quantisation label.
///
/// The figures are the effective file-size-per-parameter of each GGUF scheme rather than
/// its nominal bit width: `Q4_K_M` is not four bits a parameter, because the K-quants keep
/// some tensors at higher precision and every GGUF carries embeddings that are not
/// quantised as far as the body. These are what the files on the hub actually weigh.
///
/// ## The block-scaled formats, and why `NVFP4` is not the 4.5 bits it looks like
///
/// `MXFP4`, `MXFP8` and `NVFP4` are not GGUF schemes at all -- they are the precisions
/// models are increasingly *trained and shipped* in, and a model that arrives already in
/// one of them is never converted, so its label reaches here instead of a `Q` label. Two of
/// the three follow from their block layout:
///
///   * `MXFP4`: four-bit elements with one eight-bit exponent scale per block of 32, so
///     4 + 8/32 = 4.25 bits, which is 0.53 bytes.
///   * `MXFP8`: eight-bit elements, same scale per block of 32, so 8.25 bits, 1.03 bytes.
///
/// `NVFP4`'s block layout says 4 + 8/16 = 4.5 bits, or 0.56 bytes -- and the figure here is
/// **0.76 instead, measured rather than derived**. The reason is that nobody ships a model
/// that is only NVFP4. The recipe both NVIDIA and Thinking Machines use puts the body in
/// NVFP4 and keeps a tail of layers at eight bits, and the checkpoint carries *one* label
/// for the mixture, which is the label that arrives here. Inkling 2 Mini is the worked
/// example and the only one so far: 26.4B parameters, twenty layers NVFP4 and four MXFP8,
/// shipping at 20GB. That is 0.76 bytes a parameter, where the derived figure would have
/// promised 14.9GB and been wrong by five gigabytes in the direction that #249 made
/// expensive -- a model declared to fit, loaded, and then not fitting.
///
/// So this row is deliberately the conservative one, and it is a judgement rather than an
/// arithmetic certainty: **if a genuinely pure-NVFP4 model ever ships, this figure will
/// refuse it on a card it would have fitted, and should be split in two at that point.**
/// Erring large refuses a model that would have run; erring small is #249. Of the two, this
/// module has already chosen.
const QUANT_BPP: &[(&str, f64)] = &[
    ("Q2_K", 0.40),
    ("IQ2", 0.36),
    ("Q3_K_S", 0.46),
    ("Q3_K_M", 0.51),
    ("Q3_K_L", 0.55),
    ("Q3_K", 0.51),
    ("IQ3", 0.44),
    ("Q4_0", 0.59),
    ("Q4_1", 0.65),
    ("Q4_K_S", 0.58),
    ("Q4_K_M", 0.62),
    ("Q4_K", 0.62),
    ("IQ4", 0.56),
    ("Q5_0", 0.71),
    ("Q5_1", 0.77),
    ("Q5_K_S", 0.71),
    ("Q5_K_M", 0.73),
    ("Q5_K", 0.73),
    ("Q6_K", 0.84),
    ("Q8_0", 1.09),
    // Shipped precisions rather than conversions. See the note above: `MXFP4` and `MXFP8`
    // are their block layouts, `NVFP4` is measured off the one checkpoint that exists.
    ("MXFP4", 0.53),
    ("MXFP8", 1.03),
    ("NVFP4", 0.76),
    ("BF16", 2.0),
    ("FP16", 2.0),
    ("F16", 2.0),
    ("F32", 4.0),
];

/// Bytes per parameter for one quantisation label, or `None` for a label not recognised.
///
/// Longest match first: `Q4_K_M` must not be answered by the `Q4_K` row, and `Q3_K_L` must
/// not be answered by `Q3_K`. Returns `None` rather than a default, because a quantisation
/// nobody here knows is a quantisation whose size should be read off the file instead.
pub fn bytes_per_param(label: &str) -> Option<f64> {
    let upper = label.trim().to_uppercase();
    QUANT_BPP
        .iter()
        .filter(|(name, _)| upper.starts_with(name))
        .max_by_key(|(name, _)| name.len())
        .map(|(_, bpp)| *bpp)
}

/// Gigabytes of KV cache per billion active parameters per token.
///
/// Quoted for an eight-bit cache, which is what Ollama keeps unless it is told otherwise
/// and AETHER1 never tells it otherwise -- so there is one coefficient here rather than a
/// cache-precision parameter nothing would ever pass. A four-bit cache would halve this and
/// a sixteen-bit one would double it; if AETHER1 ever drives that setting, this is the
/// figure to scale.
///
/// Empirical, and necessarily so: the exact cost depends on the layer count, the head count
/// and the head dimension, none of which a repository listing reports and only some of
/// which `/api/show` does. This is the coefficient that lands closest across the GGUF
/// models people actually run, and it is used for the question being asked -- "is there
/// room for this window" -- not to predict an allocation to the megabyte.
const KV_GB_PER_B_PER_TOKEN: f64 = 0.000_008;

/// What the KV cache costs, in gigabytes, at one context length.
///
/// **Active** parameters, not total. A mixture-of-experts model routes each token through a
/// fraction of its weights, and its cache is sized by that fraction: `Qwen3-30B-A3B` caches
/// like a 3B and not like a 30B, which is the whole reason it is worth running on a small
/// card. Costing it at 30B would refuse a model that fits comfortably.
pub fn kv_gb(active_params_b: f64, context: u32) -> f64 {
    if active_params_b <= 0.0 {
        return 0.0;
    }
    KV_GB_PER_B_PER_TOKEN * active_params_b * f64::from(context)
}

/// A model, as much of it as a fit needs to know.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Model {
    /// What the weights weigh, in gigabytes. From the file size where there is one, and
    /// from the parameter count times the quantisation where there is not.
    pub weights_gb: f64,
    /// Parameters routed per token, in billions -- the figure the KV cache is sized by.
    /// Equal to the total for a dense model.
    pub active_params_b: f64,
    /// What the weights a token actually reads weigh, in gigabytes -- the figure a decode
    /// rate is divided by. Equal to `weights_gb` for a dense model.
    ///
    /// A third field rather than a ratio worked out at each use, because the two things it
    /// is derived from are not both present at every construction site: a GGUF listing
    /// reports a file size, an `/api/show` body reports a parameter count and a
    /// quantisation, and only the constructors see both halves at once. Working it out
    /// afterwards was the bug in `speed_estimate` -- there was nothing to work it out from,
    /// so the total stood in for it.
    pub active_weights_gb: f64,
}

impl Model {
    /// A model from a GGUF's size on disk, its total parameter count and its active one.
    ///
    /// The file size is the whole model, so the share of it a token reads is the share of
    /// the parameters a token routes through. A total of zero -- which no real listing
    /// reports -- leaves the active weights equal to the whole, the dense reading, rather
    /// than dividing by it.
    pub fn from_file(bytes: u64, total_params_b: f64, active_params_b: f64) -> Model {
        let weights_gb = bytes as f64 / 1_000_000_000.0;
        let active_weights_gb = if total_params_b > 0.0 {
            weights_gb * (active_params_b / total_params_b).clamp(0.0, 1.0)
        } else {
            weights_gb
        };
        Model {
            weights_gb,
            active_params_b,
            active_weights_gb,
        }
    }

    /// A model from a parameter count and a quantisation, for a file whose size nobody
    /// reported. `None` when the quantisation is not one of the known ones, because a
    /// weight estimated from an unknown bytes-per-parameter is a number made up twice.
    pub fn from_quant(total_params_b: f64, active_params_b: f64, quant: &str) -> Option<Model> {
        let bpp = bytes_per_param(quant)?;
        Some(Model {
            weights_gb: total_params_b * bpp,
            active_params_b,
            active_weights_gb: active_params_b.min(total_params_b) * bpp,
        })
    }
}

/// What this machine has to judge a model against.
///
/// Passed in rather than probed here so the sizing is a pure function of two numbers and
/// can be tested without a machine. The two fractions are the ones `setup::models_for` and
/// `hf` already used, and for the reasons stated there: the operating system and the HUD
/// are already resident in RAM, and a card is holding the compositor's framebuffers and the
/// HUD's own scene.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Machine {
    pub ram_total_gb: f64,
    pub vram_gb: Option<f64>,
}

impl Machine {
    pub fn usable_ram(&self) -> f64 {
        self.ram_total_gb * 0.7
    }

    pub fn usable_vram(&self) -> Option<f64> {
        self.vram_gb.filter(|gb| *gb > 0.0).map(|gb| gb * 0.9)
    }
}

/// What running one model on one machine costs, and what it leaves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plan {
    /// Total memory the model occupies at `context`: weights, cache and runtime.
    pub needs_gb: f64,
    /// The weights alone.
    pub weights_gb: f64,
    /// The share of those weights a token reads -- see `Model::active_weights_gb`.
    pub active_weights_gb: f64,
    /// The cache at `context`.
    pub kv_gb: f64,
    /// The context this machine has room for, from `CTX_LADDER`.
    ///
    /// `None` when there is not room for `CTX_FLOOR`, which is the honest answer and not
    /// the same as a small number: a window below the floor is one the model will overflow
    /// on the first real question.
    pub context: Option<u32>,
    /// Whether the whole of it fits on the graphics card. `None` when there is no card to
    /// speak of -- which is not the same sentence as "it does not fit".
    pub on_gpu: Option<bool>,
    /// Whether this machine has the memory for it at all, card or no card.
    pub fits: bool,
    /// Where it would run: the card, the card and system memory together, or nowhere here.
    pub placement: Placement,
}

/// Where a model would actually live on this machine.
///
/// The three-way answer `fits` could not give. A model larger than the card is not thereby
/// a model this machine cannot run: every local server AETHER1 drives will keep what fits
/// on the card and run the rest from system memory, so the question is not "which pool is
/// big enough" but "is there enough memory here in total". Asking it the old way is how a
/// 22GB model was refused outright on a machine holding 14.4GB of card *and* 11.2GB of
/// spendable RAM -- 25.6GB between them, and a server that would have split it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    /// Weights, cache and runtime all on the card. The only case with a speed estimate.
    OnCard,
    /// There is a card, it does not hold the whole model, and the two pools together do.
    /// It runs, and it runs slower than the card alone by an amount no specification sheet
    /// predicts.
    Shared,
    /// No card worth the name, and system memory holds it. Distinguished from `Shared`
    /// because "the card takes part of it" and "there is no card" are different sentences
    /// and an operator reading one when the other is true has been told something false.
    InMemory,
    /// Not the card, not system memory, not the two together.
    Beyond,
}

/// What a model costs here, and the largest window it leaves room for.
///
/// The order matters and is the point of the module: the context is chosen *after* the
/// weights are paid for, out of what is left, rather than being a constant the weights are
/// then expected to fit around. That is the inversion #249 got backwards.
pub fn plan(model: Model, machine: Machine) -> Plan {
    plan_with(model, machine, ContextPolicy::Baseline)
}

/// `plan`, for an engine that will hold a window larger than the baseline.
///
/// The memory arithmetic is identical; only how far up the ladder it is allowed to look
/// changes. Keeping it a separate entry point rather than a field on `Machine` is the point:
/// what a machine *has* and what a server will *accept* are different facts from different
/// places, and the bug being fixed here came from one number standing in for both.
pub fn plan_with(model: Model, machine: Machine, policy: ContextPolicy) -> Plan {
    /* Whether it can be on the card at all is settled first, at the smallest window worth
    opening: a model that cannot hold the floor on the card will not hold anything on it,
    and asking the question at the baseline would answer "no card" for a model that fits
    perfectly well with a shorter window. */
    let at_floor = model.weights_gb + kv_gb(model.active_params_b, CTX_FLOOR) + RUNTIME_BUFFER_GB;
    let on_gpu = machine.usable_vram().map(|vram| at_floor <= vram);

    /* What this machine can spend on one model, counting both pools, because a server that
    cannot fit a model on the card does not give up -- it keeps what fits there and runs the
    rest from system memory. With no card the sum is just the RAM, so this is one formula
    and not a special case. */
    let capacity = machine.usable_vram().unwrap_or(0.0) + machine.usable_ram();

    /* And the window comes out of the memory it is going to live in: the card when the whole
    model is on the card, otherwise the pair of them, since a split model's cache is split
    with it. Quoting system memory alone here was the other half of the same mistake -- it
    read a 16GB card as nothing at all the moment one gigabyte of the model spilled. */
    let room = match (on_gpu, machine.usable_vram()) {
        (Some(true), Some(vram)) => vram,
        _ => capacity,
    };
    let context = context_that_fits(model, room, policy);

    // The memory figure is quoted at the window that will actually be opened. Where none
    // fits, quote it at the floor -- the honest "this is what it would need" to put beside
    // "and there is not room for it".
    let kv = kv_gb(model.active_params_b, context.unwrap_or(CTX_FLOOR));
    let needs = model.weights_gb + kv + RUNTIME_BUFFER_GB;
    let fits = needs <= capacity;
    Plan {
        needs_gb: needs,
        weights_gb: model.weights_gb,
        active_weights_gb: model.active_weights_gb,
        kv_gb: kv,
        context,
        on_gpu,
        fits,
        placement: match (fits, on_gpu) {
            (false, _) => Placement::Beyond,
            (true, Some(true)) => Placement::OnCard,
            (true, Some(false)) => Placement::Shared,
            (true, None) => Placement::InMemory,
        },
    }
}

/// The largest rung this policy permits whose weights, cache and runtime fit in `room_gb`.
pub fn context_that_fits(model: Model, room_gb: f64, policy: ContextPolicy) -> Option<u32> {
    let cap = policy.cap();
    CTX_LADDER
        .into_iter()
        .filter(|rung| *rung <= cap)
        .find(|rung| {
            model.weights_gb + kv_gb(model.active_params_b, *rung) + RUNTIME_BUFFER_GB <= room_gb
        })
}

/// What happens to what is already on the card when this model is loaded.
///
/// The sentence a picker that only knows arithmetic cannot write. AETHER1 asks the server
/// what it has resident (`providers::loaded_models` and the memory figure beside it), so it
/// can say not merely "this fits" but "this fits *as well*" -- or warn that loading it will
/// turn out the model the operator is mid-conversation with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Residency {
    /// Nothing is loaded, or there is no card to be loaded onto.
    Alone,
    /// It fits in what is left after what is already there.
    Alongside,
    /// It fits on the card, but only once the server has turned something else out.
    Evicts,
    /// It does not fit on the card even with the card to itself.
    TooBig,
}

/// Which of those four this is.
///
/// `resident_gb` is what the server reports it is already holding in video memory. Zero, or
/// a machine with no card, is `Alone`.
pub fn residency(plan: &Plan, machine: Machine, resident_gb: f64) -> Residency {
    let Some(vram) = machine.usable_vram() else {
        return Residency::Alone;
    };
    if plan.on_gpu != Some(true) || plan.needs_gb > vram {
        return Residency::TooBig;
    }
    if resident_gb <= 0.0 {
        return Residency::Alone;
    }
    if plan.needs_gb <= vram - resident_gb {
        Residency::Alongside
    } else {
        Residency::Evicts
    }
}

/// Memory bandwidth in gigabytes a second, by what the driver calls the card.
///
/// Bandwidth rather than core count, because generating a token reads every active weight
/// once: on everything AETHER1 runs, decode is bound by how fast the weights can be moved
/// and not by how fast they can be multiplied. The entries are the manufacturers' own
/// figures.
const BANDWIDTH: &[(&str, f64)] = &[
    // AMD, desktop
    ("9070 XT", 624.0),
    ("9070", 488.0),
    ("9060 XT", 322.0),
    ("7900 XTX", 960.0),
    ("7900 XT", 800.0),
    ("7900 GRE", 576.0),
    ("7800 XT", 624.0),
    ("7700 XT", 432.0),
    ("7600", 288.0),
    ("6950 XT", 576.0),
    ("6900 XT", 512.0),
    ("6800 XT", 512.0),
    ("6800", 512.0),
    ("6700 XT", 384.0),
    ("6600 XT", 256.0),
    ("6600", 224.0),
    // NVIDIA, desktop and mobile
    ("5090", 1792.0),
    ("5080", 960.0),
    ("5070 TI", 896.0),
    ("5070", 672.0),
    ("5060 TI", 448.0),
    ("5060", 256.0),
    ("4090", 1008.0),
    ("4080 SUPER", 736.0),
    ("4080", 717.0),
    ("4070 TI SUPER", 672.0),
    ("4070 TI", 504.0),
    ("4070", 504.0),
    ("4060 TI", 288.0),
    ("4060", 272.0),
    ("3090 TI", 1008.0),
    ("3090", 936.0),
    ("3080 TI", 912.0),
    ("3080", 760.0),
    ("3070 TI", 608.0),
    ("3070", 448.0),
    ("3060 TI", 448.0),
    ("3060", 360.0),
    ("3050", 224.0),
    ("2080 TI", 616.0),
    ("2080", 448.0),
    ("2070", 448.0),
    ("2060", 336.0),
    ("1660 TI", 288.0),
    ("1660", 192.0),
    ("1650", 128.0),
    ("1050 TI", 112.0),
    ("1050", 112.0),
];

/// How fast a card can move its own memory, or `None` for a card not in the table.
///
/// Matched longest-first so that `1050 Ti` is not answered by the `1050` row and
/// `4070 Ti Super` is not answered by `4070 Ti`.
pub fn bandwidth_gbs(gpu_name: &str) -> Option<f64> {
    let upper = gpu_name.to_uppercase();
    BANDWIDTH
        .iter()
        .filter(|(name, _)| upper.contains(name))
        .max_by_key(|(name, _)| name.len())
        .map(|(_, gbs)| *gbs)
}

/// Roughly how many tokens a second this model will generate on this card.
///
/// Decode reads the active weights once per token, so the ceiling is bandwidth divided by
/// the bytes that have to be read, derated for the fact that nothing reaches its ceiling.
///
/// **The bytes read are `active_weights_gb`, not `weights_gb`**, and until a token-routing
/// model was sized here the two were the same number so the difference never showed. They
/// are not the same for a mixture of experts, and the gap is the whole size of it: a
/// 8.3B-A1.5B at Q4_K_M weighs about 5.2 GB and reads about 0.9 GB a token, so dividing by
/// the total under-predicted it almost six-fold. The comment above this function said
/// "active" for as long as the line below said `weights_gb`, which is the kind of
/// disagreement only a model with routing ever makes visible.
///
/// **`None` the moment the model does not fit on the card**, and that refusal is the honest
/// half of this function. A partial offload is bound by the processor and the bus rather
/// than by the card, and no arithmetic over a specification sheet predicts it; a number
/// printed there would be wrong in the direction that matters, which is optimistic. It is
/// also `None` for a card not in the table.
///
/// What this still is not is a measurement. Against the seven models of ZEROTH's 8 GB
/// championship on its own 3070 Ti it over-predicts the dense ones by up to 2.8x, because
/// bandwidth is a ceiling and a real decode loop also waits on attention, on sampling and
/// on the runtime. Where AETHER1 has timed a model's own replies, that figure is the
/// better answer and this is only the fallback for one not downloaded yet.
pub fn speed_estimate(plan: &Plan, gpu_name: &str) -> Option<f64> {
    if plan.on_gpu != Some(true) {
        return None;
    }
    let gbs = bandwidth_gbs(gpu_name)?;
    if plan.active_weights_gb <= 0.0 {
        return None;
    }
    // 0.75: the share of theoretical bandwidth a real decode loop reaches. Deliberately
    // conservative -- an estimate that disappoints is a worse answer than one that is
    // beaten.
    Some(gbs * 0.75 / plan.active_weights_gb)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The desktop in the brief: a 6800 XT with 16GB, which is 14.4 usable.
    fn desktop() -> Machine {
        Machine {
            ram_total_gb: 32.0,
            vram_gb: Some(16.0),
        }
    }

    /// The laptop in the brief: a GTX 1050 Ti Mobile with 4GB, which is 3.6 usable.
    fn laptop() -> Machine {
        Machine {
            ram_total_gb: 16.0,
            vram_gb: Some(4.0),
        }
    }

    /// His desktop as it actually is: 16GB of RAM on one stick, beside the 16GB card.
    /// 11.2 usable RAM, 14.4 usable VRAM, 25.6 between them.
    fn his_desktop() -> Machine {
        Machine {
            ram_total_gb: 16.0,
            vram_gb: Some(16.0),
        }
    }

    #[test]
    fn a_model_bigger_than_the_card_runs_across_both_pools_instead_of_being_refused() {
        /* Measured, not invented. On 2026-12-20 Strata planned Qwen4-35B-A3B Compact on this
        exact machine -- 15.26GB on the card, a 128K window, pictures on -- and printed no
        warning. The old arithmetic answered `fits: false, context: None` for it, because
        15.26 is past the 14.4GB card and it never looked at the 11.2GB beside it. */
        let compact = Model {
            weights_gb: 15.26,
            active_params_b: 3.0,
            // 3B routed of 35B total, so a token reads about a twelfth of the pack.
            active_weights_gb: 15.26 * 3.0 / 35.0,
        };
        let plan = plan(compact, his_desktop());

        assert!(
            plan.fits,
            "25.6GB of memory between the two pools holds a 15.26GB model"
        );
        assert_eq!(
            plan.placement,
            Placement::Shared,
            "the card takes what it can and RAM holds the rest"
        );
        assert_eq!(
            plan.on_gpu,
            Some(false),
            "and it is still honest that the card does not hold all of it"
        );
        assert!(
            plan.context.is_some(),
            "a model that runs gets a window: {:?}",
            plan.context
        );
        assert_eq!(
            speed_estimate(&plan, "AMD Radeon RX 6800 XT"),
            None,
            "a split model's speed is not predictable from a specification sheet, and \
             saying so stays the honest half of this module"
        );
    }

    #[test]
    fn the_old_larger_of_the_two_pools_rule_is_gone() {
        // The regression test for the shape of the bug rather than one instance of it: a
        // model that fits neither pool alone but fits the pair. `max()` refused these.
        let model = Model {
            weights_gb: 20.0,
            active_params_b: 3.0,
            active_weights_gb: 2.0,
        };
        let machine = his_desktop();
        assert!(model.weights_gb > machine.usable_vram().unwrap());
        assert!(model.weights_gb > machine.usable_ram());
        assert!(plan(model, machine).fits, "20GB is under 25.6GB");
    }

    #[test]
    fn with_no_card_the_two_pools_are_one_pool_and_nothing_changed() {
        // The sum must not quietly invent memory on a machine that has only RAM: the old
        // answer and the new one have to agree here, or this change moved more than it said.
        let cpu_only = Machine {
            ram_total_gb: 16.0,
            vram_gb: None,
        };
        let model = Model {
            weights_gb: 9.0,
            active_params_b: 7.0,
            active_weights_gb: 9.0,
        };
        let plan = plan(model, cpu_only);
        assert_eq!(
            plan.on_gpu, None,
            "there is no card to have an opinion about"
        );
        assert_eq!(
            plan.placement,
            Placement::InMemory,
            "not Shared -- nothing is being shared with anything"
        );
        assert_eq!(
            plan.fits,
            plan.needs_gb <= cpu_only.usable_ram(),
            "with no card, fitting is still exactly fitting in RAM"
        );

        let past_it = Model {
            weights_gb: 20.0,
            active_params_b: 7.0,
            active_weights_gb: 20.0,
        };
        let refused = plan_with(past_it, cpu_only, ContextPolicy::Baseline);
        assert!(!refused.fits, "20GB is past 11.2GB and no card makes it up");
        assert_eq!(refused.placement, Placement::Beyond);
    }

    #[test]
    fn the_baseline_holds_for_the_engine_that_needs_it_and_lifts_for_the_one_that_does_not() {
        /* The per-engine half. A 3B active model on a 32GB card has room for far more than
        16K; whether it should be asked for is the server's business, not the card's. */
        let small = Model {
            weights_gb: 4.0,
            active_params_b: 3.0,
            active_weights_gb: 4.0,
        };
        let roomy = Machine {
            ram_total_gb: 64.0,
            vram_gb: Some(32.0),
        };

        assert_eq!(
            plan(small, roomy).context,
            Some(CTX_BASELINE),
            "the default stops at the baseline, which is what keeps #249 fixed for Ollama"
        );

        let generous = plan_with(small, roomy, ContextPolicy::UpTo(131_072));
        assert!(
            generous.context.unwrap() > CTX_BASELINE,
            "an engine that takes its context per launch is not capped at 16K: {:?}",
            generous.context
        );

        assert_eq!(
            plan_with(small, roomy, ContextPolicy::UpTo(32_768)).context,
            Some(32_768),
            "and an engine that reported a limit gets that limit, not the ladder's top"
        );
    }

    #[test]
    fn a_policy_that_allows_more_than_the_memory_holds_still_loses_to_the_memory() {
        // The policy says what is worth asking for; the machine says what is possible, and
        // the machine wins. Letting the policy through would be #249 by a new door.
        let big = Model {
            weights_gb: 13.0,
            active_params_b: 30.0,
            active_weights_gb: 13.0,
        };
        let plan = plan_with(big, his_desktop(), ContextPolicy::UpTo(131_072));
        let chosen = plan.context.expect("13GB of weights runs on this machine");
        assert!(
            chosen < 131_072,
            "a 30B-active cache at 128K is over 31GB on its own: {chosen}"
        );
        // What it settles on is whatever the memory allows, which is the point: the policy
        // opened the door and the arithmetic chose the rung.
        assert!(
            big.weights_gb + kv_gb(big.active_params_b, chosen) + RUNTIME_BUFFER_GB
                <= his_desktop().usable_vram().unwrap() + his_desktop().usable_ram(),
            "the rung it chose fits the memory it has: {chosen}"
        );
    }

    /// Decode reads the weights a token routes through, so a mixture of experts generates
    /// several times faster than a dense model of the same weight.
    ///
    /// This is the number `speed_estimate` had wrong: it divided by the total, which is the
    /// same figure for a dense model and so never disagreed with its own comment until a
    /// routing model was sized here. LFM2.5-8B-A1B is the worked example -- about 5.2 GB of
    /// weights, about 0.93 GB of them read per token -- and ZEROTH measured 140 tok/s for
    /// it on the 3070 Ti this asserts against, which the old arithmetic under-predicted at
    /// 88 and the new one puts above.
    #[test]
    fn a_mixture_of_experts_is_clocked_on_the_weights_a_token_reads() {
        let card = Machine {
            ram_total_gb: 32.0,
            vram_gb: Some(8.0),
        };
        let moe = Model::from_quant(8.3, 1.5, "Q4_K_M").expect("a known quantisation");
        assert!(
            (moe.weights_gb - 5.146).abs() < 0.01,
            "8.3B at 0.62 bytes a parameter: {moe:?}"
        );
        assert!(
            (moe.active_weights_gb - 0.93).abs() < 0.01,
            "1.5B of it is what a token reads: {moe:?}"
        );

        let dense = Model::from_quant(8.3, 8.3, "Q4_K_M").expect("a known quantisation");
        assert_eq!(
            dense.weights_gb, dense.active_weights_gb,
            "a dense model reads all of itself, which is why this was invisible"
        );

        let moe_plan = plan(moe, card);
        let dense_plan = plan(dense, card);
        assert_eq!(moe_plan.on_gpu, Some(true));
        assert_eq!(dense_plan.on_gpu, Some(true));

        let moe_tps =
            speed_estimate(&moe_plan, "NVIDIA GeForce RTX 3070 Ti").expect("in the table");
        let dense_tps =
            speed_estimate(&dense_plan, "NVIDIA GeForce RTX 3070 Ti").expect("in the table");
        assert!(
            moe_tps > dense_tps * 5.0,
            "routing through a sixth of the weights reads a sixth of the bytes: \
             {moe_tps} against {dense_tps}"
        );
        assert!(
            (moe_tps - 608.0 * 0.75 / 0.93).abs() < 5.0,
            "bandwidth over the active weights, derated: {moe_tps}"
        );
    }

    /// The same model costs a smaller cache than its weight suggests, which is the other
    /// half of why it is worth offering: at a 16K window a 1.5B-active 8B spends 0.20 GB
    /// where a dense 8B spends 1.05 GB.
    #[test]
    fn the_liquid_eight_b_fits_a_sixteen_gigabyte_card_with_most_of_it_left() {
        let desktop = desktop();
        let plan = plan(
            Model::from_quant(8.3, 1.5, "Q4_K_M").expect("a known quantisation"),
            desktop,
        );
        assert_eq!(plan.on_gpu, Some(true));
        assert_eq!(plan.context, Some(CTX_BASELINE));
        assert!(
            (plan.kv_gb - 0.197).abs() < 0.01,
            "costed on 1.5B active, not 8.3B: {plan:?}"
        );
        assert!(
            (plan.needs_gb - 5.94).abs() < 0.05,
            "weights, cache and runtime: {plan:?}"
        );
        let left = desktop.usable_vram().expect("a card") - plan.needs_gb;
        assert!(
            left > 8.0,
            "room for a second model beside it on a 16 GB card: {left}"
        );
    }

    #[test]
    fn a_longer_quantisation_label_wins_over_a_shorter_prefix() {
        assert_eq!(bytes_per_param("Q4_K_M"), Some(0.62));
        assert_eq!(bytes_per_param("Q4_K_S"), Some(0.58));
        assert_eq!(bytes_per_param("Q3_K_L"), Some(0.55));
        assert_eq!(bytes_per_param("q8_0"), Some(1.09), "case is not a quant");
        assert_eq!(bytes_per_param("MOSTLY"), None, "not a quantisation");
    }

    /// A model trained in a block-scaled precision is never converted, so the label that
    /// reaches `bytes_per_param` is the one it was shipped in. Before these rows that was
    /// a `None`, and a `None` here is not a smaller answer -- it is `model_size_of`
    /// returning nothing, `local_context_room` returning nothing, and
    /// `providers::local_context_window` falling back to clamping the model's own figure to
    /// the ceiling with no memory check performed at all. For a model advertising a
    /// million tokens that is a 16K window chosen from nothing, which is #249's shape.
    #[test]
    fn a_precision_a_model_was_shipped_in_is_a_quantisation_too() {
        assert_eq!(bytes_per_param("MXFP4"), Some(0.53));
        assert_eq!(bytes_per_param("MXFP8"), Some(1.03));
        assert_eq!(bytes_per_param("NVFP4"), Some(0.76));
        assert_eq!(bytes_per_param("nvfp4"), Some(0.76), "case is not a quant");
    }

    /// Inkling 2 Mini, the model the NVFP4 row is measured from: 26.4B total, 5.4B active
    /// once its looped layers' three passes are counted, shipped at 20GB.
    ///
    /// Three things are asserted. The weight comes out at the size the file actually is,
    /// rather than the 14.9GB its block layout would have promised. It is refused outright
    /// on a 16GB card with 16GB behind it, which is the machine in the brief. And the thing
    /// that refuses it is the weights and not the cache.
    ///
    /// The last of the three is the finding worth keeping: on every model this module has
    /// sized before, the card was the constraint. Here the card cannot hold it at any
    /// quantisation anyone publishes, and what decides whether it runs at all is **system
    /// memory**. That is a different sentence from "buy a bigger card" and the operator
    /// should get it right.
    ///
    /// What it is *not* is a refusal. This test asserted one until the two pools were added
    /// up, which is the correction `Placement` exists for: 16GB of RAM beside a 16GB card
    /// runs this model shared across the two, slower than a card that could hold it and
    /// faster than not at all.
    #[test]
    fn the_looped_moe_is_sized_from_what_it_weighs_and_refused_honestly() {
        let model = Model::from_quant(26.4, 5.4, "NVFP4").expect("NVFP4 is a known precision");
        assert!(
            (model.weights_gb - 20.064).abs() < 0.01,
            "26.4B at 0.76 is the 20GB the checkpoint really is, not the 14.9GB 4.5 bits \
             would have claimed: {}",
            model.weights_gb
        );

        /* The machine in the brief: a 6800 XT with 16GB, and 16GB of system memory behind
        it rather than the 32GB the `desktop` fixture assumes.

        This assertion used to read the other way -- `fits: false`, `context: None`, and a
        comment explaining that 16GB of RAM refuses the model while 32GB runs it. That was
        `needs <= ram.max(vram)` talking: 20.06GB is past the 14.4GB card and past the
        11.2GB of RAM, so the larger-of-the-two rule refused it, and the three-sentence
        story about system memory being the constraint followed from the arithmetic rather
        than from the machine. The two pools hold 25.6GB between them and the server splits
        the model across them, so it runs here, shared, and this is the case that proves it. */
        let sixteen = Machine {
            ram_total_gb: 16.0,
            vram_gb: Some(16.0),
        };
        let shared = plan(model, sixteen);
        assert_eq!(shared.on_gpu, Some(false), "20GB does not sit on 14.4");
        assert!(shared.fits, "but 14.4 and 11.2 hold it between them");
        assert_eq!(shared.placement, Placement::Shared);
        assert_eq!(
            shared.context,
            Some(CTX_BASELINE),
            "and a 5.4B active count's cache is small enough to leave the full baseline"
        );
        assert_eq!(
            speed_estimate(&shared, "AMD Radeon RX 6800 XT"),
            None,
            "no promise about how fast a split model is -- that part never changed"
        );

        /* Twice the memory, same card: it runs, off the card, at the baseline. The card
        never became big enough -- the host did. */
        let plenty = plan(model, desktop());
        assert_eq!(plenty.on_gpu, Some(false), "still not on the card");
        assert_eq!(plenty.context, Some(CTX_BASELINE));
        assert!(plenty.fits, "32GB of system memory is what makes it run");

        /* And a machine that genuinely cannot hold it is still told so. The personal laptop:
        a 4GB card is 3.6 usable, 16GB of RAM is 11.2, and 14.8 between them is not 20.06.
        Summing the pools widened what runs; it did not stop anything being refused. */
        let small = plan(model, laptop());
        assert!(!small.fits, "14.8GB between both pools is short of 20.06");
        assert_eq!(small.placement, Placement::Beyond);
        assert_eq!(
            small.context, None,
            "no window fits, and that is not the same sentence as a small window"
        );

        /* And the cache is emphatically not what refuses it: at the floor a 5.4B active
        count costs under half a gigabyte against twenty gigabytes of weights. Sizing this
        model's cache at 26.4B would have been the mistake the module warns about, and
        would have changed neither verdict. */
        assert!(
            kv_gb(5.4, CTX_FLOOR) < 0.5,
            "a looped mixture-of-experts caches like its active count"
        );
    }

    #[test]
    fn the_cache_is_sized_by_the_parameters_a_token_actually_uses() {
        // Qwen3-30B-A3B caches like the 3B it routes through, not like the 30B it weighs.
        let dense = kv_gb(30.0, 16_384);
        let moe = kv_gb(3.0, 16_384);
        assert!(
            (dense / moe - 10.0).abs() < 1e-6,
            "ten times the active parameters is ten times the cache"
        );
        assert!(moe < 0.5, "a 3B at 16K is well under a gigabyte: {moe}");
    }

    #[test]
    fn the_cache_grows_in_step_with_the_window() {
        let floor = kv_gb(8.0, CTX_FLOOR);
        let ceiling = kv_gb(8.0, CTX_BASELINE);
        assert!(
            (ceiling / floor - 2.0).abs() < 1e-9,
            "twice the window is twice the cache"
        );
    }

    #[test]
    fn a_model_with_no_parameters_named_is_charged_no_cache() {
        assert_eq!(kv_gb(0.0, 16_384), 0.0);
    }

    /// The regression this module exists for. #249: a 27B at IQ2_XS, about 8GB of weights,
    /// on the 16GB card, with the context sized from system RAM at 32768. The cache did not
    /// fit, Ollama put layers on the processor, and a greeting took 167 seconds.
    #[test]
    fn the_27b_that_took_167_seconds_is_given_a_window_that_fits() {
        let model = Model {
            weights_gb: 8.0,
            active_weights_gb: 8.0,
            active_params_b: 27.0,
        };
        let plan = plan(model, desktop());
        let context = plan.context.expect("8GB of weights fit a 16GB card");
        assert!(
            plan.needs_gb <= desktop().usable_vram().unwrap(),
            "the figure quoted is one the card can hold: {plan:?}"
        );
        assert_eq!(plan.on_gpu, Some(true));
        assert!(
            context < 32_768,
            "the window #249 asked for is not offered: {context}"
        );
        // And the cache is the term that decided it, not a rounding error.
        assert!(
            plan.kv_gb > 1.0,
            "a 27B's cache is gigabytes, not a fifth of a file: {}",
            plan.kv_gb
        );
    }

    #[test]
    fn the_same_weights_leave_less_room_on_the_laptop() {
        // A 7B at a low quantisation: it fits on both cards, and only one of them has
        // room to open the window all the way.
        let small = Model {
            weights_gb: 2.5,
            active_weights_gb: 2.5,
            active_params_b: 7.0,
        };
        let on_desktop = plan(small, desktop());
        let on_laptop = plan(small, laptop());
        assert_eq!(on_desktop.context, Some(CTX_BASELINE));
        assert_eq!(on_laptop.context, Some(CTX_FLOOR));
        assert_eq!(
            on_laptop.on_gpu,
            Some(true),
            "it does fit, just not roomily"
        );
        assert!(
            on_laptop.kv_gb < on_desktop.kv_gb,
            "a smaller window is a smaller cache, which is the point: {on_laptop:?}"
        );
    }

    /// The ordinary 7B everybody reaches for first, at the quantisation everybody reaches
    /// for first. It is the model the laptop cannot have, and saying so before the download
    /// is most of what this is for.
    #[test]
    fn the_usual_seven_billion_at_q4_does_not_fit_the_four_gigabyte_card() {
        let seven_b = Model::from_quant(7.0, 7.0, "Q4_K_M").expect("a known quantisation");
        let on_laptop = plan(seven_b, laptop());
        assert_eq!(
            on_laptop.on_gpu,
            Some(false),
            "4.3GB of weights plus a 7B's cache is past 3.6GB of card"
        );
        assert!(
            on_laptop.fits,
            "but it will run on the processor, out of the 11.2GB of usable RAM"
        );
        assert_eq!(
            on_laptop.context,
            Some(CTX_BASELINE),
            "and there the window comes out of RAM, which has room for all of it"
        );

        let on_desktop = plan(seven_b, desktop());
        assert_eq!(on_desktop.on_gpu, Some(true));
        assert_eq!(on_desktop.context, Some(CTX_BASELINE));
    }

    #[test]
    fn a_model_too_big_for_the_floor_says_so_rather_than_shrinking_further() {
        let big = Model {
            weights_gb: 20.0,
            active_weights_gb: 20.0,
            active_params_b: 70.0,
        };
        let plan = plan(big, laptop());
        assert_eq!(plan.context, None, "no rung fits, and none is invented");
        assert_eq!(plan.on_gpu, Some(false));
        assert!(!plan.fits, "20GB of weights is past 11.2GB of usable RAM");
        assert!(
            plan.needs_gb > 20.0,
            "the figure is still quoted, at the floor"
        );
    }

    #[test]
    fn no_card_is_not_the_same_answer_as_does_not_fit() {
        let onboard = Machine {
            ram_total_gb: 16.0,
            vram_gb: None,
        };
        let model = Model {
            weights_gb: 4.0,
            active_weights_gb: 4.0,
            active_params_b: 8.0,
        };
        let plan = plan(model, onboard);
        assert_eq!(plan.on_gpu, None, "there is no card to fit on");
        assert!(plan.fits, "and it fits in 11.2GB of usable memory");
        assert!(plan.context.is_some());
    }

    #[test]
    fn the_context_is_chosen_out_of_what_the_weights_leave() {
        let room = 10.0;
        let light = Model {
            weights_gb: 2.0,
            active_weights_gb: 2.0,
            active_params_b: 7.0,
        };
        let heavy = Model {
            weights_gb: 9.0,
            active_weights_gb: 9.0,
            active_params_b: 7.0,
        };
        assert_eq!(
            context_that_fits(light, room, ContextPolicy::Baseline),
            Some(CTX_BASELINE)
        );
        assert_eq!(
            context_that_fits(heavy, room, ContextPolicy::Baseline),
            None,
            "9GB of weights plus a 7B's cache plus the runtime is past 10GB"
        );
    }

    #[test]
    fn every_rung_of_the_ladder_is_within_the_bounds_the_server_honours() {
        assert_eq!(CTX_LADDER[CTX_LADDER.len() - 1], CTX_FLOOR);
        for pair in CTX_LADDER.windows(2) {
            assert!(pair[0] > pair[1], "largest first: {pair:?}");
        }
        // The baseline has to be a rung, or the default policy's cap names a window the
        // ladder cannot offer and `plan` quietly drops to the rung below it.
        assert!(
            CTX_LADDER.contains(&CTX_BASELINE),
            "the baseline is a rung of the ladder"
        );
        // And the default policy stops there, whatever is above it. This is the assertion
        // that keeps the #249 lesson true for Ollama while the ladder reaches past it.
        assert_eq!(ContextPolicy::Baseline.cap(), CTX_BASELINE);
        assert!(CTX_LADDER[0] > CTX_BASELINE, "there is headroom to allow");
    }

    #[test]
    fn what_is_already_loaded_decides_whether_this_one_evicts_it() {
        let model = Model {
            weights_gb: 5.0,
            active_weights_gb: 5.0,
            active_params_b: 8.0,
        };
        let plan = plan(model, desktop());
        assert_eq!(residency(&plan, desktop(), 0.0), Residency::Alone);
        assert_eq!(
            residency(&plan, desktop(), 3.0),
            Residency::Alongside,
            "6ish plus 3 is inside 14.4"
        );
        assert_eq!(
            residency(&plan, desktop(), 11.0),
            Residency::Evicts,
            "6ish plus 11 is not"
        );
    }

    #[test]
    fn a_model_past_the_card_is_too_big_whatever_is_resident() {
        let huge = Model {
            weights_gb: 30.0,
            active_weights_gb: 30.0,
            active_params_b: 70.0,
        };
        let plan = plan(huge, desktop());
        assert_eq!(residency(&plan, desktop(), 0.0), Residency::TooBig);
        assert_eq!(residency(&plan, desktop(), 8.0), Residency::TooBig);
    }

    #[test]
    fn residency_on_a_machine_with_no_card_is_always_alone() {
        let onboard = Machine {
            ram_total_gb: 16.0,
            vram_gb: None,
        };
        let model = Model {
            weights_gb: 3.0,
            active_weights_gb: 3.0,
            active_params_b: 7.0,
        };
        let plan = plan(model, onboard);
        assert_eq!(residency(&plan, onboard, 5.0), Residency::Alone);
    }

    #[test]
    fn a_card_is_matched_on_its_longest_name_not_its_first() {
        assert_eq!(bandwidth_gbs("NVIDIA GeForce GTX 1050 Ti"), Some(112.0));
        assert_eq!(
            bandwidth_gbs("NVIDIA GeForce RTX 4070 Ti SUPER"),
            Some(672.0)
        );
        assert_eq!(bandwidth_gbs("NVIDIA GeForce RTX 4070 Ti"), Some(504.0));
        assert_eq!(bandwidth_gbs("AMD Radeon RX 6800 XT"), Some(512.0));
        assert_eq!(bandwidth_gbs("Intel Arc A770"), None, "not in the table");
    }

    #[test]
    fn no_speed_is_claimed_for_a_model_that_does_not_fit_the_card() {
        let spilling = Model {
            weights_gb: 12.0,
            active_weights_gb: 12.0,
            active_params_b: 24.0,
        };
        let plan = plan(spilling, laptop());
        assert_ne!(plan.on_gpu, Some(true));
        assert_eq!(
            speed_estimate(&plan, "NVIDIA GeForce GTX 1050 Ti"),
            None,
            "a partial offload is not predictable from a specification sheet"
        );
    }

    #[test]
    fn a_model_that_does_fit_gets_a_figure_in_the_right_order_of_magnitude() {
        let model = Model {
            weights_gb: 5.0,
            active_weights_gb: 5.0,
            active_params_b: 8.0,
        };
        let plan = plan(model, desktop());
        let speed =
            speed_estimate(&plan, "AMD Radeon RX 6800 XT").expect("it fits on a card in the table");
        // 512 GB/s over 5GB of weights, derated: tens of tokens a second.
        assert!(
            (20.0..=200.0).contains(&speed),
            "a plausible figure, not a wild one: {speed}"
        );
    }

    #[test]
    fn weights_come_from_the_file_where_there_is_one_and_the_quant_where_there_is_not() {
        let from_file = Model::from_file(4_500_000_000, 7.0, 7.0);
        assert!((from_file.weights_gb - 4.5).abs() < 1e-9);
        assert!(
            (from_file.active_weights_gb - 4.5).abs() < 1e-9,
            "a dense model reads all of its file"
        );

        /* A routing model's file is the whole of it, so the share a token reads is the
        share of the parameters it routes through -- the only thing a file size can say
        about routing, and enough. */
        let routed = Model::from_file(5_200_000_000, 8.3, 1.5);
        assert!((routed.weights_gb - 5.2).abs() < 1e-9);
        assert!(
            (routed.active_weights_gb - 5.2 * (1.5 / 8.3)).abs() < 1e-9,
            "{routed:?}"
        );

        let from_quant = Model::from_quant(7.0, 7.0, "Q4_K_M").expect("a known quantisation");
        assert!((from_quant.weights_gb - 7.0 * 0.62).abs() < 1e-9);

        assert_eq!(
            Model::from_quant(7.0, 7.0, "Q9_WHAT"),
            None,
            "an unknown quantisation estimates nothing"
        );
    }
}
