// SPDX-License-Identifier: AGPL-3.0-or-later
//! Snapshot **attestations** — the authenticity layer over a head's
//! [`snapshot_id`](crate::Manifest::snapshot_id).
//!
//! `snapshot_id` already gives INTEGRITY (two snapshots differ ⇒ ids differ).
//! What it cannot answer is AUTHENTICITY: *who* emitted this head, and has the
//! artifact been swapped for a same-shaped forgery at rest or in transit. That
//! is what this module adds, and it is deliberately a FORMAT concern (like the
//! manifest and the chunk framing), not a domain model: a reader — native,
//! Tauri, or WASM in a browser — must be able to VERIFY without linking the
//! emitter.
//!
//! # Shape (decided; see `Greasan-Testbed-Handoff.md`)
//!
//! A detached **DSSE** envelope (`payloadType` + base64 `payload` +
//! `signatures`) whose payload is an **in-toto Statement** binding a
//! `predicateType` to a `subject` — here the subject digest is the head's
//! `snapshot_id`. An [`AttestationBundle`] is a **set** of these: L0 emits ONE,
//! `predicateType = authored`, and the set shape is on purpose so extra
//! predicates/signers (steward counter-signatures, revocation) bolt on in a
//! later phase with zero re-architecture.
//!
//! # Trust model — L0 (TOFU, self-contained)
//!
//! The signer's Ed25519 **public key travels inside the envelope**
//! ([`Signature::public_key`]), so verification is self-contained and needs no
//! key distribution: it proves the payload was signed by the holder of that key
//! AND that the statement's subject still matches the snapshot in hand. Tamper a
//! chunk and the reader-computed `snapshot_id` moves off the signed subject →
//! [`verify_bundle`] returns [`Verdict::Untrusted`]. Counter-signatures and
//! revocation are the Phase-1 policy layer; the *set* structure and
//! [`verify_bundle`]'s policy shape already accommodate them.
//!
//! # Policy — what a reader ACCEPTS ([`TrustPolicy`])
//!
//! `verify_bundle` answers "did the holder of SOME key sign this id". Whether
//! that is good enough is the reader's decision, expressed as a [`TrustPolicy`]:
//! may an unsigned head open, must the signer be one of a pinned set of keys,
//! may a directory with no (readable) manifest open at all. [`check_head_bytes`]
//! is the pure judgement over (manifest bytes, attestation bytes) that both the
//! local file path ([`crate::verify`]) and a remote reader share; its
//! [`HeadCheck`] carries the signer keys ([`SignerKey`]) the policy pins against.
//!
//! # WASM
//!
//! Verify-only here — no key generation, no filesystem — so it holds to
//! `wasm32-unknown-unknown` like the rest of this crate. Signing (private-key
//! generation and storage) is native and lives in `ros-madair-emit`.

use std::collections::BTreeMap;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use ed25519_dalek::{Signature as DalekSig, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{manifest_digest_bytes, snapshot_id as derive_snapshot_id, ArtifactEntry, Manifest};

/// The DSSE `payloadType` for an in-toto Statement payload.
pub const PAYLOAD_TYPE: &str = "application/vnd.in-toto+json";
/// The in-toto Statement `_type`.
pub const STATEMENT_TYPE: &str = "https://in-toto.io/Statement/v1";
/// The L0 `predicateType`: "this head was authored/emitted by the key holder"
/// (anonymous — no named actor).
pub const PREDICATE_AUTHORED: &str = "https://flaxandteal.org/rosmadair/predicates/authored/v1";
/// "This layer was DERIVED from public records by the named actor" — the role a
/// packager (e.g. Flax & Teal building from open data) claims. Vouches for the
/// derivation, not for the upstream authority.
pub const PREDICATE_DERIVED: &str = "https://flaxandteal.org/rosmadair/predicates/derived/v1";
/// "This layer is ENDORSED by the named actor as the authoritative source" — the
/// stronger role the ORIGINAL upstream publisher claims when they attest their
/// own data. This is what distinguishes an F&T-derived-from-public-records layer
/// from one the source publisher vouches for themselves.
pub const PREDICATE_ENDORSED: &str = "https://flaxandteal.org/rosmadair/predicates/endorsed/v1";
/// "This device CUT this offline slice" — the role of the key that signs a
/// offline slice's manifest ([`slice_id`]). Deliberately NOT one of the head
/// predicates above, and bound under its own digest key ([`SLICE_DIGEST_KEY`]):
/// a slice signature can never count as a publisher's vouch for a head, nor a
/// head signature as a vouch for a slice. (Not to be confused with
/// [`PREDICATE_DERIVED`], which is a PUBLISHER role: a packager vouching for a
/// whole head it derived from public records.)
pub const PREDICATE_SLICE: &str = "https://flaxandteal.org/rosmadair/predicates/offline-slice/v1";
/// The subject-digest key under which a slice attestation records the [`slice_id`].
pub const SLICE_DIGEST_KEY: &str = "slice_id";
/// The subject-digest algorithm key under which the `snapshot_id` is recorded.
/// (in-toto digests are `{alg: hex}`; ours is a first-class snapshot id, not a
/// generic hash, so it gets its own name.)
pub const DIGEST_KEY: &str = "snapshot_id";

/// What an attestation CLAIMS about its subject — the role of the signer.
/// Orthogonal to whether the signer's identity is CONFIRMED (that is a later
/// policy over the actor's declared key); this is what the signer asserts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    /// Anonymous authorship — no named actor (the L0 default).
    Authored,
    /// Derived/produced from public records by a named actor. A PUBLISHER role
    /// over a whole head — nothing to do with an offline slice, whose device
    /// signature uses [`Role::Slice`] and whose trust state is [`HeadTrust::Slice`].
    Derived,
    /// Endorsed by a named actor as the authoritative upstream source.
    Endorsed,
    /// The device that cut an offline slice ([`PREDICATE_SLICE`]). Never a
    /// publisher role: it is refused as a vouch for a head, and is the ONLY role
    /// accepted for a slice.
    Slice,
}

impl Role {
    pub fn predicate_type(self) -> &'static str {
        match self {
            Role::Authored => PREDICATE_AUTHORED,
            Role::Derived => PREDICATE_DERIVED,
            Role::Endorsed => PREDICATE_ENDORSED,
            Role::Slice => PREDICATE_SLICE,
        }
    }
    pub fn from_predicate_type(pt: &str) -> Option<Role> {
        match pt {
            PREDICATE_AUTHORED => Some(Role::Authored),
            PREDICATE_DERIVED => Some(Role::Derived),
            PREDICATE_ENDORSED => Some(Role::Endorsed),
            PREDICATE_SLICE => Some(Role::Slice),
            _ => None,
        }
    }
}

/// The named actor carried in an attestation's predicate. `id` is the actor
/// resource URI (a `schema:Person`/`schema:Organization`); `public_key_multibase`
/// is the signer's key in the W3C `sec:publicKeyMultibase` form (`z6Mk…`), so it
/// aligns with the actor resource's declared `sec:assertionMethod` for the later
/// authority-confirmation step.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PredicateActor {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(rename = "publicKeyMultibase")]
    pub public_key_multibase: String,
}

/// The typed body of the in-toto `predicate` (an object; unknown keys ignored).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Predicate {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub snapshot_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<PredicateActor>,
}

/// A verified attribution: a valid attestation NAMED an actor with a role, and
/// the key that signed it matches the key the actor claimed. (Whether that actor
/// URI is itself trusted — key pinning / confirmation against the actor
/// resource's declared key — is a separate policy layer.)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribution {
    pub actor_id: String,
    pub actor_name: String,
    pub role: Role,
    /// The signer's key in `sec:publicKeyMultibase` form. A reader CONFIRMS the
    /// attribution by matching this against a trusted actor→key registry (rooted
    /// in a pinned key); until then it is self-asserted.
    pub public_key_multibase: String,
}

