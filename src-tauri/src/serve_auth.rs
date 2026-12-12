// The shared secret that gates `--serve --lan`.
//
// Modeled on the "pairing phrase" pattern browser sync services use: a random phrase is
// generated once, shown to the operator exactly once, and typed into each other device that
// should be able to reach this instance -- rather than copying a raw token or scanning a QR
// code, which is what most self-hosted tools reach for instead. Nothing about the phrase
// itself is ever written to disk. What IS written to disk is a SHA-256 hash of a token
// *derived* from the phrase (see `derive_token`), so a leaked config file hands out nothing
// usable: reproducing the working token means re-typing the same words.
//
// Loopback mode (the default -- see server.rs's bind_address) needs none of this, since the
// operating system already refuses every connection that isn't from this machine. This
// module only matters once `--lan` is opted into, which is also why it stays a separate,
// skippable module rather than something wired into every `--serve` run regardless.

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use bip39::Mnemonic;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// How many words the pairing phrase has. 12 words is a 128-bit BIP-39 mnemonic -- already
/// far more entropy than a rate-limited LAN auth endpoint could ever be brute-forced through;
/// this isn't protecting a cryptocurrency wallet; it's a shared password substitute for a
/// household, so more words would only make it harder to type in without buying anything.
const WORD_COUNT: usize = 12;

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The token actually carried in the `Authorization` header, derived from the phrase rather
/// than being the phrase itself -- so the wire credential is a fixed-length opaque string,
/// and the phrase is never what gets logged, cached in a browser, or pasted into a bug
/// report by someone debugging a failed request.
fn derive_token(mnemonic: &Mnemonic) -> String {
    // The passphrase argument is BIP-39's optional extra secret for a wallet; there's no
    // second secret here, so it's left empty and all the entropy comes from the words.
    to_hex(&mnemonic.to_seed("")[..32])
}

fn hash_token(token: &str) -> String {
    to_hex(&Sha256::digest(token.as_bytes()))
}

/// Same-length, branchless comparison so a mistyped token takes the same time to reject
/// regardless of where the first wrong byte falls -- the usual defense against timing
/// attacks on a secret comparison.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Binds a credential to the certificate of the machine it is being typed into, so that
/// what travels over the wire is useless to anyone but that machine.
///
/// This is the answer to the one hole the rest of this module leaves open. Machines are
/// found over DNS-SD (`discovery.rs`), which anyone on the network can answer: a laptop
/// that announces itself under the right name appears in the scan list beside the real
/// thing. Before binding, pairing with the wrong one handed it the phrase in the clear, and
/// a phrase is the standing credential -- it would then pair with the real machine at
/// leisure. The one-time code was no better: collected and spent inside its ten minutes, it
/// buys a device token, which is standing access by another route.
///
/// What is sent now is `HKDF(ikm = the credential's hash, salt = the certificate
/// fingerprint of the machine actually on the other end of the TLS connection)`. A machine
/// can only check a proof that was bound to *its own* certificate, so a proof collected by
/// an impostor is a proof for the impostor's certificate and nothing else. The phrase itself
/// never leaves the machine it is typed on.
///
/// The hash is the input, not the credential, because the hash is the one form both sides
/// have: the client derives it from the phrase it was given, and the server has had it on
/// disk since the phrase was minted. Binding the credential itself would leave the server
/// with nothing to compare against, since it has never held anything but the hash.
/// Nothing on disk changes shape for this, and the fingerprint is public -- it is a salt,
/// not a second secret -- so a leaked `serve_token.hash` still hands out nothing usable.
mod binding {
    use sha2::{Digest, Sha256};

    /// SHA-256's block size, which is what HMAC pads its key out to.
    const BLOCK: usize = 64;

    /// HMAC-SHA256, by hand (RFC 2104). Hand-rolled rather than brought in as a dependency
    /// for the same reason `serve_tls::first_certificate_der` is: it is a dozen lines over
    /// a hash this crate already has, and the RFC's own test vectors are in the tests below
    /// to prove the dozen lines are right.
    fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
        let mut padded = [0u8; BLOCK];
        if key.len() > BLOCK {
            padded[..32].copy_from_slice(&Sha256::digest(key));
        } else {
            padded[..key.len()].copy_from_slice(key);
        }
        let mut inner = Sha256::new();
        let mut outer = Sha256::new();
        inner.update(padded.map(|byte| byte ^ 0x36));
        inner.update(message);
        outer.update(padded.map(|byte| byte ^ 0x5c));
        outer.update(inner.finalize());
        outer.finalize().into()
    }

    /// HKDF-SHA256 (RFC 5869) for exactly one 32-byte output, which is all this needs: one
    /// extract, then one expand round, because 32 bytes is the hash's own width.
    pub fn hkdf_sha256(salt: &[u8], ikm: &[u8], info: &[u8]) -> [u8; 32] {
        let prk = hmac_sha256(salt, ikm);
        let mut block = Vec::with_capacity(info.len() + 1);
        block.extend_from_slice(info);
        block.push(1);
        hmac_sha256(&prk, &block)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn hex(bytes: &[u8]) -> String {
            bytes.iter().map(|b| format!("{b:02x}")).collect()
        }

        #[test]
        fn hmac_agrees_with_rfc_2104_case_1() {
            // RFC 4231 test case 1: a 20-byte key of 0x0b over "Hi There".
            let mac = hmac_sha256(&[0x0b; 20], b"Hi There");
            assert_eq!(
                hex(&mac),
                "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
            );
        }

        #[test]
        fn hmac_agrees_with_rfc_4231_case_2() {
            let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
            assert_eq!(
                hex(&mac),
                "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
            );
        }

        #[test]
        fn hmac_hashes_a_key_longer_than_a_block() {
            // RFC 4231 test case 4-with-long-key (case 5 in the RFC's numbering): a
            // 131-byte key, which is the branch that pre-hashes.
            let mac = hmac_sha256(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First",
            );
            assert_eq!(
                hex(&mac),
                "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
            );
        }

        #[test]
        fn hkdf_agrees_with_rfc_5869_case_1() {
            // RFC 5869 appendix A.1, truncated to the first 32 bytes of its 42-byte OKM --
            // which is exactly the first expand block this produces.
            let okm = hkdf_sha256(
                &[
                    0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c,
                ],
                &[0x0b; 22],
                &[0xf0, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9],
            );
            assert_eq!(
                hex(&okm),
                "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf"
            );
        }
    }
}

/// What the binding is for, mixed in so that a proof made for pairing can never be
/// mistaken for one made for some later use of the same machinery.
const BINDING_INFO: &[u8] = b"aether1 pairing credential binding v1";

/// How long a SHA-256 fingerprint is once reduced to hex: thirty-two bytes, two characters
/// each.
const FINGERPRINT_HEX_LENGTH: usize = 64;

/// A fingerprint reduced to the hex it means, so the grouping `serve_tls::fingerprint`
/// prints it with -- and anything an operator's copy and paste adds -- cannot change what a
/// proof comes out as. Both sides normalise, so both sides agree.
fn normalise_fingerprint(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_hexdigit())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// The proof to send in place of a credential, bound to the certificate of the machine it
/// is for. Empty when there is no fingerprint to bind to: a proof bound to nothing would be
/// a credential in the clear with extra steps, so this fails closed instead.
pub fn bind_to_certificate(credential_hash: &str, fingerprint: &str) -> String {
    let salt = normalise_fingerprint(fingerprint);
    // A SHA-256 fingerprint is sixty-four hex characters and nothing else is one. Checked
    // rather than assumed because `normalise_fingerprint` throws away everything that is
    // not hex: without the length, a sentence with a few a-f letters in it would come
    // through as a short salt and bind to it quite happily.
    if salt.len() != FINGERPRINT_HEX_LENGTH || credential_hash.is_empty() {
        return String::new();
    }
    to_hex(&binding::hkdf_sha256(
        salt.as_bytes(),
        credential_hash.as_bytes(),
        BINDING_INFO,
    ))
}

/// The stored-hash form of a pairing phrase, derived on the machine doing the pairing so
/// that it has the same input to bind that the server has had on disk all along. An error
/// here means the words are not a valid phrase, which is the caller's cue to treat what was
/// typed as a one-time code instead.
pub fn phrase_credential_hash(phrase: &str) -> Result<String, String> {
    Ok(hash_token(&derive_token(&derive_token_from_phrase_inner(
        phrase,
    )?)))
}

/// The stored-hash form of a one-time pairing code. Any string at all can be offered as a
/// code, so unlike a phrase this cannot fail -- a wrong one simply will not match.
pub fn code_credential_hash(code: &str) -> String {
    hash_token(&normalise_code(code))
}

fn hash_path() -> PathBuf {
    crate::project_root()
        .join("backend")
        .join("serve_token.hash")
}

fn devices_path() -> PathBuf {
    crate::project_root()
        .join("backend")
        .join("serve_devices.json")
}

/// How many bytes of randomness a device's own token is made of. 256 bits from the operating
/// system's generator, unrelated to the phrase: a device token is not derived from anything,
/// so learning one says nothing about the phrase or about any other device's.
const TOKEN_BYTES: usize = 32;

/// 256 bits straight from the operating system's generator, as hex. The one place randomness
/// becomes a credential in this module, so device tokens and socket tickets share it rather
/// than each getting their own call and their own chance to get the length wrong.
fn mint_secret(purpose: &str) -> Result<String, String> {
    let mut bytes = [0u8; TOKEN_BYTES];
    getrandom::fill(&mut bytes)
        .map_err(|e| format!("could not read randomness to make {purpose}: {e}"))?;
    Ok(to_hex(&bytes))
}

fn mint_token() -> Result<String, String> {
    mint_secret("a device token")
}

/// A short handle for one device, shown when listing and typed when revoking. Derived from
/// the token's hash rather than being a counter, so it is stable, unguessable from the
/// outside, and says nothing about how many devices there are.
fn device_id(token_hash: &str) -> String {
    token_hash.chars().take(8).collect()
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default()
}

/// One paired device. The token itself is never here -- only its hash, the same way the
/// phrase was never on disk either.
#[derive(Clone, Serialize, Deserialize)]
struct Device {
    id: String,
    label: String,
    token_hash: String,
    paired_at: u64,
    /// Whose device this is. See `DeviceOwner`.
    #[serde(default)]
    belongs: DeviceOwner,
}

/// Whose a paired device is.
///
/// Three cases, and the default is the one that keeps a working install working. A device
/// gets its token by proving the **pairing phrase**, and the phrase is the owner's own
/// secret -- so a device that paired is, unless somebody says otherwise, a device the owner
/// let in and is holding. That is both the safe reading and the true one, and it is why
/// `Owner` is the `Default`: a `serve_devices.json` written before members existed has no
/// such field, and every device in it got there through the owner's phrase.
///
/// Reading those as `Shared` was the other option and would have been safety theatre
/// pointing the wrong way: it would have quietly taken approval away from a laptop the
/// owner had already paired and been able to approve from, to guard against kitchen screens
/// that did not exist yet because this is the change that introduces them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceOwner {
    /// The owner's own device.
    #[default]
    Owner,
    /// Another member's, by `members` id. The member may since have been removed, in which
    /// case it resolves to nobody and the device can talk and approve nothing -- which is
    /// how removing a member takes their devices' authority with them without having to
    /// find and revoke each one.
    Member(String),
    /// Nobody's in particular: a screen on a wall, a tablet in the kitchen. Marked
    /// deliberately, never inferred. Resolves to `members::Caller::Shared`, which approves
    /// nothing whoever is standing in front of it, because the person in front of a shared
    /// screen is not something the credential the browser is holding can establish.
    Shared,
}

/// What a listing shows. Deliberately not the hash: nothing outside this module has any use
/// for it, and a list is something an operator might paste into a message asking for help.
pub struct DeviceSummary {
    pub id: String,
    pub label: String,
    pub paired_at: u64,
    pub owner: DeviceOwner,
}

/// Which device a token belongs to, and whose that device is. What `identify` answers.
///
/// Carries the label and not the hash, for the same reason `DeviceSummary` does: this ends
/// up in refusals and action records that an operator reads and sometimes pastes into a
/// message asking for help.
pub struct Identified {
    pub label: String,
    pub owner: DeviceOwner,
}

