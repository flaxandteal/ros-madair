# Integrity for remote heads and offline slices

*2026-11-30. Follows a code trace of the "take an area offline" path. Parts 1 to 3 are built
and described here as built; part 4 is a proposal that needs a decision and a spike before code.*

## What is checked (as built)

| Path | Format version | Signature | File contents |
|---|---|---|---|
| `open_layers` / `open_layers_with_policy` (local head directories) | exact match | `TrustPolicy`; default refuses `Failed`, opens `Unsigned` | every listed file re-hashed; an unlisted `*.parquet` is `Failed` (signed heads) |
| `open_http`, `open_http_layers` (+ `_with_policy`) | exact match | same policy, over `manifest.json` + `attestations.json` fetched whole, once | **none**: the manifest is checked against itself and its signature, never against the data files |
| `open`, `open_with`, `open_offline` (file glob) | none | none | none (documented on each) |
| `export_offline_layers` (+ `_with_policy`, `_signed`) | sources gated as above | refuses a source the policy rejects; optionally signs the slice with the device key | hashes its own output and the carried source evidence |
| Opening a slice (`open_layers` on the slice root or its `layer-<i>` dirs) | exact match on the slice manifest | `verify_slice`: `Slice` / `Unsigned` / `Failed`, under the same policy | every listed file re-hashed; unlisted `*.parquet` is `Failed`; carried source evidence re-verified |

Not closed, by design of the permissive default: deleting `attestations.json`, or deleting or
corrupting `manifest.json`, downgrades a signed local head to one that still opens (as
`Unsigned` / "no manifest", reported by `layer_trust()`). Only a strict policy refuses those.
The `hydrate_layers` / `with_layer` path opens layers through the ungated glob opener.

## Part 1 — local gaps (built)

- **Unlisted files.** `ros_madair_format::verify::verify_snapshot` returns `Failed`, naming the
  file, when a SIGNED head directory holds a data file its manifest does not list. A data file
  is any `*.parquet` (extension compared case-insensitively) found by a recursive walk that
  mirrors the emitter's (`hash_parquet_artifacts`): so the Hive layout
  `tiles_<g>/nodegroup_id=<ng>/data_0.parquet` from `--partition-by-nodegroup` is covered, and
  dot-directories are skipped. Everything else may sit beside a head unlisted: `manifest.json`,
  `attestations.json`, `graph.json` and `*.nodegroup_intervals.json` (when they were added after
  a `sign_head`; a `seal_and_sign` lists `*.json` and they are then hashed), a slice's
  `source-manifest.json` / `source-attestations.json`, and application files (signing keys,
  `summary.json`, `summary.bin`, `basemap.pmtiles`, `.region`). A listed path that is absolute
  or contains `..` is `Failed`.
- **Unsigned heads stay `Unsigned`** with unlisted or altered files: without a signature the
  manifest is not evidence (whoever adds a file can rewrite the list), and pre-signing stub
  manifests list nothing. An `attestations.json` that exists but cannot be read or parsed is
  `Failed`, not `Unsigned`.