/// The multicodec varint prefix for an ed25519 public key (`0xed 0x01`).
const ED25519_MULTICODEC: [u8; 2] = [0xed, 0x01];

/// Encode an ed25519 public key as `sec:publicKeyMultibase` (base58btc `z` +
/// multicodec-prefixed key) — the `z6Mk…` form DID-key/VC use.
pub fn ed25519_to_multibase(pk: &[u8; 32]) -> String {
    let mut buf = Vec::with_capacity(34);
    buf.extend_from_slice(&ED25519_MULTICODEC);
    buf.extend_from_slice(pk);
    format!("z{}", bs58::encode(buf).into_string())
}

/// Decode a `sec:publicKeyMultibase` string back to the 32-byte ed25519 key.
pub fn multibase_to_ed25519(s: &str) -> Result<[u8; 32], String> {
    let rest = s
        .strip_prefix('z')
        .ok_or("not base58btc multibase (missing 'z' prefix)")?;
    let bytes = bs58::decode(rest)
        .into_vec()
        .map_err(|e| format!("bad base58: {e}"))?;
    if bytes.len() != 34 || bytes[..2] != ED25519_MULTICODEC {
        return Err("not a multicodec ed25519 public key".to_string());
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&bytes[2..]);
    Ok(out)
}

/// The Ed25519 public key that produced a VALID signature over a head — what a
/// [`TrustPolicy`] pins against. The key bytes are the identity; [`key_id`](Self::key_id)
/// is a short label for display and logs only (64 bits — never compare ids to
/// decide trust, compare keys).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SignerKey(pub [u8; 32]);

impl SignerKey {
    /// The advisory key id: first 16 hex of sha256(public key bytes) — the same
    /// derivation the signer writes into [`Signature::keyid`].
    pub fn key_id(&self) -> String {
        crate::hex(&Sha256::digest(self.0))[..16].to_string()
    }
    /// The key in `sec:publicKeyMultibase` form (`z6Mk…`).
    pub fn multibase(&self) -> String {
        ed25519_to_multibase(&self.0)
    }
    /// Parse a `sec:publicKeyMultibase` string (`z6Mk…`) — the form a signer
    /// prints and an application pins.
    pub fn from_multibase(s: &str) -> Result<Self, String> {
        multibase_to_ed25519(s).map(SignerKey)
    }
    /// Parse the standard-base64 form carried in [`Signature::public_key`].
    pub fn from_base64(s: &str) -> Result<Self, String> {
        let pk = STANDARD
            .decode(s.trim())
            .map_err(|e| format!("public key not base64: {e}"))?;
        let pk: [u8; 32] = pk
            .as_slice()
            .try_into()
            .map_err(|_| "public key is not 32 bytes".to_string())?;
        Ok(SignerKey(pk))
    }
}

/// A set of [`Attestation`]s over one head. The wire artifact (`attestations.json`
/// alongside the head) that a reader loads and hands to [`verify_bundle`].
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AttestationBundle {
    pub attestations: Vec<Attestation>,
}

/// One DSSE envelope: a `payload` (base64 of an in-toto [`Statement`]) with its
/// `payloadType`, plus the detached [`Signature`]s over the DSSE
/// pre-authentication encoding ([`pae`]) of that payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attestation {
    #[serde(rename = "payloadType")]
    pub payload_type: String,
    /// Base64 (standard) of the in-toto Statement JSON. Kept base64 (not inlined
    /// JSON) because the signature is over the exact bytes — re-serializing an
    /// inlined object could change them and break the signature.
    pub payload: String,
    pub signatures: Vec<Signature>,
}

/// A detached signature, carrying the verifying key so L0 verification is
/// self-contained (see the module trust-model note).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Signature {
    /// A stable id for the key (first 16 hex of sha256(pubkey)). Advisory; the
    /// bytes in [`public_key`](Self::public_key) are what verification uses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyid: Option<String>,
    /// Base64 of the 32-byte Ed25519 public key.
    #[serde(rename = "publicKey")]
    pub public_key: String,
    /// Base64 of the 64-byte Ed25519 signature over `pae(payloadType, payload)`.
    pub sig: String,
}

/// The in-toto Statement carried as the DSSE payload.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Statement {
    #[serde(rename = "_type")]
    pub type_: String,
    pub subject: Vec<Subject>,
    #[serde(rename = "predicateType")]
    pub predicate_type: String,
    #[serde(default)]
    pub predicate: serde_json::Value,
}

/// One subject a statement is about: a name and its digest set. For us the
/// digest carries [`DIGEST_KEY`] → the head's `snapshot_id`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Subject {
    pub name: String,
    pub digest: BTreeMap<String, String>,
}

impl Subject {
    /// Does this subject's digest bind the given `snapshot_id`?
    pub fn covers(&self, snapshot_id: &str) -> bool {
        self.covers_digest(DIGEST_KEY, snapshot_id)
    }

    /// Does this subject carry `value` under the digest key `key`?
    pub fn covers_digest(&self, key: &str, value: &str) -> bool {
        self.digest.get(key).is_some_and(|d| d == value)
    }
}

/// The verdict of [`verify_bundle`]. `Trusted` means the L0 policy held: at least
/// one `authored` attestation over THIS snapshot carried a valid signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Trusted { authored: usize },
    Untrusted { reason: String },
}

impl Verdict {
    pub fn is_trusted(&self) -> bool {
        matches!(self, Verdict::Trusted { .. })
    }
}

/// The read-side trust state of a whole head, as three distinct outcomes the UI
/// renders as a green / yellow / red shield. Distinct from [`Verdict`] (the
/// signature policy) because a reader must tell an UNSIGNED layer (normal for
/// old/third-party data) from an ALTERED one (a real alarm): both are "not
/// trusted", but only one is a warning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeadTrust {
    /// A valid attestation over the current content — green shield. `authored` is
    /// the count of valid attestations; `attributions` are the NAMED ones (actor
    /// + role), empty for a purely anonymous/L0 signature.
    Verified {
        authored: usize,
        attributions: Vec<Attribution>,
    },
    /// No `attestations.json` — an unsigned layer (old or third-party). Yellow
    /// shield: enable with a soft heads-up, not an alarm.
    Unsigned,
    /// Verification did NOT hold — content altered since signing, a missing
    /// artifact, or an invalid/foreign signature. Red shield; `reason` says which.
    Failed { reason: String },
    /// An OFFLINE SLICE whose manifest is signed by the device that cut it — the
    /// only "signed" state a slice can have; a slice is never `Verified`. (Named
    /// after [`Role::Slice`]; unrelated to the publisher role [`Role::Derived`].)
    ///
    /// What it proves: the holder of the `by` key(s) signed this slice's manifest;
    /// every file the manifest lists is byte-for-byte what was signed and there is
    /// no unlisted data file; and each `from` source's carried `manifest.json` +
    /// `attestations.json` re-verify — so, where a source's trust is
    /// [`SourceTrust::Verified`], a manifest with that `snapshot_id` really was
    /// signed by the source's `signers`.
    ///
    /// What it does NOT prove: that the slice's rows are a faithful subset of the
    /// publisher's data (the publisher signed the SOURCE manifest, not these
    /// files; you are trusting the device key for that); nor, for a source that
    /// was read over HTTP range requests, that the source's data files matched its
    /// manifest at cut time. Whether the device key and the source signers are
    /// ones you trust is the [`TrustPolicy`]'s question (pins), not this state's.
    Slice {
        /// The device key(s) that validly signed the slice manifest.
        by: Vec<SignerKey>,
        /// One entry per source layer, base first: what the cutter recorded, as
        /// re-checked against the evidence the slice carries.
        from: Vec<SliceSource>,
    },
}