/// Holds the phrase's hash -- never the phrase, never a token in the clear -- plus one entry
/// per device that has paired.
///
/// The phrase and a device's token do different jobs now. The phrase is what lets a *new*
/// device in, checked once at `/api/pair` and never accepted as a credential afterwards; the
/// token a device gets back is what it presents from then on. That split is what makes
/// revoking one machine possible: before, every device carried the same phrase-derived
/// token, so taking access from one meant taking it from all of them and pairing everything
/// again.
pub struct ServeAuth {
    /// The stored phrase hash, behind a lock because it can change under a running server:
    /// `aether1 pair`, and the pane's New phrase / Use phrase buttons, all write this file
    /// from a *different process* to the one serving. Held as a value read from disk rather
    /// than a constant so a phrase changed while `--serve --lan` is up takes effect on the
    /// next pairing attempt instead of the next restart -- the same reason the device list
    /// is stamped and re-read, and the same bug in the other half of the credential.
    phrase_hash: Mutex<String>,
    /// What the hash file looked like when `phrase_hash` was read from it.
    hash_stamp: Mutex<Option<Stamp>>,
    hash_file: PathBuf,
    /// Where the one-time pairing code lives, when there is one.
    code_file: PathBuf,
    devices: Mutex<Vec<Device>>,
    /// What the device file looked like when the list in memory was read from it. `aether1
    /// revoke` runs in a separate process from `aether1 --serve`, so without this the server
    /// would go on accepting a revoked device until it was restarted -- which is precisely
    /// the moment revoking is for. Caught running the two side by side, not by a test.
    stamp: Mutex<Option<Stamp>>,
    devices_file: PathBuf,
}

/// Enough of a file's identity to notice it changed: when it was last written and how long
/// it is. Cheap to take -- one `stat` -- which matters because it is taken per request.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    modified: Option<SystemTime>,
    length: u64,
}

fn stamp(path: &Path) -> Option<Stamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some(Stamp {
        modified: metadata.modified().ok(),
        length: metadata.len(),
    })
}

impl ServeAuth {
    /// Which device presented this token, and whose it is. `None` if no paired device has
    /// it, which is the answer that used to be a bare `false` from `accepts`.
    ///
    /// Replaced `accepts` rather than joining it. A household needs more than whether to
    /// let a request in -- it needs to know whose request it is -- and keeping a boolean
    /// beside this would have left a second, weaker answer to the same question for a
    /// future caller to reach for by mistake.
    ///
    /// Every entry is compared whether or not an earlier one matched, exactly as before, so
    /// the time taken says nothing about which device it was or how far down the list. The
    /// one difference from the old fold is that a match writes the entry down instead of a
    /// bit, which is a pointer-sized store on a path that has already hashed the token; the
    /// comparison itself is not back on a short-circuiting footing.
    pub fn identify(&self, presented_token: &str) -> Option<Identified> {
        let presented = hash_token(presented_token);
        let devices = self.devices();
        let mut found: Option<&Device> = None;
        for device in &devices {
            if constant_time_eq(presented.as_bytes(), device.token_hash.as_bytes()) {
                found = Some(device);
            }
        }
        found.map(|device| Identified {
            label: device.label.clone(),
            owner: device.belongs.clone(),
        })
    }

    /// Records whose a device is. The owner's own call -- nothing a device presents can say
    /// whose it is, which is the point: a credential that could name its own holder would
    /// let a kitchen screen claim to be a person.
    pub fn set_device_owner(&self, id: &str, owner: DeviceOwner) -> Result<bool, String> {
        self.reload_if_changed();
        let mut devices = self.lock();
        let Some(device) = devices.iter_mut().find(|device| device.id == id) else {
            return Ok(false);
        };
        device.belongs = owner;
        save_devices(&self.devices_file, &devices)?;
        drop(devices);
        self.restamp();
        Ok(true)
    }

    /// Whether this is the live one-time pairing code.
    ///
    /// Read from disk on every call rather than held: the code is minted by the window
    /// process while this one serves, and one `stat` and a short read on a path that is
    /// rate limited to five attempts a minute is not worth caching around.
    pub fn code_matches(&self, presented: &str) -> bool {
        let Some(stored) = read_pairing_code(&self.code_file) else {
            return false;
        };
        let presented = hash_token(&normalise_code(presented));
        constant_time_eq(presented.as_bytes(), stored.hash.as_bytes())
    }

    /// Whether this is the live one-time code, bound to this machine's own certificate.
    ///
    /// The bound form of `code_matches`, and the only form the app's own pairing uses. A
    /// proof made for another machine's certificate -- which is what an impostor on the
    /// network would come away with -- cannot match here, because the salt is this
    /// machine's fingerprint and nothing else.
    pub fn code_proof_matches(&self, presented_proof: &str, fingerprint: &str) -> bool {
        let Some(stored) = read_pairing_code(&self.code_file) else {
            return false;
        };
        let expected = bind_to_certificate(&stored.hash, fingerprint);
        // An empty expectation is a missing fingerprint, not a match waiting to happen.
        if expected.is_empty() {
            return false;
        }
        constant_time_eq(presented_proof.as_bytes(), expected.as_bytes())
    }

    /// Whether this is the pairing phrase, bound to this machine's own certificate. The
    /// bound form of `phrase_matches`, with the same reasoning as `code_proof_matches`.
    pub fn phrase_proof_matches(&self, presented_proof: &str, fingerprint: &str) -> bool {
        self.reload_phrase_if_changed();
        let stored = self
            .phrase_hash
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let expected = bind_to_certificate(&stored, fingerprint);
        if expected.is_empty() {
            return false;
        }
        constant_time_eq(presented_proof.as_bytes(), expected.as_bytes())
    }

    /// Spends the code, so it lets exactly one device in. A code that could be typed twice
    /// is a password with a short life, which is not what it was offered as.
    pub fn spend_code(&self) {
        let _ = std::fs::remove_file(&self.code_file);
    }

    /// Whether this is the token the pairing phrase derives to -- the one thing the phrase is
    /// still good for, and not something `accepts` will take.
    pub fn phrase_matches(&self, presented_token: &str) -> bool {
        // Cheap enough to do per call -- one `stat` -- and this path is rate limited to five
        // attempts a minute per address anyway.
        self.reload_phrase_if_changed();
        let stored = self
            .phrase_hash
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        constant_time_eq(hash_token(presented_token).as_bytes(), stored.as_bytes())
    }

    /// Re-reads the phrase hash when the file has changed underneath us, so a phrase minted
    /// or adopted in the window process is the one a device has to type from then on.
    ///
    /// An unreadable or empty file leaves the remembered hash in place: the alternative is a
    /// server that accepts nothing, or worse an empty hash that some future comparison
    /// treats as a match, on the strength of one failed read.
    fn reload_phrase_if_changed(&self) {
        let current = stamp(&self.hash_file);
        let mut remembered = self
            .hash_stamp
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if *remembered == current {
            return;
        }
        if let Some(found) = read_hash(&self.hash_file) {
            *self
                .phrase_hash
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = found;
        }
        *remembered = current;
    }

    fn devices(&self) -> Vec<Device> {
        self.reload_if_changed();
        self.lock().clone()
    }

    /// Re-reads the device file when it has changed underneath us, so a revocation made from
    /// another process takes hold on the next request rather than the next restart.
    fn reload_if_changed(&self) {
        let current = stamp(&self.devices_file);
        let mut remembered = self
            .stamp
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if *remembered == current {
            return;
        }
        *self.lock() = load_devices(&self.devices_file);
        *remembered = current;
    }

    /// Records the file as we just left it, so writing does not look like somebody else's
    /// change and send us back to disk for what is already in memory.
    fn restamp(&self) {
        let current = stamp(&self.devices_file);
        *self
            .stamp
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = current;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Device>> {
        self.devices
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Mints a token for a newly paired device and remembers it. The token is returned once,
    /// here, and never again -- only its hash is kept.
    ///
    /// `owner` is decided at the moment of pairing, because that is the moment somebody is
    /// present to say. A device paired by proving the owner's phrase and *not* said to be
    /// anybody else's is the owner's: see `DeviceOwner`.
    pub fn add_device(&self, label: &str, owner: DeviceOwner) -> Result<String, String> {
        let token = mint_token()?;
        let token_hash = hash_token(&token);
        let device = Device {
            id: device_id(&token_hash),
            label: tidy_label(label),
            token_hash,
            paired_at: now_seconds(),
            belongs: owner,
        };
        {
            let mut devices = self.lock();
            devices.push(device);
            save_devices(&self.devices_file, &devices)?;
        }
        self.restamp();
        Ok(token)
    }

    pub fn list_devices(&self) -> Vec<DeviceSummary> {
        self.devices()
            .into_iter()
            .map(|device| DeviceSummary {
                id: device.id,
                label: device.label,
                paired_at: device.paired_at,
                owner: device.belongs,
            })
            .collect()
    }

    /// Takes one device's access away without touching any other. Returns what was revoked,
    /// so the caller can say which machine it just cut off rather than only that it did.
    pub fn revoke_device(&self, id: &str) -> Result<Option<String>, String> {
        // Against the list as it stands on disk, not a copy that may have gone stale while
        // another process was revoking too -- otherwise saving would put the other's entry back.
        self.reload_if_changed();
        let mut devices = self.lock();
        let Some(position) = devices.iter().position(|device| device.id == id) else {
            return Ok(None);
        };
        let removed = devices.remove(position);
        save_devices(&self.devices_file, &devices)?;
        drop(devices);
        self.restamp();
        Ok(Some(removed.label))
    }

    /// Drops every paired device, which is what rotating the phrase has always promised:
    /// "any phrase paired before this no longer works". Per-device tokens would quietly
    /// break that promise if the devices those phrases produced outlived the rotation.
    pub fn revoke_all_devices(&self) -> Result<usize, String> {
        // Against the list as it stands on disk, not a copy that may have gone stale while
        // another process was revoking too -- otherwise saving would put the other's entry back.
        self.reload_if_changed();
        let mut devices = self.lock();
        let count = devices.len();
        devices.clear();
        save_devices(&self.devices_file, &devices)?;
        drop(devices);
        self.restamp();
        Ok(count)
    }
}

/// Keeps a device label short, printable and on one line. It arrives from the network -- a
/// browser's User-Agent, or whatever a client chose to send -- so it is not to be trusted to
/// be any of those things.
fn tidy_label(label: &str) -> String {
    let cleaned: String = label
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        return "an unnamed device".to_string();
    }
    cleaned.chars().take(60).collect()
}

fn save_devices(path: &Path, devices: &[Device]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("could not create {}: {e}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(devices)
        .map_err(|e| format!("could not write out the device list: {e}"))?;
    crate::paths::write_private(path, json)
        .map_err(|e| format!("could not save {}: {e}", path.display()))?;
    Ok(())
}

/// The stored phrase hash as written, or nothing when the file is missing, unreadable or
/// blank. Shared by every path that asks what phrase this machine currently answers to.
fn read_hash(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|found| found.trim().to_string())
        .filter(|found| !found.is_empty())
}

fn load_devices(path: &Path) -> Vec<Device> {
    // A missing file is an install with nothing paired yet. A corrupt one is treated the
    // same way: refusing to start because a list of devices will not parse would lock the
    // operator out of the only machine that can fix it, and the cost of being wrong is that
    // devices pair again.
    std::fs::read_to_string(path)
        .ok()
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

/// Whether `load_or_create` found a phrase already set up, or had to generate a fresh one.
pub enum Setup {
    Existing,
    /// The phrase is only ever available here, at the moment it's generated -- there is no
    /// "show me the phrase again" later, the same way Brave/Signal-style pairing schemes
    /// don't let you recover a lost sync phrase from the server.
    New {
        phrase: String,
    },
}

fn generate_and_save_at(path: &Path) -> Result<(String, String), String> {
    let mnemonic = Mnemonic::generate(WORD_COUNT)
        .map_err(|e| format!("could not generate a pairing phrase: {e}"))?;
    let phrase = mnemonic.to_string();
    let hash = hash_token(&derive_token(&mnemonic));
    save_hash_at(path, &hash)?;
    Ok((phrase, hash))
}

/// Writes the stored token hash, locked down as far as the filesystem allows. Shared by the
/// phrase this machine generates for itself and the one it is given from another machine --
/// both end as the same single hash on disk, which is the whole point: nothing downstream
/// can tell, or needs to, where the phrase came from.
fn save_hash_at(path: &Path, hash: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("could not create {}: {e}", parent.display()))?;
    }
    crate::paths::write_private(path, hash).map_err(|e| {
        format!(
            "could not save the pairing token to {}: {e}",
            path.display()
        )
    })?;
    Ok(())
}