- **`TrustPolicy`** (`ros_madair_format::attest`, re-exported by `ros-madair-duck`):
  `allow_unsigned`, `pinned_signers: Option<Vec<SignerKey>>`, `allow_missing_manifest`,
  `allow_slices`, `pinned_devices: Option<Vec<SignerKey>>`, and (2026-12-03)
  `allow_untiered_memory` (permissive: `true`, the reader reports the layer; both strict
  constructors: `false`, the open is refused): whether a stack may hold a remembered layer that
  does not declare the tier it is stacked with. That one judges a declaration, not integrity:
  see `memory-layer-tier.md`. `Failed` is refused by every
  policy. Constructors: `permissive()` (= `Default`: today's behaviour), `strict(pinned)`,
  `strict_any_signer()`, and `.with_pinned_devices(keys)`.
- **`DuckReader::open_layers_with_policy(dirs, &policy)`**; `open_layers` calls it with the
  default. Each layer is judged once (`check_snapshot` → `HeadCheck`), and the version rule and
  tier exclusions are read from the manifest that was judged.
- **`DuckReader::layer_trust()`** → `&[LayerTrust]`, one per layer in stack order: `source`,
  `trust`, `manifest` (`Present` / `Missing` / `Unreadable`), `snapshot_id`, `signers`
  (`signer_key_ids()`), `slice_root`. Empty for the glob openers.

## Part 2 — remote heads (built)

- `open_http` / `open_http_layers` fetch `manifest.json` and `attestations.json` whole, once
  each (`read_blob` over httpfs), and judge them with `judge_remote_head(label, manifest_bytes,
  attestation_bytes, &policy)` — a pure function, unit-tested without a server. It requires the
  real `Manifest` type, the exact version, `check_head_bytes` (the same judgement the local path
  runs, without the file re-hash), then the policy. `_with_policy` variants; the default equals
  the local default. A missing `attestations.json` is HTTP 404 only; any other fetch failure (403,
  5xx, unreachable) is an error, not "unsigned" — a host must not be able to hide a signature
  by answering 403.
- **What is recomputed without the file bytes:** the whole `snapshot_id`, from the manifest's
  artifact list as listed (each entry's `sha256` string) plus the digest of the manifest with
  the id removed. So the artifact list, the hashes it claims, `format_version`, the tier
  exclusions, handlers, models and budgets are all bound to the signed id. **What is not:**
  that any data file's bytes hash to its listed `sha256`.
- The store URL lists come from the judged manifest only, and both HTTP openers now enforce its
  tier exclusions (union over layers), as `open_layers` does.
- `export_offline_layers_with_policy` refuses a source the policy rejects before writing
  anything; records per source the trust state, signer keys and judged `snapshot_id`
  (`SourceSnapshot.trust` / `signers` / `signer_key_ids` / `manifest_file` /
  `attestations_file`); and copies the judged `manifest.json` / `attestations.json` to
  `layer-<i>/source-manifest.json` / `source-attestations.json`, listed and hashed with the
  layer's files. A remote source is fetched once for the composed and the per-layer reader.
  Stale `*.parquet` and evidence files from a previous export are cleared from layer dirs.

**What this does not prove.** Under range reads the bytes of a data file are never compared
with the manifest's hash, so a host that serves a valid signed manifest beside altered Parquet
files is not detected. Part 2 defends against a wrong, stale, unsigned or re-signed head, and
against tier exclusions being dropped. It does not defend against a hostile file host. Only
part 4 does. Documentation and any UI wording must say "signed manifest", not "verified data",
for remote reads until then.

## Part 3 — verifiable slices (built)

A slice is a subset, so the publisher's signature over the whole head can never cover it. The
claim a slice can honestly make is: *this device cut these files, they are unaltered since, and
at cut time the source's manifest was signed by K*.

- **Signing.** `export_offline_layers_signed(…, &policy, &signer)` takes a
  `ros_madair_format::attest::SliceSigner` (implemented by `ros_madair_emit::SigningIdentity`)
  and writes `<slice>/attestations.json`; `ros_madair_emit::sign_slice(dir, key_path)` signs an
  existing slice in place. Without a signer the slice is unsigned, as before.
- **Role.** A new `Role::Slice` / `PREDICATE_SLICE`, bound under its own digest key
  (`slice_id`, not `snapshot_id`). The existing `Role::Derived` is a PUBLISHER role (unrelated to the `HeadTrust::Slice` state, which is named after `Role::Slice`; `DerivedManifest` keeps its name and wire format and only means "carved from other snapshots"). It is a publisher role (a packager
  vouching for a head it derived from public records) and is not reused. Head verification
  refuses a slice-role attestation; slice verification accepts only the slice role.
- **Subject.** `ros_madair_format::attest::slice_id(manifest_json_bytes)`: sha256 over a domain
  tag and the exact bytes of the slice's `manifest.json`, which lists every file's hash.
- **State.** `HeadTrust::Slice { by: Vec<SignerKey>, from: Vec<SliceSource> }`, with
  `SliceSource { url, snapshot_id, trust: SourceTrust, signers }` and `SourceTrust` one of
  `Verified`, `Unsigned`, `NoManifest`, `Slice`, `Unrecorded`. A slice never reports `Verified`.
- **`verify_slice(root)`** (`check_slice` for the full result): re-hashes every listed file of
  every layer; refuses an unlisted data file (the Part 1 rule, per layer directory); re-judges
  each source's carried evidence and requires it to equal the record (state, snapshot id,
  signer keys); then checks the device signature. Returns `Slice`, `Unsigned` (no signature,
  everything else holds) or `Failed`.
- **Reader.** `open_layers` accepts a slice by its ROOT (expanding to its layer directories)
  or by its `layer-<i>` directories (recognised through the slice manifest in the parent
  directory). Either way the whole slice is judged once and passes the version rule and the
  policy. A slice layer inherits the tier exclusions of its carried source manifest. A
  directory inside a slice root that the slice does not list (and with no manifest of its own)
  is refused.
- **Policy.** Default: refuse `Failed`; accept `Slice` and unsigned slices. `strict(pubs)`
  accepts no slice until `.with_pinned_devices(devs)`; then a slice must be `Slice` by a
  pinned device key and every source must have been `Verified` by a pinned publisher key.
- **Format.** `FORMAT_VERSION` is unchanged. The new `SourceSnapshot` fields are additive and
  defaulted; a slice written before them parses and is `Unsigned` at best (signed in place it
  becomes `Slice` from an `Unrecorded` source). The slice's signature is a separate file.

**What `Slice` does not prove.** That the rows are a faithful subset of the publisher's data
(part 4); and, for a source read over HTTP, that the source's data files matched its manifest.
A `layer-<i>` directory moved out of its slice root is an ordinary manifest-less directory:
the default policy opens it ungated, a strict policy refuses it.

## Part 4 — prove a range-read subset (proposal, format change)

To detect altered data under range reads, the signed manifest must commit to units smaller
than a file.

- Per file, a list (or Merkle root) of hashes of each Parquet row group's bytes, plus the
  footer. A reader hashes exactly the row groups it fetched and compares.
- Cost: one hash per row group in the manifest (at 8,192-row groups, about 1,200 hashes per
  10M edges per edge file; a few hundred KB per head at that scale), and hashing on read.
  DuckDB's httpfs does not expose fetched byte ranges, so the check has to be either a
  verifying fetch layer in front of DuckDB or a post-hoc check of the row groups a query's
  plan touched. That is the hard part and needs a spike before a design.
- With this, a slice can carry the source's per-row-group hashes for the rows it kept, and the
  publisher's signature then does cover the slice's source data.
- Human gate: format bump, and whether the read-side cost is acceptable for browsers.

## Order

1 to 3 are built. 4 only after a spike shows the read-side check is feasible with duckdb and
duckdb-wasm.