/// What a slice's cutter established about one source at cut time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceTrust {
    /// The source manifest was signed (by [`SliceSource::signers`]) and the
    /// carried evidence re-verifies to the recorded `snapshot_id`.
    Verified,
    /// The source had a manifest but no signature.
    Unsigned,
    /// The source had no readable manifest; nothing about it was checked.
    NoManifest,
    /// The source was itself an offline slice (a slice cut from a slice). Its own
    /// provenance is not carried forward.
    Slice,
    /// The slice manifest predates these records and says nothing.
    Unrecorded,
}

/// One source of a [`HeadTrust::Slice`] slice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SliceSource {
    /// The source as the cutter named it (a base URL or a local directory).
    pub url: String,
    /// The source's `snapshot_id` (signed, when `trust` is `Verified`; otherwise
    /// only what its manifest claimed).
    pub snapshot_id: String,
    pub trust: SourceTrust,
    /// The source's signer keys, taken from the carried evidence (empty unless
    /// `Verified`).
    pub signers: Vec<SignerKey>,
}

impl SliceSource {
    /// The source signers' advisory key ids.
    pub fn signer_key_ids(&self) -> Vec<String> {
        self.signers.iter().map(|k| k.key_id()).collect()
    }
}

/// The identity of an offline slice — what its device signature binds: sha256
/// over a fixed domain tag followed by the EXACT bytes of the slice's
/// `manifest.json` (a [`crate::DerivedManifest`]), as 64 hex characters.
///
/// The manifest lists every file of every layer with its sha256 (the excised
/// stores AND the carried source evidence), the sources and what was verified
/// about them, the region and the hop policy — so the id covers all of it, and
/// through the listed hashes every byte of the slice. It is taken over the raw
/// bytes, not a re-serialization: ANY change to the manifest file, including a
/// key this crate does not know, moves it. The domain tag keeps it from ever
/// colliding with another use of sha256 over the same bytes.
pub fn slice_id(manifest_json: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"ros-madair/offline-slice/v1\n");
    hasher.update(manifest_json);
    crate::hex(&hasher.finalize())
}

/// Something that can sign an offline slice — implemented by the native signing
/// identity (`ros_madair_emit::SigningIdentity`); declared here so a slice writer
/// can take a signer without linking the emitter. Must return a bundle holding a
/// [`PREDICATE_SLICE`] attestation whose subject carries `slice_id` under
/// [`SLICE_DIGEST_KEY`].
pub trait SliceSigner {
    fn sign_slice(&self, slice_id: &str, subject_name: &str) -> Result<AttestationBundle, String>;
}

/// DSSE v1 pre-authentication encoding (PAE): what is actually signed, so a
/// signature can never be confused across `payloadType`s or truncated payloads.
///
/// `"DSSEv1" SP len(type) SP type SP len(payload) SP payload`, all lengths as
/// ASCII decimal byte counts. The signature covers THIS, not the raw payload.
pub fn pae(payload_type: &str, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + payload_type.len() + 32);
    out.extend_from_slice(b"DSSEv1 ");
    out.extend_from_slice(payload_type.len().to_string().as_bytes());
    out.push(b' ');
    out.extend_from_slice(payload_type.as_bytes());
    out.push(b' ');
    out.extend_from_slice(payload.len().to_string().as_bytes());
    out.push(b' ');
    out.extend_from_slice(payload);
    out
}

/// Verify one signature (embedded pubkey) over `signed` (already the PAE bytes),
/// returning the 32-byte signer key on success (so a named attestation can bind
/// the signer to the actor it claims).
fn verify_sig(signed: &[u8], s: &Signature) -> Result<[u8; 32], String> {
    let pk = STANDARD
        .decode(&s.public_key)
        .map_err(|e| format!("public key not base64: {e}"))?;
    let pk: [u8; 32] = pk
        .as_slice()
        .try_into()
        .map_err(|_| "public key is not 32 bytes".to_string())?;
    let vk = VerifyingKey::from_bytes(&pk).map_err(|e| format!("invalid public key: {e}"))?;
    let sig = STANDARD
        .decode(&s.sig)
        .map_err(|e| format!("signature not base64: {e}"))?;
    let sig: [u8; 64] = sig
        .as_slice()
        .try_into()
        .map_err(|_| "signature is not 64 bytes".to_string())?;
    vk.verify_strict(signed, &DalekSig::from_bytes(&sig))
        .map_err(|e| format!("signature does not verify: {e}"))?;
    Ok(pk)
}

/// A VALID attestation: who it names (if anyone) and every key whose signature
/// over it verified.
struct Checked {
    attribution: Option<Attribution>,
    signers: Vec<SignerKey>,
}

/// Is this attestation a VALID vouch over `snapshot_id`? `attribution` is Some
/// when it names an actor, None when anonymous; Err carries why it did not
/// count. A named attestation must be signed by the SAME key the actor claims
/// (`publicKeyMultibase`), else it is a forged claim of identity. `signers` is
/// every key in the envelope whose signature verifies (an envelope may carry
/// several) — the set a [`TrustPolicy`] pin is matched against.
fn check_attestation(att: &Attestation, snapshot_id: &str) -> Result<Checked, String> {
    check_attestation_as(att, SubjectKind::Head, snapshot_id)
}

/// What kind of thing an attestation is being checked as a vouch FOR. The two
/// are disjoint by construction: a head accepts only the publisher roles bound
/// under [`DIGEST_KEY`]; a slice accepts only [`Role::Slice`] bound under
/// [`SLICE_DIGEST_KEY`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum SubjectKind {
    Head,
    Slice,
}

fn check_attestation_as(att: &Attestation, kind: SubjectKind, id: &str) -> Result<Checked, String> {
    let snapshot_id = id;
    if att.payload_type != PAYLOAD_TYPE {
        return Err(format!("unexpected payloadType {:?}", att.payload_type));
    }
    let payload = STANDARD
        .decode(&att.payload)
        .map_err(|e| format!("payload not base64: {e}"))?;
    let stmt: Statement = serde_json::from_slice(&payload)
        .map_err(|e| format!("payload is not an in-toto statement: {e}"))?;
    if stmt.type_ != STATEMENT_TYPE {
        return Err(format!("unexpected statement _type {:?}", stmt.type_));
    }
    let role = Role::from_predicate_type(&stmt.predicate_type)
        .ok_or_else(|| format!("unrecognised predicate {:?}", stmt.predicate_type))?;
    match (kind, role) {
        (SubjectKind::Head, Role::Slice) => {
            return Err("an offline-slice (device) attestation cannot vouch for a head".to_string())
        }
        (SubjectKind::Slice, r) if r != Role::Slice => {
            return Err(format!(
                "a {r:?} (publisher) attestation cannot vouch for an offline slice"
            ))
        }
        _ => {}
    }
    match kind {
        SubjectKind::Head => {
            if !stmt.subject.iter().any(|s| s.covers(snapshot_id)) {
                return Err(format!(
                    "no subject binds snapshot {snapshot_id} (attestation is for a different head)"
                ));
            }
        }
        SubjectKind::Slice => {
            if !stmt
                .subject
                .iter()
                .any(|s| s.covers_digest(SLICE_DIGEST_KEY, id))
            {
                return Err(format!(
                    "no subject binds slice {id} (attestation is for a different slice, or the \
                     slice manifest has been altered since it was signed)"
                ));
            }
        }
    }
    // Sign/verify over the PAE of the EXACT payload bytes we decoded; keep the key.
    let signed = pae(&att.payload_type, &payload);
    let mut last = "attestation carries no signatures".to_string();
    let mut valid: Vec<SignerKey> = Vec::new();
    for s in &att.signatures {
        match verify_sig(&signed, s) {
            Ok(k) => {
                if !valid.contains(&SignerKey(k)) {
                    valid.push(SignerKey(k));
                }
            }
            Err(e) => last = e,
        }
    }
    // The FIRST valid signature is the one a named actor is bound to (unchanged
    // rule); the rest are additional vouchers over the same statement.
    let signer = valid
        .first()
        .map(|k| k.0)
        .ok_or_else(|| format!("no valid signature: {last}"))?;

    // A named actor must have signed with the key it claims.
    let predicate: Predicate = serde_json::from_value(stmt.predicate).unwrap_or_default();
    match predicate.actor {
        Some(actor) => {
            let claimed = multibase_to_ed25519(&actor.public_key_multibase)?;
            if claimed != signer {
                return Err(format!(
                    "actor {} claims a key it did not sign with (forged attribution)",
                    actor.id
                ));
            }
            Ok(Checked {
                attribution: Some(Attribution {
                    actor_id: actor.id,
                    actor_name: actor.name,
                    role,
                    public_key_multibase: actor.public_key_multibase,
                }),
                signers: valid,
            })
        }
        None => Ok(Checked {
            attribution: None,
            signers: valid,
        }),
    }
}

