//! Opt-in observation for local replay. No automatic retry, routing or publication.
use crate::{
    Error, Result,
    bundle::{self, BuildSpec, Bundle},
    digest,
    execution::{ExecutionReceipt, Scenario, execute_parsed, parse_request},
    sha256,
};
use axiom_rules_engine::{api::ExecutionMode, spec::PeriodSpec};
use serde::Serialize;
use std::collections::BTreeMap;

pub enum Selection<'a> {
    Named {
        packages: &'a BTreeMap<String, Bundle>,
        name: &'a str,
    },
    Root(&'a BuildSpec),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    AsRequested,
    /// Explicit caller decision for a request with pins. `observe` never
    /// switches to this by itself.
    UseBase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Path {
    Base,
    Scenario,
    Fallback,
}

#[derive(Clone, Debug, Serialize)]
pub struct QueryScope {
    pub period: PeriodSpec,
    pub outputs_sha256: String,
}

/// Keep even these identifiers local. Digests of low-entropy pins can be guessed.
/// The full response, queries and input values do not belong in diagnostics.
#[derive(Clone, Debug, Serialize)]
pub struct Identity {
    pub format: &'static str,
    /// None for an explicit root build.
    pub package: Option<String>,
    pub root: String,
    pub path: Path,
    pub bundle_sha256: String,
    pub source_closure_sha256: String,
    pub base_artifact_sha256: String,
    pub effective_program_id: String,
    pub adapter_source_sha256: String,
    pub executor_sha256: String,
    pub requested_pins_sha256: String,
    pub applied_pins_sha256: String,
    pub queries: Vec<QueryScope>,
    pub requested_mode: ExecutionMode,
    pub actual_mode: ExecutionMode,
}

/// Resolve locally, verify against the independent manifest digest, then
/// measure the successful call. Keep the original private receipt intact.
pub fn observe(
    selection: Selection<'_>,
    expected_bundle: &str,
    request_json: &str,
    policy: Policy,
) -> Result<(Identity, ExecutionReceipt)> {
    // Native errors can include input values. Keep their stable codes.
    observe_inner(selection, expected_bundle, request_json, policy)
        .map_err(|e| Error::new(&e.code, "local observation failed"))
}

fn observe_inner(
    selection: Selection<'_>,
    expected_bundle: &str,
    request_json: &str,
    policy: Policy,
) -> Result<(Identity, ExecutionReceipt)> {
    let built;
    let (package, selected) = match selection {
        Selection::Named { packages, name } => {
            let selected = packages
                .get(name)
                .ok_or_else(|| Error::new("unknown_package", "no local bundle for that name"))?;
            (Some(name.to_owned()), selected)
        }
        Selection::Root(spec) => {
            built = bundle::build(spec)?;
            (None, &built)
        }
    };
    let verified = bundle::verify(selected, expected_bundle)?;
    let mut request = parse_request(request_json)?;
    let requested_pins_sha256 = digest(&Scenario {
        pins: request.pins.clone(),
    })?;
    let path = match (policy, request.pins.is_empty()) {
        (Policy::AsRequested, true) => Path::Base,
        (Policy::AsRequested, false) => Path::Scenario,
        (Policy::UseBase, false) => {
            request.pins.clear();
            Path::Fallback
        }
        (Policy::UseBase, true) => {
            return Err(Error::new(
                "no_scenario",
                "fallback requires requested pins",
            ));
        }
    };

    let receipt = execute_parsed(&verified, request)?;
    let context = &receipt.context;
    // The pinned engine applies pins internally. It returns no post-pin
    // bytes. Identify its effective program by the inputs to that operation.
    let effective_program_id = digest(&(
        "axiom/effective-program/v1",
        &context.artifact_sha256,
        &context.engine,
        &context.scenario_sha256,
    ))?;
    let queries = context
        .queries
        .iter()
        .map(|q| {
            Ok(QueryScope {
                period: q.period.clone(),
                outputs_sha256: digest(&q.outputs)?,
            })
        })
        .collect::<Result<_>>()?;
    let identity = Identity {
        format: "axiom/local-execution-identity/v1",
        package,
        root: verified.manifest().root.clone(),
        path,
        bundle_sha256: context.bundle_sha256.clone(),
        source_closure_sha256: verified.manifest().source_closure_sha256.clone(),
        base_artifact_sha256: context.artifact_sha256.clone(),
        effective_program_id,
        adapter_source_sha256: sha256(include_bytes!("execution.rs")),
        executor_sha256: context.engine.execution_host_sha256.clone(),
        requested_pins_sha256,
        applied_pins_sha256: context.scenario_sha256.clone(),
        queries,
        requested_mode: context.mode.clone(),
        actual_mode: receipt.result.metadata.actual_mode.clone(),
    };
    Ok((identity, receipt))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    Match,
    Unknown,
}

/// A remote name alone supplies no observation. A mismatch is an error.
/// The caller retains the expected digest independently of this replay.
pub fn check(expected_sha256: &str, observed: Option<&Identity>) -> Result<Status> {
    match observed {
        None => Ok(Status::Unknown),
        Some(value) if digest(value)? == expected_sha256 => Ok(Status::Match),
        Some(_) => Err(Error::new(
            "identity_mismatch",
            "execution identity changed",
        )),
    }
}
