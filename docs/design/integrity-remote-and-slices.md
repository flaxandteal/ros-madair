# Integrity for remote heads and offline slices

*2026-11-30. Follows a code trace of the "take an area offline" path. Parts 1 and 2 are approved
and being built; parts 3 and 4 are proposals that need a decision before code.*

## What is checked today

| Path | Format version | Signature | File contents |
|---|---|---|---|
| `open_layers` (local head directories) | exact match | refuses `Failed`; `Unsigned` opens | files listed in the manifest are re-hashed |
| `open_http`, `open_http_layers` | none | none; `attestations.json` is never fetched | none |
| `open`, `open_with`, `open_offline` (file glob) | none | none | none |
| `excise` / `export_offline_layers` | writes its own | slice is not signed | hashes its own output only |
| Opening a slice later | none | none; no verifier can parse a slice manifest | none |

Weaknesses on the gated local path:

- Deleting `attestations.json` downgrades a head to `Unsigned`, which opens.
- Files in the head directory that the manifest does not list are never hashed, but the
  reader's globs pick them up.
- Trust is on first use: any key inside the envelope yields `Verified`. Pinning is left to the
  application.
- A directory whose manifest fails to parse, or that has none, is opened without either gate.
- The HTTP openers ignore the manifest's access-tier exclusions.

## Part 1 — close the local gaps (approved)

- `verify_snapshot` returns `Failed` when the head directory holds a data file the manifest
  does not list.
- A `TrustPolicy` passed at open: whether `Unsigned` is acceptable, an optional set of pinned
  signer keys, and whether a missing or unparseable manifest is acceptable. `open_layers`
  keeps today's permissive behaviour by default so fixtures and unsigned local builds still
  open; a strict policy refuses all three.
- The reader records each layer's trust result and exposes it, so an application can show
  what it actually opened instead of re-verifying separately.

## Part 2 — verify a remote head before using it (approved)

- The HTTP openers fetch `manifest.json` and `attestations.json` whole, apply the exact
  version rule, check the signature over the snapshot id, recompute the snapshot id from the
  manifest so the manifest is self-consistent, and apply the same `TrustPolicy`.
- They read only the files the verified manifest lists, and apply its tier exclusions.
- `export_offline_layers` refuses to cut from a source that fails the policy, and records in
  the slice what it verified (signer key ids, snapshot id) together with a copy of each
  source's manifest and attestations.

**What this does not prove.** Under range reads the bytes of a data file are never compared
with the manifest's hash, so a host that serves a valid signed manifest beside altered Parquet
files is not detected. Part 2 defends against a wrong, stale, unsigned or re-signed head, and
against tier exclusions being dropped. It does not defend against a hostile file host. Only
part 4 does. Documentation and any UI wording must say "signed manifest", not "verified data",
for remote reads until then.

## Part 3 — make slices verifiable (proposal)

A slice is a subset, so the publisher's signature over the whole head can never cover it. The
honest claim is: *this device cut these rows from a head whose manifest it verified as signed
by K*.

- Sign the slice manifest with the device key, with a distinct role ("derived") so it cannot
  be mistaken for a publisher signature.
- Add `verify_slice`: re-hash the slice's listed files, refuse unlisted ones, check the device
  signature, and check the carried source manifest and attestations from part 2.
- A new trust state, e.g. `Derived { by: device key, from: [source signer, snapshot id] }`,
  distinct from `Verified`. `open_layers` uses it for slice directories and applies the same
  policy type (pinned device keys, pinned source keys).
- Needs: a decision on the trust-state name and what an application should show for it; a
  `FORMAT_VERSION` consideration (the slice manifest gains fields; the head format does not
  change).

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

1 and 2 now. 3 next if offline slices are to be opened by any application. 4 only after a
spike shows the read-side check is feasible with duckdb and duckdb-wasm.