/// The NAMED, self-consistent attributions in a bundle over `snapshot_id` (actor
/// and role for each valid attestation that named an actor). Anonymous valid
/// attestations contribute nothing here. Deduped is the caller's concern.
pub fn attributions(bundle: &AttestationBundle, snapshot_id: &str) -> Vec<Attribution> {
    bundle
        .attestations
        .iter()
        .filter_map(|att| {
            check_attestation(att, snapshot_id)
                .ok()
                .and_then(|c| c.attribution)
        })
        .collect()
}

/// Every key that validly signed an attestation over `snapshot_id` in this
/// bundle (deduped, in bundle order) — the keys behind a
/// [`HeadTrust::Verified`], and what [`TrustPolicy::pinned_signers`] is matched
/// against. Empty exactly when [`verify_bundle`] is `Untrusted`.
pub fn signers(bundle: &AttestationBundle, snapshot_id: &str) -> Vec<SignerKey> {
    let mut out: Vec<SignerKey> = Vec::new();
    for att in &bundle.attestations {
        if let Ok(c) = check_attestation(att, snapshot_id) {
            for k in c.signers {
                if !out.contains(&k) {
                    out.push(k);
                }
            }
        }
    }
    out
}

/// The keys that validly signed an offline slice: every valid [`Role::Slice`]
/// attestation in `bundle` whose subject binds `slice_id` under
/// [`SLICE_DIGEST_KEY`]. `Err` (the most specific reason seen) when there is
/// none. A publisher attestation (authored / derived / endorsed) never counts.
pub fn verify_slice_bundle(
    bundle: &AttestationBundle,
    slice_id: &str,
) -> Result<Vec<SignerKey>, String> {
    let mut out: Vec<SignerKey> = Vec::new();
    let mut reason = if bundle.attestations.is_empty() {
        "no attestations present".to_string()
    } else {
        "no attestation vouches for this slice".to_string()
    };
    for att in &bundle.attestations {
        match check_attestation_as(att, SubjectKind::Slice, slice_id) {
            Ok(c) => {
                for k in c.signers {
                    if !out.contains(&k) {
                        out.push(k);
                    }
                }
            }
            Err(e) => reason = e,
        }
    }
    if out.is_empty() {
        Err(reason)
    } else {
        Ok(out)
    }
}

/// The L0 verification policy: **≥1 valid `authored` attestation** over exactly
/// this `snapshot_id`. Returns [`Verdict::Trusted`] with the count, or
/// [`Verdict::Untrusted`] with the most specific reason seen.
///
/// This is intentionally a policy over the whole SET, not a per-signature check:
/// Phase 1 tightens it (require a pinned/steward key, N-of-M counter-signatures)
/// by changing THIS function, leaving the wire shape and every emitter untouched.
pub fn verify_bundle(bundle: &AttestationBundle, snapshot_id: &str) -> Verdict {
    let mut authored = 0usize;
    let mut reason = if bundle.attestations.is_empty() {
        "no attestations present".to_string()
    } else {
        "no attestation vouches for this snapshot".to_string()
    };
    for att in &bundle.attestations {
        match check_attestation(att, snapshot_id) {
            Ok(_) => authored += 1,
            Err(e) => reason = e,
        }
    }
    if authored >= 1 {
        Verdict::Trusted { authored }
    } else {
        Verdict::Untrusted { reason }
    }
}

// ---------------------------------------------------------------------------
// Head judgement over bytes + the reader's acceptance policy
// ---------------------------------------------------------------------------

/// Whether a head's `manifest.json` could be read as a [`Manifest`] at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestStatus {
    /// Read and parsed.
    Present,
    /// No `manifest.json` (a raw local build / hand-made fixture).
    Missing,
    /// There is one, but it could not be read or did not parse as a [`Manifest`]
    /// (the reason is carried). NOT the same as unsigned: nothing in such a
    /// directory was checked against anything.
    Unreadable(String),
}

/// The full result of judging one head: the three-state [`HeadTrust`], plus what
/// a reader needs to act on it without re-reading anything — the parsed
/// [`Manifest`] that was judged (so the format-version and tier checks run on the
/// SAME bytes the signature was checked against), the signer keys, and the raw
/// manifest/attestation bytes (evidence an offline slice carries).
#[derive(Debug, Clone)]
pub struct HeadCheck {
    /// The manifest that was judged. `None` iff `manifest_status` is not `Present`.
    pub manifest: Option<Manifest>,
    pub manifest_status: ManifestStatus,
    pub trust: HeadTrust,
    /// The keys behind a `Verified` (see [`signers`]); empty otherwise.
    pub signers: Vec<SignerKey>,
    /// `manifest.snapshot_id`. For `Verified` this is the id the signature binds
    /// AND the manifest recomputes to; for `Unsigned` it is only what the manifest
    /// claims. Empty when there is no readable manifest.
    pub snapshot_id: String,
    /// The exact `manifest.json` bytes judged (`None` when missing/unreadable).
    pub manifest_bytes: Option<Vec<u8>>,
    /// The exact `attestations.json` bytes judged (`None` when there is none).
    pub attestations_bytes: Option<Vec<u8>>,
}

impl HeadCheck {
    /// A head with no readable manifest: nothing was (or could be) checked.
    pub fn without_manifest(status: ManifestStatus) -> Self {
        HeadCheck {
            manifest: None,
            manifest_status: status,
            trust: HeadTrust::Unsigned,
            signers: Vec::new(),
            snapshot_id: String::new(),
            manifest_bytes: None,
            attestations_bytes: None,
        }
    }

    /// Does `policy` accept this head? `Err` carries the refusal, worded for a user.
    pub fn admit(&self, policy: &TrustPolicy) -> Result<(), String> {
        policy.admit(&self.manifest_status, &self.trust, &self.signers)
    }
}

/// Judge a head from its `manifest.json` and `attestations.json` BYTES ALONE —
/// no data file is read. This is the check a REMOTE reader can make before it
/// range-reads anything, and the pure function behind it (no I/O, wasm-clean).
///
/// What it establishes, when it returns [`HeadTrust::Verified`]:
///  * the manifest is **self-consistent**: its `snapshot_id` equals the id
///    re-derived by [`crate::snapshot_id`] from (a) the artifact list AS LISTED —
///    each entry's `sha256` string — and (b) the digest of the manifest itself
///    with the id removed ([`manifest_digest_bytes`]). So every field a reader
///    acts on — the artifact list and its hashes, `format_version`, the `tier`
///    exclusions, handlers, models, budgets, provenance — is covered: change any
///    of them and the id moves off the signed one;
///  * a valid attestation binds exactly that id ([`verify_bundle`]), signed by
///    the keys in [`HeadCheck::signers`].
///
/// What it does NOT establish: that any data file's BYTES hash to the `sha256`
/// the manifest lists for it. That half of the id needs the files, and is done
/// only by the local path ([`crate::verify::verify_snapshot`], which re-hashes
/// every listed file). A manifest key this crate's [`Manifest`] type does not
/// know is not covered either (it is dropped on parse, and equally ignored by
/// every reader).
///
/// `attestations = None` → [`HeadTrust::Unsigned`], BEFORE any consistency check
/// (same order as the local path: a head packaged before signing may carry a stub
/// manifest). Attestation bytes that do not parse are `Failed`, not `Unsigned`:
/// a signature that is present but unreadable is not "nobody signed this".
pub fn check_head_bytes(manifest_bytes: &[u8], attestations: Option<&[u8]>) -> HeadCheck {
    check_head_with(
        manifest_bytes,
        attestations,
        "the manifest does not match its own snapshot_id — it has been altered since it was signed",
        |m| Ok(m.artifacts.clone()),
    )
}