fn load_or_create_at(path: &Path, devices_file: &Path) -> Result<(ServeAuth, Setup), String> {
    let existing = read_hash(path);

    let (phrase_hash, setup) = match existing {
        Some(hash) => (hash, Setup::Existing),
        None => {
            let (phrase, hash) = generate_and_save_at(path)?;
            (hash, Setup::New { phrase })
        }
    };

    let mut devices = load_devices(devices_file);
    // An install that paired before devices had tokens of their own has exactly one
    // credential in the wild: the phrase-derived token. It is recorded here as a device so
    // those machines keep working across the upgrade -- and, being a device now, it can be
    // revoked like any other once they have paired again.
    if devices.is_empty() && matches!(setup, Setup::Existing) && !devices_file.exists() {
        devices.push(Device {
            id: device_id(&phrase_hash),
            label: "paired before devices had tokens of their own".to_string(),
            token_hash: phrase_hash.clone(),
            paired_at: now_seconds(),
            // The phrase is the owner's own secret, so the one credential this install had
            // in the wild was the owner's. See `DeviceOwner`.
            belongs: DeviceOwner::Owner,
        });
        save_devices(devices_file, &devices)?;
    }

    Ok((
        ServeAuth {
            phrase_hash: Mutex::new(phrase_hash),
            hash_stamp: Mutex::new(stamp(path)),
            hash_file: path.to_path_buf(),
            // Beside the device list rather than fetched from `pair_code_path`, so a
            // ServeAuth built on temporary paths keeps its code there too.
            code_file: devices_file
                .parent()
                .map(|dir| dir.join("serve_pair_code.json"))
                .unwrap_or_else(pair_code_path),
            devices: Mutex::new(devices),
            stamp: Mutex::new(stamp(devices_file)),
            devices_file: devices_file.to_path_buf(),
        },
        setup,
    ))
}

/// Loads the stored pairing token and the devices paired with it, generating a fresh phrase
/// on first run.
pub fn load_or_create() -> Result<(ServeAuth, Setup), String> {
    load_or_create_at(&hash_path(), &devices_path())
}

/// The name the one loopback device goes by, in refusals and action records.
pub const LOCAL_DEVICE_LABEL: &str = "this computer";

/// Where loopback's own token is kept in the clear, readable by this user alone. The one
/// credential in this module that is stored as itself rather than as a hash, and why: a
/// browser on this machine has to be handed it, and the only thing that can hand it over is
/// something that can read it back -- `start.sh`, through the open page below.
fn local_token_path() -> PathBuf {
    crate::project_root()
        .join("backend")
        .join("serve_local_token")
}

/// The device list loopback answers to: one entry, this computer, the owner's. Its own file,
/// never `serve_devices.json`, so the loopback key is never a way in over `--lan`.
fn local_devices_path() -> PathBuf {
    crate::project_root()
        .join("backend")
        .join("serve_local_device.json")
}

/// A small page, readable by this user alone, that sends a browser to the HUD with the key
/// in the address's fragment. `start.sh` opens this file rather than the address, because an
/// address handed to `xdg-open` sits in the process list for anyone on the machine to read,
/// and a browser launched with it keeps it there for its whole life. A fragment is never sent
/// to any server, and the page strips it the moment it has read it.
pub fn local_open_path() -> PathBuf {
    crate::project_root()
        .join("backend")
        .join("serve_local_open.html")
}

/// The fragment key the HUD looks for. Shared with `frontend/js/lan-auth.js`.
pub const LOCAL_KEY_FRAGMENT: &str = "aether1-key";

/// The key loopback asks for, and the gate that checks it.
///
/// Loopback used to have no credential at all, on the reasoning that reaching 127.0.0.1
/// already meant being on this machine. True, and not enough: a request with no `Origin`
/// passes `refuse_foreign_pages`, so any program on the machine could write `/api/settings`
/// as the owner, `code_run_unconfined` included -- and so could a browser that had been
/// talked into opening this server's own page, which is same-origin. So loopback now goes
/// through the same gate as `--lan`, with the same token check and the same socket tickets,
/// and with exactly one device on its list: this computer, the owner's.
///
/// The token is kept, not minted per run, so a tab that has it keeps working across a
/// restart. Delete `serve_local_token` to make a new one; every tab then has to be opened
/// through `start.sh` or the open page again.
///
/// The `ServeAuth` this returns has no phrase and no pairing code -- both of its files are
/// names that are never written -- and `/api/pair` is not mounted on loopback, so the only
/// thing it will ever accept is the token in `serve_local_token`.
pub fn load_local() -> Result<ServeAuth, String> {
    load_local_at(
        &local_token_path(),
        &local_devices_path(),
        &local_open_path(),
    )
}

fn load_local_at(
    token_file: &Path,
    devices_file: &Path,
    open_file: &Path,
) -> Result<ServeAuth, String> {
    let kept = std::fs::read_to_string(token_file)
        .ok()
        .map(|found| found.trim().to_string())
        .filter(|found| {
            found.len() == TOKEN_BYTES * 2 && found.bytes().all(|b| b.is_ascii_hexdigit())
        });
    let listed = load_devices(devices_file);
    let token = match kept {
        // Kept, and still the one the device file answers to.
        Some(token) if listed.len() == 1 && listed[0].token_hash == hash_token(&token) => token,
        // Missing, mangled, or out of step with the device file: start again. A tab holding
        // the old one is told to open the HUD through start.sh again.
        _ => {
            let token = mint_token()?;
            if let Some(parent) = token_file.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("could not create {}: {e}", parent.display()))?;
            }
            crate::paths::write_private(token_file, &token).map_err(|e| {
                format!(
                    "could not save this computer's key to {}: {e}",
                    token_file.display()
                )
            })?;
            let token_hash = hash_token(&token);
            let device = Device {
                id: device_id(&token_hash),
                label: LOCAL_DEVICE_LABEL.to_string(),
                token_hash,
                paired_at: now_seconds(),
                belongs: DeviceOwner::Owner,
            };
            save_devices(devices_file, &[device])?;
            token
        }
    };
    crate::paths::write_private(open_file, local_open_page(&token)).map_err(|e| {
        format!(
            "could not write the page that opens the HUD to {}: {e}",
            open_file.display()
        )
    })?;
    let dir = devices_file
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir);
    let no_phrase = dir.join("serve_local_has_no_phrase");
    Ok(ServeAuth {
        // Empty, and never read from disk: `no_phrase` is a name nothing writes, so its stamp
        // stays `None` and the reload never runs. An empty hash matches no presented hash,
        // which is always 64 hex characters.
        phrase_hash: Mutex::new(String::new()),
        hash_stamp: Mutex::new(stamp(&no_phrase)),
        hash_file: no_phrase,
        code_file: dir.join("serve_local_has_no_code.json"),
        devices: Mutex::new(load_devices(devices_file)),
        stamp: Mutex::new(stamp(devices_file)),
        devices_file: devices_file.to_path_buf(),
    })
}

/// The open page: nothing but a redirect to the HUD with the key in the fragment. No script,
/// so a file that only this user can read is all the key ever sits in.
fn local_open_page(token: &str) -> String {
    let address = format!(
        "http://localhost:{}/#{LOCAL_KEY_FRAGMENT}={token}",
        crate::server::SERVE_PORT
    );
    format!(
        "<!DOCTYPE html>\n<meta charset=\"utf-8\">\n\
         <meta name=\"referrer\" content=\"no-referrer\">\n\
         <meta http-equiv=\"refresh\" content=\"0; url={address}\">\n\
         <title>Opening AETHER1</title>\n\
         <p>Opening AETHER1&hellip; If nothing happens, <a href=\"{address}\">open it here</a>.</p>\n"
    )
}

/// Generates a brand new phrase and overwrites the stored token, invalidating whatever
/// devices were paired with the old one. Used by `aether1 pair` when the operator wants to
/// revoke access rather than just add a device (adding a device re-uses the existing phrase
/// -- there's nothing to rotate for that).
pub fn rotate() -> Result<(String, usize), String> {
    let (phrase, _hash) = generate_and_save_at(&hash_path())?;
    // Every device paired under the old phrase goes with it, which is what "the old phrase no
    // longer works" has always meant. Revoking one device is `revoke` -- this is the
    // everything-at-once door, and it should stay the blunt one.
    let devices = load_devices(&devices_path());
    let count = devices.len();
    save_devices(&devices_path(), &[])?;
    Ok((phrase, count))
}

/// Takes a phrase made somewhere else and makes it this machine's phrase too.
///
/// The mirror of `rotate`: same one hash on disk at the end, and the same consequence for
/// devices paired under whatever phrase was there before. It exists because a household with
/// two AETHER1s otherwise has two phrases to keep, and the pane could only ever mint a new
/// one -- there was no way to say "use the words I already have".
///
/// The phrase is validated as a BIP-39 mnemonic before anything is written, so a typo cannot
/// leave the machine with a token nobody can reproduce. Adopting the phrase that is already
/// stored here is a no-op rather than a mass unpairing: the hash would be identical, so every
/// paired device's token still works and taking them away would be a lie about what changed.
pub fn adopt(phrase: &str) -> Result<usize, String> {
    adopt_at(&hash_path(), &devices_path(), phrase)
}

fn adopt_at(path: &Path, devices_file: &Path, phrase: &str) -> Result<usize, String> {
    let hash = hash_token(&derive_token(&derive_token_from_phrase_inner(phrase)?));

    let unchanged = read_hash(path).is_some_and(|found| found == hash);
    if unchanged {
        return Ok(0);
    }

    save_hash_at(path, &hash)?;
    let count = load_devices(devices_file).len();
    save_devices(devices_file, &[])?;
    Ok(count)
}

/// How long a pairing code is good for. Long enough to walk to another room and get a
/// browser open, short enough that a code left on a screen is not a standing invitation.
pub const PAIRING_CODE_TTL: u64 = 600;

/// How many characters a pairing code has. Eight from a 32-symbol alphabet is 40 bits --
/// against five attempts a minute and a ten-minute life, guessing one is not a strategy,
/// and it is short enough to read off a screen and type on a phone without a mistake.
const CODE_LENGTH: usize = 8;

/// No I, L, O or U: the first three are the characters people confuse with 1 and 0 when
/// copying by eye, and the fourth is left out so a code cannot spell an unfortunate word.
const CODE_ALPHABET: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

fn pair_code_path() -> PathBuf {
    crate::project_root()
        .join("backend")
        .join("serve_pair_code.json")
}

/// A code as typed, reduced to what it means. Case, the dash the screen shows it with, and
/// any spaces are presentation; and since I, L and O are not in the alphabet, someone who
/// types them plainly meant the 1 or the 0 they look like.
fn normalise_code(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| match c.to_ascii_uppercase() {
            'I' | 'L' => '1',
            'O' => '0',
            other => other,
        })
        .collect()
}

/// A pairing code on disk: its hash and when it stops working.
///
/// On disk rather than in the server's memory because the two are different processes --
/// the window mints the code and the `--serve --lan` child is the one that has to honour
/// it, exactly the split that made the phrase hash need re-reading.
#[derive(Serialize, Deserialize)]
struct PairingCode {
    hash: String,
    expires_at: u64,
}

fn read_pairing_code(path: &Path) -> Option<PairingCode> {
    let code: PairingCode = std::fs::read_to_string(path)
        .ok()
        .and_then(|json| serde_json::from_str(&json).ok())?;
    // An expired code is the same as no code. Returned as None rather than deleted, because
    // the process asking is often the server, and a read should not write.
    (code.expires_at > now_seconds()).then_some(code)
}

