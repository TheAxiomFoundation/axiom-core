# Development bundle and execution contract

This document describes the implemented local checkpoint. The broader
[architecture](architecture.md) is a proposed destination.

## Source and executable identity

`axiom/build-spec/v0` contains a root target and a map of module identifiers to
exact UTF-8 RuleSpec strings. Imports resolve only within that map. Missing
imports and modules outside the resolved closure are errors. A build never
searches a checkout or fetches sources from a network.

`axiom/development-bundle/v0` stores those source strings, a manifest, its SHA-256,
and the compiled artifact as a JSON string. The artifact's string bytes are
hashed exactly, including whitespace. Source comments affect source identity
even when executable bytes do not change.

The manifest binds the root, each source hash, source-closure hash, artifact
hash, strict compiler options, and engine identity. Engine identity contains the
pinned upstream revision, native engine version and artifact format, the
dependency lockfile hash, and the SHA-256 of the executing host binary. In this
checkpoint the host is the CLI, or the embedding test/application binary when
using the Rust library. Identifying that binary fails closed if it cannot be read.

Structured identities use compact UTF-8 JSON with recursively sorted object
keys. Array order remains meaningful, except pins are explicitly sorted by rule
name. This is a versioned local serialization convention, not an implementation
of a general JSON canonicalization standard. Native scalar serialization remains
the authority; semantically similar but differently represented requests may
have different context identities.

The caller supplies an expected manifest digest independently of the mutable
bundle. The verifier checks it, all source and artifact bytes, the running engine
identity, and the real engine's validated artifact loader. It also recompiles the
stored sources and requires the canonical executable bytes to match exactly.
There is no unverified constructor for the facade's `VerifiedBundle` handle.

Rebuild verification costs a compilation on each CLI execution. That deliberate
local tradeoff keeps the initial checkpoint small. A future verified cache or
admission record needs its own immutable identity and invalidation rules.

## Execution boundary

`run` consumes the existing native `CompiledExecutionRequest`. The Rust engine's
types own semantics; the facade adds rejection checks where Serde would otherwise
silently ignore fields, including buffered tagged scalar values and flattened
periods. Serde also reads a record written as a list of its values, which would
hide a field from those checks, so the facade rejects that form. The native
response is retained whole under `result`.

Requests are parsed from their original bytes so duplicate object keys cannot
disappear in a map conversion. Unknown fields, duplicate pins, reversed input,
relation or query intervals, and unsupported assessment dates are errors. Any
`assessment_date` key is rejected, including null, because knowledge-time
selection is not implemented. Valid-time rule versions use the native engine's
interval semantics. This does not infer dimensional validity of arbitrary periods.

The pinned engine selects derived-rule and parameter versions using
`period.start`. It does not split or prorate a query across version boundaries,
and a `month` label does not require a calendar-month interval. A custom period
spanning December 2026 through January 2027 therefore selects the 2026 version
when an input covers that whole interval. The facade checks interval ordering;
it preserves these native temporal semantics.

Dataset binding uses the native strict binder before execution. Rule pins use
the existing engine's rule names. A pin creates a request scenario and modifies
an in-memory execution copy; it does not rewrite the stored baseline artifact.

An input record's `entity` field participates in relation-slot diagnostics, but
scalar lookup uses the input name, `entity_id`, and period. Changing only `entity`
can therefore leave execution unchanged when no relation diagnostic applies.
Strict parsing rejects unrecognized fields; it does not give recognized fields
semantics beyond those implemented by the pinned engine.

The private `axiom/execution-receipt/v0` records:

- The bundle and executable hashes, running engine identity, and wire version.
- The explicit scenario (sorted native pins), including a hash for the empty
  scenario, normalized native queries, and execution mode.
- A context hash over that object. The complete native result and trace are
  returned separately under `result`.

The context does **not** hash the household dataset or the result. Two households
with the same query identifiers, periods, outputs and scenario can share a
context hash. Preserve the original private request alongside a receipt for
replay. No result signature or public receipt authenticity is claimed.

Python is a subprocess transport. It sends the unchanged JSON object on stdin,
retains the entire Rust response, and propagates structured errors. Python does
not have a second evaluator or mirrored typed request/response models. Its
timeout bounds one subprocess; it is not a durable job or engine resource quota.

## Trust and unsupported capabilities

Every bundle and receipt declares `development_unsigned`. An expected digest
can pin self-authored source but cannot make it an official release. These
fixtures do not establish legal interpretation or independent oracle coverage.

Source strings must be trusted development input. The wrapper does not repair
the engine's unresolved type and arithmetic guarantees, catch every possible
panic, or provide hostile-program sandboxing. The CLI limits each input to
16 MiB; that is not an execution memory or CPU limit.