/// The ONE judgement both paths run. `artifacts_for_id` supplies the artifact
/// entries the id is re-derived over: the local path re-hashes the files on disk
/// (and may refuse with a reason — a missing or unlisted file); the bytes-only
/// path hands back the manifest's own list. It is called only for a SIGNED head.
pub(crate) fn check_head_with(
    manifest_bytes: &[u8],
    attestations: Option<&[u8]>,
    mismatch_reason: &str,
    artifacts_for_id: impl FnOnce(&Manifest) -> Result<Vec<ArtifactEntry>, String>,
) -> HeadCheck {
    let manifest: Manifest = match serde_json::from_slice(manifest_bytes) {
        Ok(m) => m,
        Err(e) => {
            return HeadCheck::without_manifest(ManifestStatus::Unreadable(format!(
                "manifest.json did not parse: {e}"
            )))
        }
    };
    let mut out = HeadCheck {
        snapshot_id: manifest.snapshot_id.clone(),
        manifest: None,
        manifest_status: ManifestStatus::Present,
        trust: HeadTrust::Unsigned,
        signers: Vec::new(),
        manifest_bytes: Some(manifest_bytes.to_vec()),
        attestations_bytes: attestations.map(|b| b.to_vec()),
    };
    out.trust = judge(
        &manifest,
        attestations,
        mismatch_reason,
        artifacts_for_id,
        &mut out.signers,
    );
    out.manifest = Some(manifest);
    out
}

fn judge(
    manifest: &Manifest,
    attestations: Option<&[u8]>,
    mismatch_reason: &str,
    artifacts_for_id: impl FnOnce(&Manifest) -> Result<Vec<ArtifactEntry>, String>,
    signers_out: &mut Vec<SignerKey>,
) -> HeadTrust {
    let failed = |reason: String| HeadTrust::Failed { reason };
    // 1. UNSIGNED comes FIRST. No attestations.json means nobody vouched for this
    //    snapshot, so there is nothing to check against — Unsigned (yellow), FULL
    //    STOP. This must precede the recompute: a layer packaged before signing
    //    carries a stub/empty-artifacts manifest, and recomputing its id would
    //    spuriously "not match" and cry tamper.
    let Some(att_bytes) = attestations else {
        return HeadTrust::Unsigned;
    };
    let bundle: AttestationBundle = match serde_json::from_slice(att_bytes) {
        Ok(b) => b,
        Err(e) => return failed(format!("attestations.json did not parse: {e}")),
    };
    // 2. Signed. From here a mismatch is a real alarm. A signed snapshot must
    //    carry a snapshot_id (sign refuses to sign an empty one).
    if manifest.snapshot_id.is_empty() {
        return failed("signed snapshot carries no snapshot_id".to_string());
    }
    let artifacts = match artifacts_for_id(manifest) {
        Ok(a) => a,
        Err(reason) => return failed(reason),
    };
    // Re-derive the id: hash the id-less manifest carrying those artifacts,
    // exactly as emit did.
    let mut idless = manifest.clone();
    idless.snapshot_id = String::new();
    idless.artifacts = artifacts.clone();
    let digest = match manifest_digest_bytes(&idless) {
        Ok(d) => d,
        Err(e) => return failed(format!("manifest could not be re-serialized: {e}")),
    };
    if derive_snapshot_id(&artifacts, &digest) != manifest.snapshot_id {
        return failed(mismatch_reason.to_string());
    }
    // 3. Content matches the manifest; check who vouches for it.
    match verify_bundle(&bundle, &manifest.snapshot_id) {
        Verdict::Trusted { authored } => {
            *signers_out = signers(&bundle, &manifest.snapshot_id);
            HeadTrust::Verified {
                authored,
                attributions: attributions(&bundle, &manifest.snapshot_id),
            }
        }
        Verdict::Untrusted { reason } => failed(reason),
    }
}

/// What a reader ACCEPTS, applied at open to every layer's [`HeadCheck`].
///
/// [`HeadTrust::Failed`] is refused by EVERY policy — there is no switch for it.
/// The switches cover the three states that are not a proven tamper but are not
/// a pinned signature either:
///
/// | field | `permissive()` (the default) | `strict(keys)` |
/// |---|---|---|
/// | [`allow_unsigned`](Self::allow_unsigned) | `true` | `false` |
/// | [`pinned_signers`](Self::pinned_signers) | `None` (any key: trust on first use) | `Some(keys)` |
/// | [`allow_missing_manifest`](Self::allow_missing_manifest) | `true` | `false` |
/// | [`allow_slices`](Self::allow_slices) | `true` | `true` |
/// | [`pinned_devices`](Self::pinned_devices) | `None` (any device key) | `Some([])` — no slice until [`with_pinned_devices`](Self::with_pinned_devices) |
/// | [`allow_untiered_memory`](Self::allow_untiered_memory) | `true` (the stack opens; the reader REPORTS it) | `false` (the open is refused) |
///
/// An offline SLICE ([`HeadTrust::Slice`]) is judged on both halves: the device
/// key against `pinned_devices`, and every recorded source as a head would be —
/// a `Verified` source against `pinned_signers`, an unsigned one against
/// `allow_unsigned`. An UNSIGNED slice is `Unsigned` and follows `allow_unsigned`.
///
/// The permissive default is what readers did before the policy existed (only a
/// proven tamper is fatal), so fixtures and unsigned local builds still open. It
/// is NOT a security posture: under it, deleting `attestations.json` (or the
/// manifest) downgrades a signed head to one that opens. An application that
/// ships signed heads should open with [`strict`](Self::strict).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustPolicy {
    /// Accept a head with a manifest but no `attestations.json` ([`HeadTrust::Unsigned`]).
    pub allow_unsigned: bool,
    /// When `Some`, a [`HeadTrust::Verified`] head is accepted only if at least
    /// one of its valid signers ([`HeadCheck::signers`]) is in this set. `None`
    /// accepts any valid signature (the key travels in the envelope, so that is
    /// trust-on-first-use). `Some(vec![])` therefore accepts no signed head.
    pub pinned_signers: Option<Vec<SignerKey>>,
    /// Accept a directory whose `manifest.json` is missing or does not parse.
    /// Such a layer skips BOTH read gates (format version and integrity).
    pub allow_missing_manifest: bool,
    /// Accept a device-signed offline slice ([`HeadTrust::Slice`]) at all.
    pub allow_slices: bool,
    /// When `Some`, a `Slice`-state slice is accepted only if one of the device keys
    /// that signed it is in this set. `None` accepts any device key;
    /// `Some(vec![])` accepts no slice.
    pub pinned_devices: Option<Vec<SignerKey>>,
    /// Accept a stack in which a REMEMBERED layer (a head that lists
    /// `memory_facts.parquet`) does not declare every tier exclusion the other
    /// layers of the stack declare. Such a layer was not written under, or cut
    /// for, the tier the stack is read under, so its files may HOLD values the
    /// tier withholds (`docs/design/memory-layer-tier.md`). `true`: the stack
    /// opens and the reader lists the layer (`DuckReader::tier_gaps`); `false`:
    /// the open is refused, naming the layer and what it does not declare.
    /// This judges a DECLARATION, not the files: it is not an integrity check
    /// and not protection.
    pub allow_untiered_memory: bool,
}