/// Makes a code that will let exactly one device pair, and says when it stops working.
///
/// A second call replaces the first: there is one code at a time, so a code read out loud
/// and then re-made cannot still be sitting there working.
pub fn mint_pairing_code() -> Result<(String, u64), String> {
    mint_pairing_code_at(&pair_code_path())
}

fn mint_pairing_code_at(path: &Path) -> Result<(String, u64), String> {
    let mut bytes = [0u8; CODE_LENGTH];
    getrandom::fill(&mut bytes)
        .map_err(|e| format!("could not read randomness to make a pairing code: {e}"))?;
    // Rejection-free because the alphabet is exactly 32 symbols and 256 is a multiple of it,
    // so every byte maps to a symbol with no bias.
    let code: String = bytes
        .iter()
        .map(|b| CODE_ALPHABET[(*b as usize) % CODE_ALPHABET.len()] as char)
        .collect();
    let expires_at = now_seconds() + PAIRING_CODE_TTL;

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("could not create {}: {e}", parent.display()))?;
    }
    let record = PairingCode {
        hash: hash_token(&code),
        expires_at,
    };
    let json = serde_json::to_string(&record)
        .map_err(|e| format!("could not write out the pairing code: {e}"))?;
    crate::paths::write_private(path, json)
        .map_err(|e| format!("could not save the pairing code to {}: {e}", path.display()))?;
    Ok((code, expires_at))
}

/// When the live pairing code stops working, or nothing when there is none. What the pane
/// counts down from, and the only thing about a code that can be asked twice -- the code
/// itself is shown by the press that made it, like the phrase.
pub fn pairing_code_expiry() -> Option<u64> {
    read_pairing_code(&pair_code_path()).map(|code| code.expires_at)
}

/// Throws the live code away. Called when a device has used it and when the operator leaves
/// the sequence, so a code outlives neither the pairing it was for nor the screen it was on.
pub fn clear_pairing_code() {
    let _ = std::fs::remove_file(pair_code_path());
}

/// Loads the device list on its own, for `aether1 devices` and `aether1 revoke`, which have
/// no server running and no phrase to check.
pub fn open_devices() -> Result<ServeAuth, String> {
    let (auth, _setup) = load_or_create_at(&hash_path(), &devices_path())?;
    Ok(auth)
}

/// Whether a pairing phrase has ever been set up here, asked without setting one up.
pub fn pairing_is_set_up() -> bool {
    hash_path().exists()
}

/// The paired devices, read straight off disk.
///
/// Deliberately not `open_devices`: that one generates a phrase when none exists yet, which
/// is right for `aether1 devices` (the operator asked about pairing) and wrong for the
/// Profile pane, which lists devices merely because Settings was opened. Minting a
/// credential should stay something somebody asked for.
pub fn paired_devices() -> Vec<DeviceSummary> {
    load_devices(&devices_path())
        .into_iter()
        .map(|device| DeviceSummary {
            id: device.id,
            label: device.label,
            paired_at: device.paired_at,
            owner: device.belongs,
        })
        .collect()
}

/// `aether1 revoke <id>`, done from the HUD. Works on the file rather than on a running
/// server's copy of the list, exactly as the CLI does -- a `--serve --lan` process notices
/// the file changed on its next request and stops honouring the token (see `Stamp`).
pub fn revoke_paired_device(id: &str) -> Result<Option<String>, String> {
    let path = devices_path();
    let mut devices = load_devices(&path);
    let Some(position) = devices.iter().position(|device| device.id == id) else {
        return Ok(None);
    };
    let removed = devices.remove(position);
    save_devices(&path, &devices)?;
    Ok(Some(removed.label))
}

/// `aether1 revoke all`, done from the HUD. The phrase is left alone, so each machine can
/// pair again with what the operator already has written down.
pub fn revoke_all_paired_devices() -> Result<usize, String> {
    let path = devices_path();
    let count = load_devices(&path).len();
    save_devices(&path, &[])?;
    Ok(count)
}

/// Turns a phrase someone typed in (e.g. into the HUD's pairing prompt) into the same token
/// `ServeAuth::accepts` would check -- this is what `/api/pair` calls to answer "does this
/// phrase work," without ever exposing the stored hash itself to the network.
pub fn derive_token_from_phrase(phrase: &str) -> Result<String, String> {
    derive_token_from_phrase_inner(phrase).map(|m| derive_token(&m))
}

/// The parse on its own, so `adopt` can hash the same token this derives without going
/// through a string and back.
fn derive_token_from_phrase_inner(phrase: &str) -> Result<Mnemonic, String> {
    Mnemonic::parse_normalized(phrase.trim())
        .map_err(|_| "that doesn't look like a valid pairing phrase".to_string())
}

/// How many wrong guesses an address gets before it is made to wait. Five is generous for
/// someone mistyping twelve words and hopeless for anyone working through a dictionary.
const MAX_FAILURES: u32 = 5;

/// Failures older than this stop counting, so a wrong phrase typed on Monday and another on
/// Friday never add up to a lockout.
const FAILURE_WINDOW: Duration = Duration::from_secs(60);

/// How long an address that exhausted its attempts is refused, correct phrase or not.
const LOCKOUT: Duration = Duration::from_secs(60);

/// A ceiling on how many addresses are tracked at once, because the key is chosen by whoever
/// is connecting: without it, a long enough run of attempts from changing addresses would
/// grow this map until the process ran out of memory, which is its own denial of service.
const MAX_TRACKED: usize = 1024;

struct Attempts {
    failures: u32,
    window_started: Instant,
    locked_until: Option<Instant>,
}

impl Attempts {
    /// True once nothing about this record can affect a decision any more, which is what
    /// makes it safe to drop when the table needs room.
    fn is_spent(&self, now: Instant) -> bool {
        self.locked_until.is_none_or(|until| now >= until)
            && now.duration_since(self.window_started) >= FAILURE_WINDOW
    }
}

/// Counts failed pairing attempts per address and refuses an address that has had too many.
///
/// The phrase is 128 bits, so this is not what stands between an attacker and the token --
/// nothing could work through that space regardless. What it stops is the cheaper attack the
/// entropy does not address: a client hammering the endpoint indefinitely, which costs this
/// machine real work per request and leaves no trace anyone would notice. It also makes the
/// claim in `WORD_COUNT`'s comment above true, which it was not before.
///
/// Keyed on the peer address rather than on anything the client sends, since a header can be
/// set to whatever an attacker likes. Behind a proxy every client would share one address and
/// so one budget, which is a reason not to put this behind a proxy rather than a reason to
/// trust `X-Forwarded-For`.
pub struct AttemptLimiter {
    attempts: Mutex<HashMap<IpAddr, Attempts>>,
}

impl Default for AttemptLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl AttemptLimiter {
    pub fn new() -> Self {
        Self {
            attempts: Mutex::new(HashMap::new()),
        }
    }

    /// How long this address must wait, or None if it may try now.
    pub fn retry_after(&self, ip: IpAddr) -> Option<Duration> {
        self.retry_after_at(ip, Instant::now())
    }

    pub fn record_failure(&self, ip: IpAddr) {
        self.record_failure_at(ip, Instant::now());
    }

    /// Clears an address's history. Someone who gets it right on the fourth go should not be
    /// one typo away from a lockout for the rest of the minute.
    pub fn record_success(&self, ip: IpAddr) {
        self.lock().remove(&ip);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<IpAddr, Attempts>> {
        // A poisoned lock here means another thread panicked mid-update. The data is a few
        // counters, none of it is sensitive, and refusing to serve because of it would turn
        // one panic into a dead auth endpoint -- so the guard is taken either way.
        self.attempts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn retry_after_at(&self, ip: IpAddr, now: Instant) -> Option<Duration> {
        let attempts = self.lock();
        if let Some(record) = attempts.get(&ip) {
            let until = record.locked_until?;
            return (until > now).then(|| until.duration_since(now));
        }
        // An address nobody has seen before is normally free to try. The exception is a
        // full table where every entry is a live lockout, which takes thousands of failures
        // in one minute to reach and means an attack is underway: rather than let the next
        // new address in unmetered, everyone waits until the first of those lockouts ends.
        // Refusing an unknown client is a real cost, but it is bounded, and the alternative
        // is a bypass that costs an attacker nothing more than another address.
        saturating_wait(&attempts, now)
    }

    fn record_failure_at(&self, ip: IpAddr, now: Instant) {
        let mut attempts = self.lock();
        prune(&mut attempts, now, ip);
        if !attempts.contains_key(&ip) && attempts.len() >= MAX_TRACKED {
            // No room was freed, so there is nothing to count against. `retry_after_at`
            // refuses this address anyway for as long as that stays true.
            return;
        }

        let record = attempts.entry(ip).or_insert(Attempts {
            failures: 0,
            window_started: now,
            locked_until: None,
        });

        // A lockout that has run out, or a window that has closed, starts the count again --
        // otherwise one lockout would make every later mistake an instant second one.
        let lock_expired = record.locked_until.is_some_and(|until| now >= until);
        if lock_expired || now.duration_since(record.window_started) >= FAILURE_WINDOW {
            record.failures = 0;
            record.window_started = now;
            record.locked_until = None;
        }

        record.failures += 1;
        if record.failures >= MAX_FAILURES {
            record.locked_until = Some(now + LOCKOUT);
        }
    }
}

/// Makes room in the table before a new address is added: spent records first, and only if
/// that is not enough, whichever *unlocked* address has been quiet longest.
///
/// A live lockout is never what gets dropped. Evicting one would hand an attacker the whole
/// mechanism for free -- fail five times, then fill the table from other addresses until the
/// record of those five failures is pushed out, and start again.
fn prune(attempts: &mut HashMap<IpAddr, Attempts>, now: Instant, incoming: IpAddr) {
    if attempts.len() < MAX_TRACKED || attempts.contains_key(&incoming) {
        return;
    }
    attempts.retain(|_, record| !record.is_spent(now));
    if attempts.len() < MAX_TRACKED {
        return;
    }
    let evictable = attempts
        .iter()
        .filter(|(_, record)| !is_locked(record, now))
        .min_by_key(|(_, record)| record.window_started)
        .map(|(ip, _)| *ip);
    if let Some(ip) = evictable {
        attempts.remove(&ip);
    }
}

fn is_locked(record: &Attempts, now: Instant) -> bool {
    record.locked_until.is_some_and(|until| until > now)
}

/// How long an unknown address must wait when the table is full and every entry in it is a
/// live lockout -- None whenever there is still room to track someone new.
fn saturating_wait(attempts: &HashMap<IpAddr, Attempts>, now: Instant) -> Option<Duration> {
    if attempts.len() < MAX_TRACKED {
        return None;
    }
    let earliest = attempts
        .values()
        .map(|record| record.locked_until.filter(|until| *until > now))
        .min()??;
    Some(earliest.duration_since(now))
}

/// How long a socket ticket is good for. One minute is long enough for a page to fetch one
/// and open a socket with it even on a slow network, and short enough that a handshake
/// written down somewhere -- the thing a device token in the same place was vulnerable to --
/// is worthless by the time anyone reads the log.
pub const TICKET_TTL: Duration = Duration::from_secs(60);

/// A ceiling on live tickets, for the same reason `MAX_TRACKED` exists: a paired device can
/// ask for as many as it likes, and each one costs memory for a minute.
///
/// Unlike the attempt limiter, dropping the oldest entry here is safe. There, the oldest
/// record was the live lockout, so evicting it erased the evidence of someone's failures.
/// A ticket is the opposite: losing one costs its holder a second request and gives an
/// attacker nothing, because a ticket that is gone is a ticket that is refused.
const MAX_TICKETS: usize = 1024;

struct Ticket {
    /// SHA-256 of the ticket, never the ticket. The store is in memory and dies with the
    /// process, but a core dump or a debugger attached to a running server is exactly the
    /// kind of place a live credential should not be sitting in plain text.
    hash: String,
    expires: Instant,
    /// Which device asked for it, so the socket it opens is that device's and not the
    /// owner's. See `TicketHolder`.
    holder: Option<TicketHolder>,
}

/// The device a socket ticket was issued to.
///
/// A socket handshake carries a ticket and no device token, so before members existed the
/// ticket could be anonymous: every caller was the owner. Now the token is what says whose a
/// request is, and a socket opened with a ticket that remembered nothing would be answered
/// as the owner's -- the household's chats through the one door that skipped the question.
/// So the ticket remembers the device it was minted for, and the socket is resolved from
/// that exactly as a request carrying the token would have been.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TicketHolder {
    pub owner: DeviceOwner,
    pub label: String,
}

/// What presenting a ticket came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Redeemed {
    /// Unknown, expired, or already spent.
    Refused,
    /// Good, and spent now. Carries the device it was minted for, when there was one.
    Accepted(Option<TicketHolder>),
}