Exact host-binary matching rejects bundles from a different build, even if its
engine version string matches. The binary hash is measured locally from the
current executable path and is not an attestation against a hostile host or
filesystem. It does not describe dynamically loaded system-library state.

Bundle files use exclusive creation and are never overwritten. The builder
rejects serialized bundles over the same 16 MiB reader limit before opening
the output file. A failed write
may leave a partial file that cannot verify. This is not a transactional object
store or compare-and-swap publication mechanism.

Signed admission, source-authority integration, knowledge-time reconstruction,
public or tenant-scoped scenario identity, publication, garbage collection,
HTTP/WASM adapters, and durable jobs remain future deliverables.

## Local replay identity

The optional Rust function `identity::observe` accepts a named local package
or a build spec and an independently supplied expected bundle digest.
It verifies the selection before execution. The caller gets the full private
receipt and a separate identity. To compare replays, retain the identity's
`digest` and pass it with the next observation to `identity::check`. A name
without an observation returns `Status::Unknown`. A mismatch returns an error.

The identity includes the source closure, exact base bytes, executor binary,
adapter source (`execution.rs`), query periods, output list digests and modes.
It leaves out input values, entity ids, the result, the receipt's context
digest and the engine's fallback reason. So `Status::Match` means the same
package name, program, path, requested pins, query periods, requested outputs
and modes. It does not mean the same household, inputs or amounts. The private receipt holds the omitted fields except the
input values. Keep the original request for those.

`check` compares the record it is given and doesn't run anything. The fields of
`Identity` are public, so a match describes a run only if nobody has changed the
record since `observe` returned it.

Three digests cover exact bytes: `base_artifact_sha256` (the stored artifact),
`executor_sha256` (the running binary) and `adapter_source_sha256`
(`execution.rs` only). The others cover canonical JSON of structured values,
not request bytes: `bundle_sha256`, `source_closure_sha256`,
`effective_program_id`, `requested_pins_sha256`, `applied_pins_sha256` and
each query's `outputs_sha256`.

The pinned engine applies pins internally (engine `src/api.rs:322-398`).
Core derives the effective program ID by hashing the version tag, base
artifact SHA-256, full engine identity and applied scenario SHA-256 as a
canonical JSON array. The engine exposes no byte stream after applying pins.
"Applied" means that the engine accepted the pins without error. Core computes
that digest from the pins it sends. In `explain` mode, the receipt's trace
shows the pinned value in the `executed_expression` of each pinned rule that
the query evaluates.

`Policy::AsRequested` runs the native request and propagates failures.
`Policy::UseBase` explicitly discards requested pins before execution and
records a fallback with separate requested and applied digests. The engine
never sees the discarded pins, so a fallback identity does not show that they
were valid. A successful pin counts as a scenario even when the value stays
the same. The ordinary CLI and Python transport have no automatic retry or
change to their receipts.

The engine's mode fallback is separate from `Path::Fallback`. The engine can
run a `fast` request in `explain` mode, for example when a query asks for a
parameter. The identity then records different requested and actual modes, and
its path stays the same.

Keep observations private. Digests of small sets of pin values can reveal them.
A custom period's `name` is caller text that appears in `queries`, so keep it
private too.

Run `cargo test --locked --test co_snap_identity`. The January 2026 Colorado
SNAP case checks the earned income deduction. The household is synthetic; the
rules are not. The fixture copies two public CC0 module strings verbatim from
[rulespec-us at 80668176](https://github.com/TheAxiomFoundation/rulespec-us/tree/80668176b0537af67afe010aa13a3ebca4deb99c/us/statutes/7/2014/e)
(`2.yaml` and `2/B.yaml`). In a clone of that repository,
`git show 80668176:us/statutes/7/2014/e/2.yaml | shasum -a 256` prints
`5cc15bdd403d91f6838defdea2c32c80d174915daf43a1a0a1ebc1b18dce0904`, and the same
command for `2/B.yaml` prints
`f6df3554f1b7dfc588d313652f77c9331ae2272e3086a537fd72bbdebd7cfe66`. The digests of
the fixture's two strings are the same. The test pins their closure digest and builds
the expected manifest in the test binary because that binary forms part
of the identity. It maps two facts from the
[Colorado example](https://github.com/TheAxiomFoundation/rulespec-us/blob/80668176b0537af67afe010aa13a3ebca4deb99c/us-co/policies/cdhs/snap/fy-2026-benefit-calculation.test.yaml#L157-L214)
to the atomic root. The scenario uses the subject amount from
[the federal companion](https://github.com/TheAxiomFoundation/rulespec-us/blob/80668176b0537af67afe010aa13a3ebca4deb99c/us/statutes/7/2014/e/2.test.yaml#L9-L16).
The test makes no claim about eligibility or the final allotment.