impl Default for TrustPolicy {
    /// [`permissive`](Self::permissive).
    fn default() -> Self {
        Self::permissive()
    }
}

impl TrustPolicy {
    /// Refuse only a proven tamper (`Failed`); open unsigned and manifest-less
    /// layers; accept any valid signer. The historical reader behaviour.
    pub fn permissive() -> Self {
        TrustPolicy {
            allow_unsigned: true,
            pinned_signers: None,
            allow_missing_manifest: true,
            allow_slices: true,
            pinned_devices: None,
            allow_untiered_memory: true,
        }
    }

    /// Require every layer to be signed by one of `pinned` keys: refuses
    /// `Unsigned`, a missing or unparseable manifest, and a `Verified` head none
    /// of whose signers is pinned. An empty `pinned` refuses everything (fail
    /// closed); to require a signature without pinning, see
    /// [`strict_any_signer`](Self::strict_any_signer).
    ///
    /// Offline slices: NO device key is pinned yet, so every slice is refused
    /// until [`with_pinned_devices`](Self::with_pinned_devices) names the device
    /// keys to accept; a slice is then accepted only when it is `Slice` by one
    /// of them AND every one of its sources was `Verified` by a key in `pinned`.
    pub fn strict(pinned: impl IntoIterator<Item = SignerKey>) -> Self {
        TrustPolicy {
            allow_unsigned: false,
            pinned_signers: Some(pinned.into_iter().collect()),
            allow_missing_manifest: false,
            allow_slices: true,
            pinned_devices: Some(Vec::new()),
            allow_untiered_memory: false,
        }
    }

    /// Require every layer to carry a valid signature, by ANY key (trust on first
    /// use). Stops the strip-the-signature downgrade, not a re-sign by an
    /// attacker's own key — pin for that. A slice must be device-signed (any
    /// device key) and every one of its sources must have been signed.
    pub fn strict_any_signer() -> Self {
        TrustPolicy {
            allow_unsigned: false,
            pinned_signers: None,
            allow_missing_manifest: false,
            allow_slices: true,
            pinned_devices: None,
            allow_untiered_memory: false,
        }
    }

    /// Pin the device keys whose offline slices are accepted (replaces the set).
    pub fn with_pinned_devices(mut self, devices: impl IntoIterator<Item = SignerKey>) -> Self {
        self.pinned_devices = Some(devices.into_iter().collect());
        self
    }

    /// Does this policy accept a head in this state? `Err` carries the refusal.
    pub fn admit(
        &self,
        manifest: &ManifestStatus,
        trust: &HeadTrust,
        signers: &[SignerKey],
    ) -> Result<(), String> {
        if let HeadTrust::Failed { reason } = trust {
            return Err(format!("snapshot verification failed — {reason}"));
        }
        match manifest {
            ManifestStatus::Present => {}
            ManifestStatus::Missing if self.allow_missing_manifest => return Ok(()),
            ManifestStatus::Unreadable(_) if self.allow_missing_manifest => return Ok(()),
            ManifestStatus::Missing => {
                return Err(
                    "no manifest.json — the trust policy requires a manifest (nothing in this                      directory can be checked)"
                        .to_string(),
                )
            }
            ManifestStatus::Unreadable(why) => {
                return Err(format!(
                    "manifest.json is unreadable ({why}) — the trust policy requires a manifest"
                ))
            }
        }
        match trust {
            HeadTrust::Failed { .. } => unreachable!("handled above"),
            HeadTrust::Unsigned if self.allow_unsigned => Ok(()),
            HeadTrust::Unsigned => Err(
                "unsigned (no attestations.json) — the trust policy requires a signed snapshot"
                    .to_string(),
            ),
            HeadTrust::Verified { .. } => self.admit_signers(signers, "signed"),
            HeadTrust::Slice { by, from } => {
                if !self.allow_slices {
                    return Err(
                        "an offline slice — the trust policy does not accept slices".to_string()
                    );
                }
                if let Some(devices) = &self.pinned_devices {
                    if !by.iter().any(|k| devices.contains(k)) {
                        let ids: Vec<String> = by.iter().map(|k| k.key_id()).collect();
                        return Err(format!(
                            "offline slice cut by device key(s) [{}], none of which is a pinned device",
                            ids.join(", ")
                        ));
                    }
                }
                for src in from {
                    let what = format!("offline slice source {}", src.url);
                    match src.trust {
                        SourceTrust::Verified => {
                            self.admit_signers(&src.signers, &format!("{what} was signed"))?
                        }
                        SourceTrust::Unsigned | SourceTrust::Unrecorded | SourceTrust::Slice
                            if self.allow_unsigned => {}
                        SourceTrust::NoManifest
                            if self.allow_unsigned && self.allow_missing_manifest => {}
                        SourceTrust::Unsigned => {
                            return Err(format!(
                                "{what} was unsigned when the slice was cut — the trust policy \
                                 requires signed sources"
                            ))
                        }
                        SourceTrust::NoManifest => {
                            return Err(format!(
                                "{what} had no manifest when the slice was cut — the trust policy \
                                 requires signed sources"
                            ))
                        }
                        SourceTrust::Slice => {
                            return Err(format!(
                                "{what} was itself an offline slice — the trust policy requires \
                                 sources signed by a publisher"
                            ))
                        }
                        SourceTrust::Unrecorded => {
                            return Err(format!(
                                "{what}: the slice records nothing about its verification — the \
                                 trust policy requires signed sources"
                            ))
                        }
                    }
                }
                Ok(())
            }
        }
    }