/// The tickets a `/ws/*` handshake can be opened with: single-use, one minute old at most,
/// and issued only to a device that already holds a token.
///
/// A device token authenticates every other request that device makes and is good until
/// `aether1 revoke`. Carrying it in a WebSocket handshake meant a handshake someone wrote
/// down -- a proxy configured to log request headers, a browser's network trace pasted into
/// a bug report -- handed over lasting access. A ticket closes that: it buys one socket,
/// once, and a minute later it buys nothing.
///
/// In memory on purpose. A ticket outliving a restart would be a ticket the operator cannot
/// see or revoke, and a restart already drops every socket it could have opened.
pub struct TicketStore {
    live: Mutex<Vec<Ticket>>,
}

impl Default for TicketStore {
    fn default() -> Self {
        Self::new()
    }
}

impl TicketStore {
    pub fn new() -> Self {
        Self {
            live: Mutex::new(Vec::new()),
        }
    }

    /// Mints a ticket for no device in particular. What the tests of the store itself use.
    #[cfg(test)]
    pub fn mint(&self) -> Result<String, String> {
        self.mint_at(Instant::now())
    }

    #[cfg(test)]
    fn mint_at(&self, now: Instant) -> Result<String, String> {
        self.mint_held_at(now, None)
    }

    /// Mints a ticket for one device and returns it. Only the hash is kept, so this is the
    /// one and only moment the ticket itself exists on this side.
    pub fn mint_for(&self, holder: Option<TicketHolder>) -> Result<String, String> {
        self.mint_held_at(Instant::now(), holder)
    }

    /// `mint_for` with the clock passed in, so expiry can be tested without a test that
    /// sleeps for a minute -- the same split the attempt limiter uses for the same reason.
    fn mint_held_at(&self, now: Instant, holder: Option<TicketHolder>) -> Result<String, String> {
        let ticket = mint_secret("a socket ticket")?;
        let mut live = self.lock();
        Self::sweep(&mut live, now);
        // Expired entries are already gone, so anything still here is live and the oldest of
        // them is the one whose holder has had the longest to use it.
        while live.len() >= MAX_TICKETS {
            live.remove(0);
        }
        live.push(Ticket {
            hash: hash_token(&ticket),
            expires: now + TICKET_TTL,
            holder,
        });
        Ok(ticket)
    }

    /// Verifies a ticket and consumes it. True at most once per ticket, and only inside the
    /// TTL -- a replayed handshake gets `false` from the same call that let the first one
    /// through.
    #[cfg(test)]
    pub fn spend(&self, presented: &str) -> bool {
        self.spend_at(presented, Instant::now())
    }

    #[cfg(test)]
    fn spend_at(&self, presented: &str, now: Instant) -> bool {
        matches!(self.redeem_at(presented, now), Redeemed::Accepted(_))
    }

    /// `spend`, saying which device the ticket was minted for.
    pub fn redeem(&self, presented: &str) -> Redeemed {
        self.redeem_at(presented, Instant::now())
    }

    fn redeem_at(&self, presented: &str, now: Instant) -> Redeemed {
        let presented = hash_token(presented);
        let mut live = self.lock();
        // Swept before the comparison, not after: an expired ticket must not match even for
        // the instant between the sweep that would have dropped it and the next mint.
        Self::sweep(&mut live, now);
        // Every entry is compared even after a match, and the index is carried rather than
        // broken out on, so the time taken says nothing about which ticket matched or how
        // far down the list it was -- the same discipline as `accepts`.
        let mut found: Option<usize> = None;
        for (index, ticket) in live.iter().enumerate() {
            let matches = constant_time_eq(presented.as_bytes(), ticket.hash.as_bytes());
            found = if matches { Some(index) } else { found };
        }
        match found {
            Some(index) => Redeemed::Accepted(live.remove(index).holder),
            None => Redeemed::Refused,
        }
    }

    /// How many tickets could still be spent. A count rather than a list, so it gives
    /// nothing away -- but nothing reports it today, so it exists for the tests that have to
    /// prove the store does not grow without bound.
    #[cfg(test)]
    pub fn live_count(&self) -> usize {
        self.live_count_at(Instant::now())
    }

    #[cfg(test)]
    fn live_count_at(&self, now: Instant) -> usize {
        let mut live = self.lock();
        Self::sweep(&mut live, now);
        live.len()
    }

    fn sweep(live: &mut Vec<Ticket>, now: Instant) {
        live.retain(|ticket| ticket.expires > now);
    }