    /// The pin rule: with a pinned set, at least one valid signer must be in it.
    fn admit_signers(&self, signers: &[SignerKey], what: &str) -> Result<(), String> {
        let Some(pinned) = &self.pinned_signers else {
            return Ok(());
        };
        if signers.iter().any(|k| pinned.contains(k)) {
            return Ok(());
        }
        let ids: Vec<String> = signers.iter().map(|k| k.key_id()).collect();
        Err(format!(
            "{what} by key(s) [{}], none of which is a pinned signer",
            ids.join(", ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PAE is the DSSE v1 spec vector shape: lengths are BYTE counts in ASCII.
    #[test]
    fn pae_matches_dsse_v1() {
        let got = pae("http://example.com/HelloWorld", b"hello world");
        assert_eq!(
            got,
            b"DSSEv1 29 http://example.com/HelloWorld 11 hello world"
        );
    }

    /// A malformed bundle (garbage base64) is Untrusted, never a panic.
    #[test]
    fn garbage_is_untrusted_not_a_panic() {
        let bundle = AttestationBundle {
            attestations: vec![Attestation {
                payload_type: PAYLOAD_TYPE.to_string(),
                payload: "!!!not base64!!!".to_string(),
                signatures: vec![],
            }],
        };
        assert!(!verify_bundle(&bundle, "abc").is_trusted());
    }

    #[test]
    fn empty_bundle_is_untrusted() {
        let v = verify_bundle(&AttestationBundle::default(), "abc");
        assert_eq!(
            v,
            Verdict::Untrusted {
                reason: "no attestations present".to_string()
            }
        );
    }

    /// The sec:publicKeyMultibase form is the DID-key `z6Mk…` ed25519 encoding
    /// and round-trips exactly; a malformed key is rejected, not silently zeroed.
    #[test]
    fn multibase_roundtrips_ed25519() {
        let key = [7u8; 32];
        let mb = ed25519_to_multibase(&key);
        assert!(mb.starts_with("z6Mk"), "ed25519 did:key form, got {mb}");
        assert_eq!(multibase_to_ed25519(&mb).unwrap(), key);
        assert!(multibase_to_ed25519("Qm-no-z-prefix").is_err());
        assert!(multibase_to_ed25519("z1111").is_err()); // wrong multicodec/length
    }

    // ---- head judgement over bytes + policy --------------------------------

    use ed25519_dalek::{Signer as _, SigningKey};

    fn key(seed: u8) -> SigningKey {
        SigningKey::from_bytes(&[seed; 32])
    }
    fn signer_key(seed: u8) -> SignerKey {
        SignerKey(key(seed).verifying_key().to_bytes())
    }

    /// An anonymous `authored` bundle over `snapshot_id`, signed by `seed`'s key.
    fn bundle_for(seed: u8, snapshot_id: &str) -> Vec<u8> {
        let k = key(seed);
        let stmt = Statement {
            type_: STATEMENT_TYPE.to_string(),
            subject: vec![Subject {
                name: "test".to_string(),
                digest: BTreeMap::from([(DIGEST_KEY.to_string(), snapshot_id.to_string())]),
            }],
            predicate_type: PREDICATE_AUTHORED.to_string(),
            predicate: serde_json::json!({ "snapshot_id": snapshot_id }),
        };
        let payload = serde_json::to_vec(&stmt).unwrap();
        let sig = k.sign(&pae(PAYLOAD_TYPE, &payload));
        serde_json::to_vec(&AttestationBundle {
            attestations: vec![Attestation {
                payload_type: PAYLOAD_TYPE.to_string(),
                payload: STANDARD.encode(&payload),
                signatures: vec![Signature {
                    keyid: None,
                    public_key: STANDARD.encode(k.verifying_key().to_bytes()),
                    sig: STANDARD.encode(sig.to_bytes()),
                }],
            }],
        })
        .unwrap()
    }

    /// A sealed manifest (id derived exactly as the emitter does) with a tier cut.
    fn sealed_manifest() -> Manifest {
        let mut m = Manifest {
            snapshot_id: String::new(),
            format_version: crate::FORMAT_VERSION,
            base_uri: "https://example.org/".to_string(),
            tier: Some(crate::TierManifest {
                name: "insurer".to_string(),
                exclude_nodegroups: vec!["ng-contact".to_string()],
                exclude_models: vec![],
                links_cut: false,
            }),
            provenance: None,
            layer: None,
            handlers: vec![],
            models: vec![],
            artifacts: vec![ArtifactEntry::hashed(
                "tiles_a.parquet".to_string(),
                b"tiles",
            )],
            budgets: crate::Budgets {
                max_result_rows: 1,
                max_group_count: 1,
            },
            date_coverage: Vec::new(),
            compose: None,
        };
        m.snapshot_id = derive_snapshot_id(&m.artifacts, &manifest_digest_bytes(&m).unwrap());
        m
    }
    fn bytes(m: &Manifest) -> Vec<u8> {
        serde_json::to_vec_pretty(m).unwrap()
    }
    fn reason(c: &HeadCheck) -> String {
        match &c.trust {
            HeadTrust::Failed { reason } => reason.clone(),
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[test]
    fn a_signed_consistent_manifest_verifies_from_bytes_alone() {
        let m = sealed_manifest();
        let c = check_head_bytes(&bytes(&m), Some(&bundle_for(1, &m.snapshot_id)));
        assert!(matches!(c.trust, HeadTrust::Verified { authored: 1, .. }));
        assert_eq!(c.signers, vec![signer_key(1)]);
        assert_eq!(c.snapshot_id, m.snapshot_id);
        assert_eq!(c.manifest_status, ManifestStatus::Present);
        assert!(c.admit(&TrustPolicy::permissive()).is_ok());
        assert!(c.admit(&TrustPolicy::strict([signer_key(1)])).is_ok());
        assert!(c.admit(&TrustPolicy::strict_any_signer()).is_ok());
    }

    /// Every field a reader acts on is covered by the id: change one and the
    /// signed id no longer re-derives. Above all the tier cut and the file list.
    #[test]
    fn any_change_to_a_signed_manifest_is_failed() {
        let m = sealed_manifest();
        let att = bundle_for(1, &m.snapshot_id);
        let mut edits: Vec<(&str, Manifest)> = Vec::new();
        let mut e = m.clone();
        e.tier = None;
        edits.push(("tier dropped", e));
        let mut e = m.clone();
        e.tier.as_mut().unwrap().exclude_nodegroups.clear();
        edits.push(("exclusions emptied", e));
        let mut e = m.clone();
        e.artifacts[0].sha256 = hex64('0');
        edits.push(("artifact hash swapped", e));
        let mut e = m.clone();
        e.artifacts.push(ArtifactEntry::hashed(
            "tiles_evil.parquet".to_string(),
            b"evil",
        ));
        edits.push(("artifact added", e));
        let mut e = m.clone();
        e.artifacts[0].path = "tiles_other.parquet".to_string();
        edits.push(("artifact renamed", e));
        let mut e = m.clone();
        e.format_version += 1;
        edits.push(("version changed", e));
        let mut e = m.clone();
        e.base_uri = "https://evil.example/".to_string();
        edits.push(("base uri changed", e));
        for (what, edited) in edits {
            let c = check_head_bytes(&bytes(&edited), Some(&att));
            assert!(reason(&c).contains("altered"), "{what}: {:?}", c.trust);
            assert!(c.signers.is_empty(), "{what}");
            assert!(c.admit(&TrustPolicy::permissive()).is_err(), "{what}");
        }
        // Re-deriving the id for the edited manifest does not help: the signature
        // binds the ORIGINAL id.
        let mut e = m.clone();
        e.tier = None;
        e.snapshot_id = String::new();
        e.snapshot_id = derive_snapshot_id(&e.artifacts, &manifest_digest_bytes(&e).unwrap());
        let c = check_head_bytes(&bytes(&e), Some(&att));
        assert!(reason(&c).contains("different head"), "{:?}", c.trust);
    }

    fn hex64(c: char) -> String {
        std::iter::repeat_n(c, 64).collect()
    }

    #[test]
    fn an_attestation_for_another_head_is_failed() {
        let m = sealed_manifest();
        let c = check_head_bytes(&bytes(&m), Some(&bundle_for(1, "0000000000000000")));
        assert!(reason(&c).contains("different head"));
        let c = check_head_bytes(&bytes(&m), Some(b"{ not json"));
        assert!(reason(&c).contains("attestations.json did not parse"));
        let c = check_head_bytes(&bytes(&m), Some(br#"{"attestations":[]}"#));
        assert!(reason(&c).contains("no attestations present"));
    }

    #[test]
    fn no_attestations_is_unsigned_and_the_policy_decides() {
        let m = sealed_manifest();
        let c = check_head_bytes(&bytes(&m), None);
        assert_eq!(c.trust, HeadTrust::Unsigned);
        assert!(c.admit(&TrustPolicy::default()).is_ok());
        assert!(c.admit(&TrustPolicy::strict_any_signer()).is_err());
        assert!(c.admit(&TrustPolicy::strict([signer_key(1)])).is_err());
        // Unsigned comes before any consistency check (stub manifests).
        let mut stub = m.clone();
        stub.artifacts.clear();
        assert_eq!(
            check_head_bytes(&bytes(&stub), None).trust,
            HeadTrust::Unsigned
        );
    }

    #[test]
    fn pins_are_matched_on_the_key_that_signed() {
        let m = sealed_manifest();
        let c = check_head_bytes(&bytes(&m), Some(&bundle_for(2, &m.snapshot_id)));
        assert!(matches!(c.trust, HeadTrust::Verified { .. }));
        let err = c.admit(&TrustPolicy::strict([signer_key(1)])).unwrap_err();
        assert!(err.contains(&signer_key(2).key_id()), "{err}");
        assert!(c
            .admit(&TrustPolicy::strict([signer_key(1), signer_key(2)]))
            .is_ok());
        assert!(
            c.admit(&TrustPolicy::strict([])).is_err(),
            "empty pin set: fail closed"
        );
        assert!(
            c.admit(&TrustPolicy::permissive()).is_ok(),
            "trust on first use"
        );
    }

    #[test]
    fn a_manifest_that_is_not_a_manifest_is_reported_not_trusted() {
        let c = check_head_bytes(b"{ truncated", None);
        assert!(matches!(c.manifest_status, ManifestStatus::Unreadable(_)));
        assert!(c.manifest.is_none());
        assert!(c.admit(&TrustPolicy::permissive()).is_ok());
        assert!(c.admit(&TrustPolicy::strict_any_signer()).is_err());
        let missing = HeadCheck::without_manifest(ManifestStatus::Missing);
        assert!(missing.admit(&TrustPolicy::permissive()).is_ok());
        assert!(missing
            .admit(&TrustPolicy::strict([signer_key(1)]))
            .is_err());
    }

    #[test]
    fn failed_is_refused_by_every_policy() {
        let failed = HeadTrust::Failed {
            reason: "x".to_string(),
        };
        for p in [
            TrustPolicy::permissive(),
            TrustPolicy::strict_any_signer(),
            TrustPolicy::strict([signer_key(1)]),
        ] {
            assert!(p
                .admit(&ManifestStatus::Present, &failed, &[signer_key(1)])
                .is_err());
        }
    }

    #[test]
    fn signer_key_forms_roundtrip() {
        let k = signer_key(3);
        assert_eq!(SignerKey::from_multibase(&k.multibase()).unwrap(), k);
        assert_eq!(SignerKey::from_base64(&STANDARD.encode(k.0)).unwrap(), k);
        assert_eq!(k.key_id().len(), 16);
    }

    // ---- offline slices ------------------------------------------------------

    /// A bundle with one attestation of `predicate` binding `id` under `digest_key`.
    fn bundle_with(seed: u8, predicate: &str, digest_key: &str, id: &str) -> AttestationBundle {
        let k = key(seed);
        let stmt = Statement {
            type_: STATEMENT_TYPE.to_string(),
            subject: vec![Subject {
                name: "test".to_string(),
                digest: BTreeMap::from([(digest_key.to_string(), id.to_string())]),
            }],
            predicate_type: predicate.to_string(),
            predicate: serde_json::json!({}),
        };
        let payload = serde_json::to_vec(&stmt).unwrap();
        let sig = k.sign(&pae(PAYLOAD_TYPE, &payload));
        AttestationBundle {
            attestations: vec![Attestation {
                payload_type: PAYLOAD_TYPE.to_string(),
                payload: STANDARD.encode(&payload),
                signatures: vec![Signature {
                    keyid: None,
                    public_key: STANDARD.encode(k.verifying_key().to_bytes()),
                    sig: STANDARD.encode(sig.to_bytes()),
                }],
            }],
        }
    }

    #[test]
    fn slice_id_covers_the_exact_manifest_bytes() {
        let a = slice_id(br#"{"kind":"offline-slice"}"#);
        assert_eq!(a.len(), 64);
        assert_eq!(a, slice_id(br#"{"kind":"offline-slice"}"#));
        assert_ne!(
            a,
            slice_id(br#"{"kind": "offline-slice"}"#),
            "whitespace is a change"
        );
        // Domain-separated: not the bare sha256 of the bytes.
        assert_ne!(
            a,
            crate::hex(&Sha256::digest(br#"{"kind":"offline-slice"}"#))
        );
    }

    /// The two kinds of signature are disjoint in both directions, on the role AND
    /// on the digest key.
    #[test]
    fn slice_and_head_attestations_never_stand_in_for_each_other() {
        let id = "abcdabcdabcdabcd";
        let good_slice = bundle_with(1, PREDICATE_SLICE, SLICE_DIGEST_KEY, id);
        assert_eq!(
            verify_slice_bundle(&good_slice, id).unwrap(),
            vec![signer_key(1)]
        );
        assert!(verify_slice_bundle(&good_slice, "another-slice").is_err());
        assert!(
            !verify_bundle(&good_slice, id).is_trusted(),
            "a slice signature is no head vouch"
        );
        assert!(signers(&good_slice, id).is_empty());

        // Slice ROLE but bound as a snapshot id: still not a head vouch, and not a
        // slice vouch either (wrong digest key).
        let b = bundle_with(1, PREDICATE_SLICE, DIGEST_KEY, id);
        assert!(!verify_bundle(&b, id).is_trusted());
        assert!(verify_slice_bundle(&b, id).is_err());

        // Publisher roles, however bound, never vouch for a slice.
        for predicate in [PREDICATE_AUTHORED, PREDICATE_DERIVED, PREDICATE_ENDORSED] {
            for digest_key in [DIGEST_KEY, SLICE_DIGEST_KEY] {
                let b = bundle_with(1, predicate, digest_key, id);
                let err = verify_slice_bundle(&b, id).unwrap_err();
                assert!(err.contains("cannot vouch for an offline slice"), "{err}");
            }
        }
        assert!(
            verify_bundle(&bundle_with(1, PREDICATE_AUTHORED, DIGEST_KEY, id), id).is_trusted()
        );
    }

    #[test]
    fn the_policy_judges_a_slice_on_its_device_key_and_its_sources() {
        let slice_state = |trust: SourceTrust, signers: Vec<SignerKey>| HeadTrust::Slice {
            by: vec![signer_key(9)],
            from: vec![SliceSource {
                url: "https://example.org/head".to_string(),
                snapshot_id: "abcd".to_string(),
                trust,
                signers,
            }],
        };
        let admit = |p: &TrustPolicy, t: &HeadTrust| p.admit(&ManifestStatus::Present, t, &[]);
        let verified = slice_state(SourceTrust::Verified, vec![signer_key(1)]);

        assert!(admit(&TrustPolicy::permissive(), &verified).is_ok());
        assert!(admit(&TrustPolicy::strict_any_signer(), &verified).is_ok());
        // strict: no slice until a device key is pinned.
        assert!(admit(&TrustPolicy::strict([signer_key(1)]), &verified).is_err());
        let strict = TrustPolicy::strict([signer_key(1)]).with_pinned_devices([signer_key(9)]);
        assert!(admit(&strict, &verified).is_ok());
        // Wrong device; wrong publisher; the two sets are not interchangeable.
        let p = TrustPolicy::strict([signer_key(1)]).with_pinned_devices([signer_key(8)]);
        assert!(admit(&p, &verified).unwrap_err().contains("pinned device"));
        let p = TrustPolicy::strict([signer_key(2)]).with_pinned_devices([signer_key(9)]);
        assert!(admit(&p, &verified).unwrap_err().contains("pinned signer"));
        let p = TrustPolicy::strict([signer_key(9)]).with_pinned_devices([signer_key(1)]);
        assert!(admit(&p, &verified).is_err());
        // Sources that were not signed by a publisher: fine by default, never strict.
        for trust in [
            SourceTrust::Unsigned,
            SourceTrust::NoManifest,
            SourceTrust::Slice,
            SourceTrust::Unrecorded,
        ] {
            let t = slice_state(trust, vec![]);
            assert!(admit(&TrustPolicy::permissive(), &t).is_ok(), "{trust:?}");
            assert!(admit(&strict, &t).is_err(), "{trust:?}");
            assert!(
                admit(&TrustPolicy::strict_any_signer(), &t).is_err(),
                "{trust:?}"
            );
        }
        // The switch.
        let mut no_slices = TrustPolicy::permissive();
        no_slices.allow_slices = false;
        assert!(admit(&no_slices, &verified).is_err());
    }
}