    /// A poisoned lock here would mean a panic while holding it, and the only thing held is a
    /// list of hashes. Recovering is strictly better than refusing every socket for the life
    /// of the process.
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Ticket>> {
        self.live.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("aether1_serve_auth_{name}_{}", std::process::id()))
    }

    /// The phrase file and the device list, both fresh, in a directory of this test's own.
    ///
    /// A directory rather than two file names, because `ServeAuth` keeps its pairing code
    /// *beside* the device list (`load_or_create_at`) and every device list used to sit
    /// directly in the system temp directory -- so the three tests that mint a code were
    /// sharing one `serve_pair_code.json` and spoiling each other's run. One of them had
    /// already worked around it on its own; this is that workaround, done once for all of
    /// them.
    fn temp_paths(name: &str) -> (PathBuf, PathBuf) {
        let dir = temp_path(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a directory for the test's own files");
        let hash = dir.join("serve_auth.hash");
        let devices = dir.join("serve_devices.json");
        (hash, devices)
    }

    /// Pairs a device the way `/api/pair` does and hands back its token.
    fn pair(auth: &ServeAuth, phrase: &str, label: &str) -> String {
        let token = derive_token_from_phrase(phrase).unwrap();
        assert!(auth.phrase_matches(&token), "the phrase should be accepted");
        auth.add_device(label, DeviceOwner::Owner).unwrap()
    }

    #[test]
    fn a_device_list_written_before_members_existed_reads_as_the_owners() {
        // The compatibility claim `DeviceOwner`'s docs make, as a test rather than a
        // sentence. Every device in such a file got its token by proving the pairing
        // phrase, and the phrase is the owner's own secret -- so reading these as the
        // owner's is the true answer as well as the one that keeps a working install
        // working. Reading them as shared would have quietly taken approval away from a
        // laptop the operator had already paired and been approving from.
        let (hash_file, devices_file) = temp_paths("devices_without_an_owner_field");
        let (auth, _) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let token = auth
            .add_device("an old laptop", DeviceOwner::Owner)
            .unwrap();

        // Rewrite the file the way an older build would have left it: no `belongs` at all.
        let stored = std::fs::read_to_string(&devices_file).unwrap();
        let mut rows: Vec<serde_json::Value> = serde_json::from_str(&stored).unwrap();
        for row in &mut rows {
            row.as_object_mut().unwrap().remove("belongs");
        }
        assert!(!serde_json::to_string(&rows).unwrap().contains("belongs"));
        std::fs::write(&devices_file, serde_json::to_string(&rows).unwrap()).unwrap();

        let (reloaded, _) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let device = reloaded
            .identify(&token)
            .expect("the device should still be paired across the upgrade");
        assert_eq!(device.owner, DeviceOwner::Owner);
        assert_eq!(device.label, "an old laptop");
    }

    #[test]
    fn identifying_a_device_says_whose_it_is_and_an_unknown_token_says_nothing() {
        let (hash_file, devices_file) = temp_paths("identify_says_whose");
        let (auth, _) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let mine = auth.add_device("my phone", DeviceOwner::Owner).unwrap();
        let theirs = auth
            .add_device("Millie's tablet", DeviceOwner::Member("m1".to_string()))
            .unwrap();
        let screen = auth
            .add_device("kitchen screen", DeviceOwner::Shared)
            .unwrap();

        assert_eq!(auth.identify(&mine).unwrap().owner, DeviceOwner::Owner);
        assert_eq!(
            auth.identify(&theirs).unwrap().owner,
            DeviceOwner::Member("m1".to_string())
        );
        assert_eq!(auth.identify(&screen).unwrap().owner, DeviceOwner::Shared);
        assert!(auth.identify("not a token anybody minted").is_none());
    }

    #[test]
    fn whose_a_device_is_can_be_changed_and_only_from_outside_it() {
        // A device can ask to be trusted *less* when it pairs; raising one is this call,
        // which the owner makes about the device rather than the device making about
        // itself. Nothing a device presents reaches here.
        let (hash_file, devices_file) = temp_paths("set_device_owner");
        let (auth, _) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let token = auth
            .add_device("kitchen screen", DeviceOwner::Shared)
            .unwrap();
        let id = auth.identify(&token).map(|_| {
            auth.list_devices()
                .into_iter()
                .find(|device| device.label == "kitchen screen")
                .unwrap()
                .id
        });
        let id = id.unwrap();

        assert!(auth
            .set_device_owner(&id, DeviceOwner::Member("m1".to_string()))
            .unwrap());
        assert_eq!(
            auth.identify(&token).unwrap().owner,
            DeviceOwner::Member("m1".to_string())
        );

        // And a device that is not there is said not to be, rather than silently nothing.
        assert!(!auth
            .set_device_owner("nosuchid", DeviceOwner::Shared)
            .unwrap());
    }

    #[test]
    fn a_devices_owner_survives_being_written_and_read_back() {
        // The record is a file that another process reads, so the enum has to round-trip
        // through JSON rather than only through memory.
        let (hash_file, devices_file) = temp_paths("device_owner_round_trip");
        let (auth, _) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let token = auth
            .add_device("Millie's tablet", DeviceOwner::Member("m1".to_string()))
            .unwrap();
        drop(auth);

        let (reloaded, _) = load_or_create_at(&hash_file, &devices_file).unwrap();
        assert_eq!(
            reloaded.identify(&token).unwrap().owner,
            DeviceOwner::Member("m1".to_string())
        );
    }

    /// The fingerprints of two machines, as `serve_tls::fingerprint` formats them.
    const THIS_MACHINE: &str =
        "1A2B3C4D 5E6F7081 92A3B4C5 D6E7F809 1A2B3C4D 5E6F7081 92A3B4C5 D6E7F809";
    const AN_IMPOSTOR: &str =
        "99887766 55443322 11009988 77665544 33221100 99887766 55443322 11009988";

    /// What the scenario this binding exists for actually looks like, with nothing mocked
    /// but the two fingerprints.
    ///
    /// Machines are found over DNS-SD, which anyone on the network can answer in anyone
    /// else's name. So an impostor appears in the scan list, the operator pairs with it,
    /// and it comes away with whatever was sent. Before binding that was the phrase in the
    /// clear, and the phrase is the standing credential: the impostor could then pair with
    /// the real machine whenever it liked. What it comes away with now is a proof salted
    /// with *its own* certificate, which the real machine cannot accept -- and this is the
    /// test that says so.
    #[test]
    fn a_proof_collected_by_an_impostor_is_no_use_against_the_real_machine() {
        let (hash_file, devices_file) = temp_paths("impostor_phrase");
        let (auth, setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let phrase = match setup {
            Setup::New { phrase } => phrase,
            Setup::Existing => panic!("a fresh path should be new"),
        };
        let hash = phrase_credential_hash(&phrase).unwrap();

        // The operator pairs with something that answered in the real machine's name. This
        // is everything that machine learns.
        let collected = bind_to_certificate(&hash, AN_IMPOSTOR);

        assert!(
            !auth.phrase_proof_matches(&collected, THIS_MACHINE),
            "a proof made for another certificate must not open this machine"
        );
        // And the proof the real machine would accept is one the impostor cannot make,
        // because making it needs the phrase, which never left the operator's machine.
        assert!(
            auth.phrase_proof_matches(&bind_to_certificate(&hash, THIS_MACHINE), THIS_MACHINE),
            "the phrase bound to this machine should pair"
        );
    }

    /// The same for the one-time code. It is the smaller prize -- single use, ten minutes --
    /// but an impostor that collects one inside its life spends it for a device token,
    /// which is standing access by another route.
    #[test]
    fn a_code_collected_by_an_impostor_is_no_use_either() {
        let (hash_file, devices_file) = temp_paths("impostor_code");
        let dir = devices_file.parent().unwrap().to_path_buf();
        let (auth, _setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let (code, _expires) = mint_pairing_code_at(&dir.join("serve_pair_code.json")).unwrap();
        let hash = code_credential_hash(&code);

        assert!(
            !auth.code_proof_matches(&bind_to_certificate(&hash, AN_IMPOSTOR), THIS_MACHINE),
            "a code proof made for another certificate must not open this machine"
        );
        assert!(
            auth.code_proof_matches(&bind_to_certificate(&hash, THIS_MACHINE), THIS_MACHINE),
            "the code bound to this machine should pair"
        );
    }

    /// The credential itself, offered where a proof belongs, is not a proof. Worth stating
    /// outright: the whole point is that the thing that used to travel no longer works.
    #[test]
    fn the_credential_in_the_clear_is_not_a_proof() {
        let (hash_file, devices_file) = temp_paths("clear_is_not_proof");
        let (auth, setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let phrase = match setup {
            Setup::New { phrase } => phrase,
            Setup::Existing => panic!("a fresh path should be new"),
        };

        assert!(!auth.phrase_proof_matches(&phrase, THIS_MACHINE));
        assert!(
            !auth.phrase_proof_matches(&derive_token_from_phrase(&phrase).unwrap(), THIS_MACHINE)
        );
        assert!(!auth.phrase_proof_matches(&phrase_credential_hash(&phrase).unwrap(), THIS_MACHINE));
    }

    /// A fingerprint is read off a screen and typed, or copied with whatever spacing came
    /// with it. Both ends reduce it to the hex it means, so none of that changes the proof.
    #[test]
    fn how_a_fingerprint_is_written_does_not_change_the_proof() {
        let hash = "abc123";
        let grouped = bind_to_certificate(hash, THIS_MACHINE);
        assert_eq!(
            grouped,
            bind_to_certificate(hash, &THIS_MACHINE.replace(' ', ""))
        );
        assert_eq!(
            grouped,
            bind_to_certificate(hash, &THIS_MACHINE.to_lowercase())
        );
        assert_eq!(
            grouped,
            bind_to_certificate(hash, &format!("  {THIS_MACHINE}  \n"))
        );
        // A different certificate is a different proof, which is the entire mechanism.
        assert_ne!(grouped, bind_to_certificate(hash, AN_IMPOSTOR));
    }

    /// No certificate means no proof, rather than a proof bound to nothing. A machine with
    /// no fingerprint to bind to cannot be told apart from any other, so this fails closed.
    #[test]
    fn with_no_fingerprint_there_is_no_proof_and_nothing_matches() {
        let (hash_file, devices_file) = temp_paths("no_fingerprint");
        let (auth, setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let phrase = match setup {
            Setup::New { phrase } => phrase,
            Setup::Existing => panic!("a fresh path should be new"),
        };
        let hash = phrase_credential_hash(&phrase).unwrap();

        assert_eq!(bind_to_certificate(&hash, ""), "");
        assert_eq!(bind_to_certificate(&hash, "no hex in this string"), "");
        // A sentence with a few hex letters in it is not a fingerprint either, which is
        // what the length check is for.
        assert_eq!(bind_to_certificate(&hash, "paired with the laptop"), "");
        // Nor is half a fingerprint, or two of them run together.
        assert_eq!(bind_to_certificate(&hash, &THIS_MACHINE[..20]), "");
        assert_eq!(
            bind_to_certificate(&hash, &format!("{THIS_MACHINE}{THIS_MACHINE}")),
            ""
        );
        assert_eq!(bind_to_certificate("", THIS_MACHINE), "");
        // An empty proof against an empty fingerprint must not read as two empty strings
        // being equal.
        assert!(!auth.phrase_proof_matches("", ""));
        assert!(!auth.phrase_proof_matches(&bind_to_certificate(&hash, THIS_MACHINE), ""));
    }

    /// The bug that made "connecting via LAN doesn't work, regardless of the phrase" true:
    /// the pane writes the hash from the window's process while `--serve --lan` runs in a
    /// child of it, so a phrase minted or adopted after the server started was checked
    /// against the hash the server read at boot. Every device then got "wrong pairing
    /// phrase" for the phrase the pane had just shown, and the *old* phrase still worked.
    #[test]
    fn a_phrase_changed_while_the_server_runs_is_the_one_it_checks() {
        let (hash_file, devices_file) = temp_paths("phrase_reload");

        // A server comes up and reads the phrase that exists now.
        let (auth, setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let first = match setup {
            Setup::New { phrase } => phrase,
            Setup::Existing => panic!("a fresh path should be new"),
        };
        assert!(auth.phrase_matches(&derive_token_from_phrase(&first).unwrap()));

        // Another process rotates it -- `aether1 pair`, or the pane's New phrase button.
        // The file's length never changes (a hash is a fixed width), so only the modified
        // time distinguishes it; sleep past the filesystem's resolution rather than trust it.
        std::thread::sleep(Duration::from_millis(1100));
        let (second, _hash) = generate_and_save_at(&hash_file).unwrap();

        assert!(
            auth.phrase_matches(&derive_token_from_phrase(&second).unwrap()),
            "the running server should take the phrase that was just made"
        );
        assert!(
            !auth.phrase_matches(&derive_token_from_phrase(&first).unwrap()),
            "and should stop taking the one it replaced"
        );

        let _ = std::fs::remove_file(&hash_file);
        let _ = std::fs::remove_file(&devices_file);
    }

    /// A hash file that has gone missing must not turn into a server that accepts anything,
    /// nor one that has forgotten the phrase it was serving a moment ago.
    #[test]
    fn a_vanished_hash_file_leaves_the_phrase_it_was_serving_in_place() {
        let (hash_file, devices_file) = temp_paths("phrase_vanished");
        let (auth, setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let phrase = match setup {
            Setup::New { phrase } => phrase,
            Setup::Existing => panic!("a fresh path should be new"),
        };

        let _ = std::fs::remove_file(&hash_file);
        assert!(
            auth.phrase_matches(&derive_token_from_phrase(&phrase).unwrap()),
            "the phrase already loaded should keep working"
        );
        assert!(!auth.phrase_matches("not the token at all"));

        let _ = std::fs::remove_file(&devices_file);
    }

    /// A code is good once. The whole reason it can be shown on a screen and read across a
    /// room is that using it takes it out of circulation.
    #[test]
    fn a_pairing_code_lets_one_device_in_and_then_stops() {
        let (hash_file, devices_file) = temp_paths("code_once");
        let (auth, _setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let code_file = devices_file.parent().unwrap().join("serve_pair_code.json");

        let (code, expires_at) = mint_pairing_code_at(&code_file).unwrap();
        assert_eq!(code.len(), CODE_LENGTH);
        assert!(
            expires_at > now_seconds(),
            "a fresh code should be in the future"
        );
        assert!(auth.code_matches(&code));
        // How it is shown and how it is typed are not how it is stored.
        assert!(auth.code_matches(&format!("{}-{}", &code[..4], &code[4..]).to_lowercase()));

        auth.spend_code();
        assert!(
            !auth.code_matches(&code),
            "a spent code must not work twice"
        );

        let _ = std::fs::remove_file(&hash_file);
        let _ = std::fs::remove_file(&devices_file);
        let _ = std::fs::remove_file(&code_file);
    }

    /// A code left on a screen stops being an invitation by itself, with nothing having to
    /// remember to take it away.
    #[test]
    fn a_pairing_code_stops_working_when_it_runs_out() {
        let (hash_file, devices_file) = temp_paths("code_expiry");
        let (auth, _setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let code_file = devices_file.parent().unwrap().join("serve_pair_code.json");

        let (code, _) = mint_pairing_code_at(&code_file).unwrap();
        assert!(auth.code_matches(&code));

        // Written back with an expiry in the past, which is what waiting ten minutes does.
        let expired = serde_json::to_string(&PairingCode {
            hash: hash_token(&code),
            expires_at: now_seconds() - 1,
        })
        .unwrap();
        std::fs::write(&code_file, expired).unwrap();
        assert!(
            !auth.code_matches(&code),
            "an expired code must not let anyone in"
        );
        assert!(!auth.code_matches("anything else at all"));

        let _ = std::fs::remove_file(&hash_file);
        let _ = std::fs::remove_file(&devices_file);
        let _ = std::fs::remove_file(&code_file);
    }

    /// The characters left out of the alphabet are the ones people mistake for others, so
    /// what they plainly meant is what is read -- but nothing beyond that is forgiven.
    #[test]
    fn a_code_is_read_as_typed_not_as_it_looks() {
        assert_eq!(normalise_code("abcd-efgh"), "ABCDEFGH");
        assert_eq!(normalise_code(" IL O 1234 "), "110".to_string() + "1234");
        assert_ne!(normalise_code("ABCDEFGH"), normalise_code("ABCDEFGJ"));
        for symbol in CODE_ALPHABET {
            let c = *symbol as char;
            assert!(
                !"ILOU".contains(c),
                "{c} is too easy to misread to be in a code"
            );
        }
    }

    #[test]
    fn a_phrase_from_another_machine_is_adopted_and_unpairs_what_was_there() {
        let (hash_file, devices_file) = temp_paths("adopt");

        // The other machine's phrase, made the way that machine would have made it.
        let (elsewhere, other_file) = temp_paths("adopt_elsewhere");
        let (their_phrase, their_hash) = generate_and_save_at(&elsewhere).unwrap();
        let _ = std::fs::remove_file(&other_file);

        // This machine starts with a phrase of its own and a device paired to it.
        let (auth, setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let mine = match setup {
            Setup::New { phrase } => phrase,
            Setup::Existing => panic!("a fresh path should be new"),
        };
        pair(&auth, &mine, "laptop");

        let unpaired = adopt_at(&hash_file, &devices_file, &their_phrase).unwrap();
        assert_eq!(
            unpaired, 1,
            "the device on the old phrase should be cut off"
        );
        assert_eq!(
            std::fs::read_to_string(&hash_file).unwrap(),
            their_hash,
            "the stored hash should be the one the other machine's phrase derives"
        );

        // And the adopted phrase is now the one that opens the door here.
        let (auth, _) = load_or_create_at(&hash_file, &devices_file).unwrap();
        assert!(auth.phrase_matches(&derive_token_from_phrase(&their_phrase).unwrap()));
        assert!(!auth.phrase_matches(&derive_token_from_phrase(&mine).unwrap()));
        assert!(auth.list_devices().is_empty());

        let _ = std::fs::remove_file(&hash_file);
        let _ = std::fs::remove_file(&devices_file);
        let _ = std::fs::remove_file(&elsewhere);
    }

    #[test]
    fn adopting_the_phrase_already_stored_here_leaves_paired_devices_alone() {
        let (hash_file, devices_file) = temp_paths("adopt_same");

        let (auth, setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let mine = match setup {
            Setup::New { phrase } => phrase,
            Setup::Existing => panic!("a fresh path should be new"),
        };
        let token = pair(&auth, &mine, "phone");

        // Typing in the words this machine already answers to changes nothing, so it must not
        // be reported or acted on as a rotation.
        assert_eq!(adopt_at(&hash_file, &devices_file, &mine).unwrap(), 0);
        let (auth, _) = load_or_create_at(&hash_file, &devices_file).unwrap();
        assert!(
            auth.identify(&token).is_some(),
            "the paired device should still be let in"
        );

        let _ = std::fs::remove_file(&hash_file);
        let _ = std::fs::remove_file(&devices_file);
    }

    #[test]
    fn a_phrase_that_is_not_a_mnemonic_is_refused_before_anything_is_written() {
        let (hash_file, devices_file) = temp_paths("adopt_bad");

        let (auth, setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let mine = match setup {
            Setup::New { phrase } => phrase,
            Setup::Existing => panic!("a fresh path should be new"),
        };
        let token = pair(&auth, &mine, "tablet");
        let before = std::fs::read_to_string(&hash_file).unwrap();

        assert!(adopt_at(&hash_file, &devices_file, "not twelve real words at all").is_err());
        assert_eq!(std::fs::read_to_string(&hash_file).unwrap(), before);
        let (auth, _) = load_or_create_at(&hash_file, &devices_file).unwrap();
        assert!(
            auth.identify(&token).is_some(),
            "a refused phrase must cut nobody off"
        );

        let _ = std::fs::remove_file(&hash_file);
        let _ = std::fs::remove_file(&devices_file);
    }

    #[test]
    fn a_fresh_path_generates_a_phrase_and_saves_only_its_hash() {
        let (hash_file, devices_file) = temp_paths("fresh");

        let (auth, setup) =
            load_or_create_at(&hash_file, &devices_file).expect("should generate a fresh token");
        let phrase = match setup {
            Setup::New { phrase } => phrase,
            Setup::Existing => panic!("a path with nothing on it should be treated as new"),
        };
        assert_eq!(phrase.split_whitespace().count(), WORD_COUNT);

        let on_disk = std::fs::read_to_string(&hash_file).unwrap();
        assert!(
            !on_disk.contains(' '),
            "the phrase must never be written to disk, only its derived hash"
        );

        let token = pair(&auth, &phrase, "a laptop");
        assert!(auth.identify(&token).is_some());
    }

    #[test]
    fn a_saved_token_is_loaded_rather_than_regenerated() {
        let (hash_file, devices_file) = temp_paths("existing");

        let (first, first_setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let Setup::New { phrase } = first_setup else {
            panic!("a path with nothing on it should be treated as new")
        };
        let device_token = pair(&first, &phrase, "a laptop");

        let (auth, second_setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        assert!(matches!(second_setup, Setup::Existing));

        // A device paired before the restart must still be paired after it -- reloading is
        // not a reason to make someone dig the phrase out again.
        assert!(auth.identify(&device_token).is_some());
        assert_eq!(auth.list_devices().len(), 1);
    }

    #[test]
    fn the_wrong_phrase_is_rejected() {
        let (hash_file, devices_file) = temp_paths("wrong-phrase");

        let (auth, setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let Setup::New { phrase } = setup else {
            panic!("expected a freshly generated phrase")
        };
        assert!(auth.phrase_matches(&derive_token_from_phrase(&phrase).unwrap()));

        let wrong_mnemonic = Mnemonic::generate(WORD_COUNT).unwrap();
        let wrong_token = derive_token(&wrong_mnemonic);
        assert!(!auth.phrase_matches(&wrong_token));
        assert!(!auth.identify(&wrong_token).is_some());
    }

    #[test]
    fn the_phrase_opens_the_door_but_is_not_a_key() {
        let (hash_file, devices_file) = temp_paths("phrase-not-a-key");

        let (auth, setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let Setup::New { phrase } = setup else {
            panic!("expected a freshly generated phrase")
        };
        let phrase_token = derive_token_from_phrase(&phrase).unwrap();

        // The phrase is what lets a new device in. It is not itself a credential: if it
        // were, every device would be carrying the same one again and revoking a single
        // machine would be impossible.
        assert!(auth.phrase_matches(&phrase_token));
        assert!(
            !auth.identify(&phrase_token).is_some(),
            "the phrase-derived token must not work as a device token"
        );
    }

    #[test]
    fn each_device_gets_its_own_token() {
        let (hash_file, devices_file) = temp_paths("per-device");

        let (auth, setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let Setup::New { phrase } = setup else {
            panic!("expected a freshly generated phrase")
        };

        let laptop = pair(&auth, &phrase, "the laptop");
        let phone = pair(&auth, &phrase, "the phone");

        assert_ne!(laptop, phone, "two devices must not share a token");
        assert!(auth.identify(&laptop).is_some());
        assert!(auth.identify(&phone).is_some());
        assert_eq!(auth.list_devices().len(), 2);
    }

    #[test]
    fn revoking_one_device_leaves_the_others_alone() {
        let (hash_file, devices_file) = temp_paths("revoke-one");

        let (auth, setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let Setup::New { phrase } = setup else {
            panic!("expected a freshly generated phrase")
        };
        let laptop = pair(&auth, &phrase, "the laptop");
        let phone = pair(&auth, &phrase, "the phone");

        let lost = auth
            .list_devices()
            .into_iter()
            .find(|device| device.label == "the phone")
            .expect("the phone should be listed");
        assert_eq!(
            auth.revoke_device(&lost.id).unwrap().as_deref(),
            Some("the phone")
        );

        assert!(
            !auth.identify(&phone).is_some(),
            "the revoked device must be locked out"
        );
        assert!(
            auth.identify(&laptop).is_some(),
            "this is the whole point: the other machines keep working"
        );

        // And it survives a restart, rather than coming back when the list is reloaded.
        let (reloaded, _) = load_or_create_at(&hash_file, &devices_file).unwrap();
        assert!(!reloaded.identify(&phone).is_some());
        assert!(reloaded.identify(&laptop).is_some());
    }

    #[test]
    fn revoking_an_id_that_is_not_there_says_so() {
        let (hash_file, devices_file) = temp_paths("revoke-missing");
        let (auth, _) = load_or_create_at(&hash_file, &devices_file).unwrap();
        assert_eq!(auth.revoke_device("nosuchid").unwrap(), None);
    }

    #[test]
    fn revoking_everything_unpairs_every_device() {
        let (hash_file, devices_file) = temp_paths("revoke-all");

        let (auth, setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let Setup::New { phrase } = setup else {
            panic!("expected a freshly generated phrase")
        };
        let laptop = pair(&auth, &phrase, "the laptop");
        let phone = pair(&auth, &phrase, "the phone");

        assert_eq!(auth.revoke_all_devices().unwrap(), 2);
        assert!(!auth.identify(&laptop).is_some());
        assert!(!auth.identify(&phone).is_some());
        assert!(auth.list_devices().is_empty());
    }

    #[test]
    fn a_revocation_from_another_process_takes_hold_without_a_restart() {
        let (hash_file, devices_file) = temp_paths("cross-process-revoke");

        // The running server.
        let (server, setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let Setup::New { phrase } = setup else {
            panic!("a fresh path should be new");
        };
        let laptop = pair(&server, &phrase, "the laptop");
        let phone = pair(&server, &phrase, "the phone");
        assert!(server.identify(&phone).is_some());

        // `aether1 revoke` is a separate process, so it reads the same files fresh, revokes,
        // and exits. The server is still running and still holds its own copy of the list.
        let (cli, _) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let id = cli
            .list_devices()
            .into_iter()
            .find(|device| device.label == "the phone")
            .expect("the phone should be listed")
            .id;
        assert_eq!(
            cli.revoke_device(&id).unwrap().as_deref(),
            Some("the phone")
        );

        assert!(
            !server.identify(&phone).is_some(),
            "a revoked device must be shut out on its next request, not at the next restart"
        );
        assert!(
            server.identify(&laptop).is_some(),
            "and the machines that were not revoked must not be disturbed by the reload"
        );
    }

    #[test]
    fn a_device_paired_before_this_existed_keeps_working() {
        let (hash_file, devices_file) = temp_paths("migration");

        // An install from before device tokens: a phrase on disk, no device list, and one
        // credential in the wild -- the token the phrase derives to.
        let (phrase, _hash) = generate_and_save_at(&hash_file).unwrap();
        let old_token = derive_token_from_phrase(&phrase).unwrap();

        let (auth, setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        assert!(matches!(setup, Setup::Existing));
        assert!(
            auth.identify(&old_token).is_some(),
            "upgrading must not silently lock out the machines already paired"
        );

        // And it is a device like any other, so it can be revoked once they have paired
        // again rather than being a permanent exception.
        let legacy = auth.list_devices().pop().expect("should be listed");
        auth.revoke_device(&legacy.id).unwrap();
        assert!(!auth.identify(&old_token).is_some());
    }

    #[test]
    fn a_label_from_the_network_is_not_taken_at_its_word() {
        assert_eq!(tidy_label("  a   laptop \n"), "a laptop");
        assert_eq!(tidy_label("two\nlines"), "two lines");
        assert_eq!(tidy_label("   "), "an unnamed device");
        assert_eq!(tidy_label(&"x".repeat(500)).chars().count(), 60);
    }

    #[test]
    fn rotating_invalidates_the_previous_phrase() {
        let (hash_file, devices_file) = temp_paths("rotate");

        let (auth, setup) = load_or_create_at(&hash_file, &devices_file).unwrap();
        let Setup::New { phrase: old_phrase } = setup else {
            panic!("expected a freshly generated phrase")
        };
        let old_device = pair(&auth, &old_phrase, "a laptop");

        let (new_phrase, _new_hash) = generate_and_save_at(&hash_file).unwrap();
        assert_ne!(old_phrase, new_phrase);
        auth.revoke_all_devices().unwrap();

        let (reloaded, _) = load_or_create_at(&hash_file, &devices_file).unwrap();
        assert!(
            !reloaded.identify(&old_device).is_some(),
            "a device paired under the old phrase must not outlive it"
        );
        assert!(reloaded.phrase_matches(&derive_token_from_phrase(&new_phrase).unwrap()));
    }

    #[test]
    fn an_invalid_phrase_is_reported_rather_than_panicking() {
        assert!(derive_token_from_phrase("not a real bip39 phrase at all").is_err());
    }

    fn ip(last: u8) -> IpAddr {
        IpAddr::from([192, 168, 1, last])
    }

    #[test]
    fn an_address_is_locked_out_once_it_runs_out_of_attempts() {
        let limiter = AttemptLimiter::new();
        let now = Instant::now();
        let client = ip(10);

        for _ in 1..MAX_FAILURES {
            limiter.record_failure_at(client, now);
            assert!(
                limiter.retry_after_at(client, now).is_none(),
                "a typo before the last one must not lock anyone out"
            );
        }

        limiter.record_failure_at(client, now);
        let wait = limiter
            .retry_after_at(client, now)
            .expect("the last attempt should have locked this address out");
        assert!(wait <= LOCKOUT && wait > Duration::ZERO);
    }

    #[test]
    fn the_lockout_ends_by_itself() {
        let limiter = AttemptLimiter::new();
        let now = Instant::now();
        let client = ip(11);

        for _ in 0..MAX_FAILURES {
            limiter.record_failure_at(client, now);
        }
        assert!(limiter.retry_after_at(client, now).is_some());
        assert!(limiter.retry_after_at(client, now + LOCKOUT).is_none());
    }

    #[test]
    fn a_lockout_that_expired_starts_the_count_over() {
        let limiter = AttemptLimiter::new();
        let now = Instant::now();
        let client = ip(12);

        for _ in 0..MAX_FAILURES {
            limiter.record_failure_at(client, now);
        }
        // One wrong guess after the wait is over must not walk straight back into a lockout.
        let later = now + LOCKOUT;
        limiter.record_failure_at(client, later);
        assert!(limiter.retry_after_at(client, later).is_none());
    }

    #[test]
    fn failures_spread_past_the_window_never_add_up() {
        let limiter = AttemptLimiter::new();
        let mut now = Instant::now();
        let client = ip(13);

        for _ in 0..MAX_FAILURES * 3 {
            limiter.record_failure_at(client, now);
            assert!(
                limiter.retry_after_at(client, now).is_none(),
                "attempts a full window apart are not an attack"
            );
            now += FAILURE_WINDOW;
        }
    }

    #[test]
    fn getting_it_right_clears_what_came_before() {
        let limiter = AttemptLimiter::new();
        let now = Instant::now();
        let client = ip(14);

        for _ in 1..MAX_FAILURES {
            limiter.record_failure_at(client, now);
        }
        limiter.record_success(client);

        // Having been forgiven, this address gets its whole budget back rather than being
        // one typo from a lockout for the rest of the minute.
        for _ in 1..MAX_FAILURES {
            limiter.record_failure_at(client, now);
            assert!(limiter.retry_after_at(client, now).is_none());
        }
    }

    #[test]
    fn one_address_locking_itself_out_does_not_lock_out_another() {
        let limiter = AttemptLimiter::new();
        let now = Instant::now();

        for _ in 0..MAX_FAILURES {
            limiter.record_failure_at(ip(15), now);
        }
        assert!(limiter.retry_after_at(ip(15), now).is_some());
        assert!(
            limiter.retry_after_at(ip(16), now).is_none(),
            "a neighbour mistyping the phrase must not shut this machine out"
        );
    }

    #[test]
    fn the_table_stays_bounded_however_many_addresses_turn_up() {
        let limiter = AttemptLimiter::new();
        let now = Instant::now();

        for n in 0..(MAX_TRACKED as u32 * 2) {
            limiter.record_failure_at(IpAddr::from(n.to_be_bytes()), now);
        }
        assert!(limiter.lock().len() <= MAX_TRACKED);
    }

    #[test]
    fn a_locked_out_address_survives_the_table_filling_up() {
        let limiter = AttemptLimiter::new();
        let now = Instant::now();
        let client = ip(17);

        for _ in 0..MAX_FAILURES {
            limiter.record_failure_at(client, now);
        }
        // Pruning evicts the quietest record, and this one's window started first, so the
        // guard is that a live lockout is never what gets dropped to make room.
        for n in 0..(MAX_TRACKED as u32) {
            limiter.record_failure_at(IpAddr::from(n.to_be_bytes()), now + Duration::from_secs(1));
        }
        assert!(
            limiter.retry_after_at(client, now).is_some(),
            "a lockout must not be evictable by flooding the table"
        );
    }

    #[test]
    fn an_unknown_address_is_free_to_try_while_the_table_has_room() {
        let limiter = AttemptLimiter::new();
        let now = Instant::now();

        // One address locked out is nothing like a saturated table, and must not make the
        // rest of the house wait.
        for _ in 0..MAX_FAILURES {
            limiter.record_failure_at(ip(18), now);
        }
        assert!(limiter.retry_after_at(ip(19), now).is_none());
    }

    #[test]
    fn a_table_full_of_live_lockouts_makes_everyone_wait() {
        let limiter = AttemptLimiter::new();
        let now = Instant::now();

        for n in 0..(MAX_TRACKED as u32) {
            let attacker = IpAddr::from(n.to_be_bytes());
            for _ in 0..MAX_FAILURES {
                limiter.record_failure_at(attacker, now);
            }
        }

        let wait = limiter
            .retry_after_at(ip(20), now)
            .expect("a table of nothing but live lockouts should refuse a new address");
        assert!(wait <= LOCKOUT);
        // And it lets go on its own once those lockouts run out.
        assert!(limiter.retry_after_at(ip(20), now + LOCKOUT).is_none());
    }

    #[test]
    fn constant_time_eq_matches_naive_equality() {
        assert!(constant_time_eq(b"same", b"same"));
        assert!(!constant_time_eq(b"same", b"diff"));
        assert!(!constant_time_eq(b"short", b"longer-string"));
    }

    /// The whole reason tickets exist. A handshake someone wrote down -- a proxy logging
    /// request headers, a network trace in a bug report -- used to carry the device token,
    /// which opened everything until it was revoked. Replaying it now opens nothing, because
    /// the first socket spent the ticket.
    #[test]
    fn a_ticket_remembers_the_device_it_was_minted_for() {
        // A socket is opened with a ticket and no token, so the ticket is the only thing that
        // can say whose the socket is. Without this a member's socket is the owner's.
        let store = TicketStore::new();
        let theirs = TicketHolder {
            owner: DeviceOwner::Member("m1".to_string()),
            label: "Millie's tablet".to_string(),
        };
        let ticket = store
            .mint_for(Some(theirs.clone()))
            .expect("a ticket to mint");
        assert_eq!(store.redeem(&ticket), Redeemed::Accepted(Some(theirs)));
        assert_eq!(store.redeem(&ticket), Redeemed::Refused, "and only once");
    }

    #[test]
    fn a_ticket_opens_one_socket_and_a_replay_opens_none() {
        let store = TicketStore::new();
        let ticket = store.mint().expect("a ticket to mint");

        assert!(store.spend(&ticket), "the first handshake should be let in");
        assert!(
            !store.spend(&ticket),
            "replaying the same handshake must be refused"
        );
        // And again, in case the refusal was the thing that put it back.
        assert!(!store.spend(&ticket));
        assert_eq!(store.live_count(), 0);
    }

    /// A ticket is worthless once a minute has passed, which is what makes a logged
    /// handshake worthless. Tested against an injected clock rather than a sleeping test.
    #[test]
    fn a_ticket_expires_and_is_refused_after_that() {
        let store = TicketStore::new();
        let issued = Instant::now();
        let ticket = store.mint_at(issued).expect("a ticket to mint");

        // Good right up to the deadline.
        assert_eq!(
            store.live_count_at(issued + TICKET_TTL - Duration::from_millis(1)),
            1
        );
        // And gone the moment it is reached, not merely some time after.
        assert!(!store.spend_at(&ticket, issued + TICKET_TTL));
        assert_eq!(store.live_count_at(issued), 0);
    }

    /// A ticket that was never issued is not a ticket, however well formed it looks.
    #[test]
    fn an_unissued_ticket_is_refused() {
        let store = TicketStore::new();
        let real = store.mint().expect("a ticket to mint");

        assert!(!store.spend(&"a".repeat(64)));
        assert!(!store.spend(""));
        // And refusing those did not disturb the one that was issued.
        assert!(store.spend(&real));
    }

    /// Several devices, or one device reconnecting while another socket is still opening,
    /// each hold their own ticket. Spending one must not spend the others.
    #[test]
    fn tickets_are_independent_of_each_other() {
        let store = TicketStore::new();
        let tickets: Vec<String> = (0..5).map(|_| store.mint().expect("a ticket")).collect();

        assert!(store.spend(&tickets[2]));
        assert_eq!(store.live_count(), 4);
        for (index, ticket) in tickets.iter().enumerate() {
            assert_eq!(
                store.spend(ticket),
                index != 2,
                "ticket {index} was spent when it should not have been, or the other way round"
            );
        }
        assert_eq!(store.live_count(), 0);
    }

    /// The ticket itself is never kept. A core dump or a debugger on a running server finds
    /// hashes, the same as the device file on disk does.
    #[test]
    fn only_the_hash_of_a_ticket_is_stored() {
        let store = TicketStore::new();
        let ticket = store.mint().expect("a ticket to mint");
        let held = store.lock();

        assert_eq!(held.len(), 1);
        assert_ne!(held[0].hash, ticket);
        assert_eq!(held[0].hash, hash_token(&ticket));
    }

    /// The key is chosen by whoever is connecting, so the store has to have a ceiling -- the
    /// same reasoning as `MAX_TRACKED`. Unlike the limiter, dropping the oldest is safe here:
    /// losing a ticket costs its holder one more request and gives an attacker nothing.
    #[test]
    fn the_store_does_not_grow_without_bound() {
        let store = TicketStore::new();
        let first = store.mint().expect("a ticket to mint");
        for _ in 0..MAX_TICKETS {
            store.mint().expect("a ticket to mint");
        }

        assert_eq!(store.live_count(), MAX_TICKETS);
        assert!(
            !store.spend(&first),
            "the oldest ticket should have been dropped to make room"
        );
    }

    /// Expired tickets go without anyone asking. A store that only swept on `spend` would
    /// hold a minute of a quiet server's tickets forever once the sockets stopped coming.
    #[test]
    fn expired_tickets_are_cleaned_up_by_the_next_mint() {
        let store = TicketStore::new();
        let issued = Instant::now();
        for _ in 0..10 {
            store.mint_at(issued).expect("a ticket to mint");
        }
        assert_eq!(store.live_count_at(issued), 10);

        store
            .mint_at(issued + TICKET_TTL + Duration::from_secs(1))
            .expect("a ticket to mint");
        assert_eq!(
            store.live_count_at(issued + TICKET_TTL + Duration::from_secs(1)),
            1,
            "only the fresh ticket should be left"
        );
    }

    /// The three files loopback's key lives in, fresh, in a directory of this test's own.
    fn local_paths(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let dir = temp_path(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a directory for the test's own files");
        (
            dir.join("serve_local_token"),
            dir.join("serve_local_device.json"),
            dir.join("serve_local_open.html"),
        )
    }

    #[test]
    fn this_computers_key_is_the_owners_and_is_the_only_thing_loopback_accepts() {
        let (token_file, devices_file, open_file) = local_paths("local_key");
        let auth = load_local_at(&token_file, &devices_file, &open_file).unwrap();
        let token = std::fs::read_to_string(&token_file).unwrap();
        assert_eq!(token.len(), TOKEN_BYTES * 2);

        let found = auth
            .identify(&token)
            .expect("the key in the file is accepted");
        assert_eq!(found.owner, DeviceOwner::Owner);
        assert_eq!(found.label, LOCAL_DEVICE_LABEL);

        assert!(auth.identify("not the key").is_none());
        assert!(auth.identify("").is_none());
        // No phrase and no code stand behind it: nothing pairs with loopback.
        assert!(!auth.phrase_matches(&token));
        assert!(!auth.phrase_matches(""));
        assert!(!auth.code_matches("ABCD1234"));
        let _ = std::fs::remove_dir_all(token_file.parent().unwrap());
    }

    #[test]
    fn the_key_survives_a_restart_so_an_open_tab_keeps_working() {
        let (token_file, devices_file, open_file) = local_paths("local_key_kept");
        load_local_at(&token_file, &devices_file, &open_file).unwrap();
        let first = std::fs::read_to_string(&token_file).unwrap();
        let again = load_local_at(&token_file, &devices_file, &open_file).unwrap();
        assert_eq!(std::fs::read_to_string(&token_file).unwrap(), first);
        assert!(again.identify(&first).is_some());
        let _ = std::fs::remove_dir_all(token_file.parent().unwrap());
    }

    #[test]
    fn a_key_file_out_of_step_with_the_device_file_is_replaced_not_trusted() {
        let (token_file, devices_file, open_file) = local_paths("local_key_mismatch");
        load_local_at(&token_file, &devices_file, &open_file).unwrap();
        // Somebody writes a key of their choosing over the file. It is well formed, but the
        // device file does not answer to it, so it must not become the key.
        let planted = "ab".repeat(TOKEN_BYTES);
        std::fs::write(&token_file, &planted).unwrap();
        let auth = load_local_at(&token_file, &devices_file, &open_file).unwrap();
        let now = std::fs::read_to_string(&token_file).unwrap();
        assert_ne!(now, planted);
        assert!(auth.identify(&planted).is_none());
        assert!(auth.identify(&now).is_some());

        // A mangled file is started again from scratch too.
        std::fs::write(&token_file, "not hex at all").unwrap();
        let auth = load_local_at(&token_file, &devices_file, &open_file).unwrap();
        let fresh = std::fs::read_to_string(&token_file).unwrap();
        assert_eq!(fresh.len(), TOKEN_BYTES * 2);
        assert!(auth.identify(&fresh).is_some());
        assert!(
            auth.identify(&now).is_none(),
            "the replaced key stops working"
        );
        let _ = std::fs::remove_dir_all(token_file.parent().unwrap());
    }

    #[test]
    fn the_open_page_carries_the_key_in_the_fragment_and_runs_no_script() {
        let (token_file, devices_file, open_file) = local_paths("local_open_page");
        load_local_at(&token_file, &devices_file, &open_file).unwrap();
        let token = std::fs::read_to_string(&token_file).unwrap();
        let page = std::fs::read_to_string(&open_file).unwrap();
        assert!(page.contains(&format!("/#{LOCAL_KEY_FRAGMENT}={token}")));
        assert!(page.contains("no-referrer"));
        assert!(!page.to_ascii_lowercase().contains("<script"));
        let _ = std::fs::remove_dir_all(token_file.parent().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn the_key_and_the_open_page_are_readable_by_this_user_alone() {
        use std::os::unix::fs::PermissionsExt;
        let (token_file, devices_file, open_file) = local_paths("local_key_mode");
        load_local_at(&token_file, &devices_file, &open_file).unwrap();
        for file in [&token_file, &devices_file, &open_file] {
            let mode = std::fs::metadata(file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "{} should be 0600", file.display());
        }
        let _ = std::fs::remove_dir_all(token_file.parent().unwrap());
    }
}
