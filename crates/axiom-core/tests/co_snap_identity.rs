//! January 2026 Colorado SNAP replay: a synthetic household over real modules.
//! Source pins in docs/prototype-contract.md.
use axiom_core::{
    bundle::{self, BuildSpec, Bundle},
    digest,
    execution::{self, ExecutionReceipt},
    identity::{Path, Policy, Selection, Status, check, observe},
    parse_json,
};
use axiom_rules_engine::api::ExecutionMode;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const PACKAGE: &str = "co-snap/earned-income-deduction";
const OUTPUT: &str = "us:statutes/7/2014/e/2#snap_earned_income_deduction";
const PINNED_RULE: &str = "us:statutes/7/2014/e/2#snap_earned_income_subject_to_deduction";
const RATE: &str = "us:statutes/7/2014/e/2/B#snap_earned_income_deduction_rate";
const SOURCES: &str = "729a850928960f87aa0f34e16389faf37d39201630ccbd8770be1cc8adcac462";

fn fixture() -> (BuildSpec, BTreeMap<String, Bundle>) {
    let spec: BuildSpec =
        parse_json(include_str!("../../../fixtures/co-snap-deduction.json")).unwrap();
    let bundle = bundle::build(&spec).unwrap();
    assert_eq!(bundle.manifest.source_closure_sha256, SOURCES);
    (spec, BTreeMap::from([(PACKAGE.to_string(), bundle)]))
}

fn request(pinned: bool) -> String {
    request_with_supplementation(pinned, "0")
}

fn request_with_supplementation(pinned: bool, supplementation: &str) -> String {
    let interval = json!({"start":"2026-01-01", "end":"2026-01-31"});
    let input = |name: &str, value: &str| {
        json!({
            "name": format!("us:statutes/7/2014/e/2#input.{name}"),
            "entity":"Household", "entity_id":"synthetic:1", "interval":interval,
            "value":{"kind":"decimal","value":value}
        })
    };
    let mut req = json!({
        "mode":"explain",
        "dataset":{"inputs":[input("snap_countable_earned_income","1000"),
                             input("work_supplementation_earned_income",supplementation)]},
        "queries":[{"entity_id":"synthetic:1",
                    "period":{"period_kind":"month","start":"2026-01-01","end":"2026-01-31"},
                    "outputs":[OUTPUT]}]
    });
    if pinned {
        req["pins"] = json!([{"rule":"snap_earned_income_subject_to_deduction",
                             "value":{"kind":"decimal","value":"750"}}]);
    }
    req.to_string()
}

fn amount(receipt: &ExecutionReceipt) -> String {
    let result = serde_json::to_value(&receipt.result).unwrap();
    let outputs = result["results"][0]["outputs"].as_object().unwrap();
    assert_eq!(outputs.len(), 1);
    assert_eq!(outputs[OUTPUT]["unit"], "USD");
    outputs[OUTPUT]["value"]["value"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn replay_distinguishes_facts_from_pins() {
    let (_, packages) = fixture();
    let expected = &packages[PACKAGE].manifest_sha256;
    let run = |raw: &str| {
        let named = Selection::Named {
            packages: &packages,
            name: PACKAGE,
        };
        observe(named, expected, raw, Policy::AsRequested).unwrap()
    };

    let baseline = request(false);
    let supplemented = request_with_supplementation(false, "250");
    assert!(baseline != supplemented);
    let (base, original) = run(&baseline);
    let (facts, adjusted) = run(&supplemented);
    assert_eq!(amount(&original), "200");
    assert_eq!(amount(&adjusted), "150");

    // Changing a fact preserves the execution context but changes the receipt.
    assert_eq!(facts.path, Path::Base);
    let base_id = digest(&base).unwrap();
    assert_eq!(check(&base_id, Some(&facts)).unwrap(), Status::Match);
    assert_eq!(adjusted.context_sha256, original.context_sha256);
    let context_id = digest(&original.context).unwrap();
    assert_eq!(digest(&adjusted.context).unwrap(), context_id);
    let receipt_id = digest(&original).unwrap();
    assert_ne!(digest(&adjusted).unwrap(), receipt_id);

    // The pin produces the same deduction through a different effective program.
    let (scenario, pinned) = run(&request(true));
    assert_eq!(amount(&pinned), amount(&adjusted));
    assert_eq!(scenario.path, Path::Scenario);
    assert_ne!(scenario.effective_program_id, facts.effective_program_id);

    let (replayed, replay) = run(&baseline);
    assert_eq!(digest(&replayed).unwrap(), base_id);
    assert_eq!(digest(&replay).unwrap(), receipt_id);

    // The program id covers the base artifact and engine as well as the pins.
    for (identity, receipt) in [(&base, &original), (&scenario, &pinned)] {
        let parts = (
            "axiom/effective-program/v1",
            &receipt.context.artifact_sha256,
            &receipt.context.engine,
            &receipt.context.scenario_sha256,
        );
        assert_eq!(identity.effective_program_id, digest(&parts).unwrap());
    }

    for identity in [&base, &facts, &scenario] {
        let projection = serde_json::to_string(identity).unwrap();
        for private in [
            "synthetic:1",
            "entity_id",
            "dataset",
            "snap_countable_earned_income",
            "work_supplementation_earned_income",
            "\"0\"",
            "\"250\"",
            "\"750\"",
            "\"1000\"",
        ] {
            assert!(!projection.contains(private));
        }
    }
}

#[test]
fn distinguish_four_paths_preserving_native_execution() {
    let (spec, packages) = fixture();
    let expected = &packages[PACKAGE].manifest_sha256;
    let named = || Selection::Named {
        packages: &packages,
        name: PACKAGE,
    };
    let (base, receipt) = observe(named(), expected, &request(false), Policy::AsRequested).unwrap();
    let verified = bundle::verify(&packages[PACKAGE], expected).unwrap();
    let original = execution::execute(&verified, &request(false)).unwrap();
    assert_eq!(digest(&original).unwrap(), digest(&receipt).unwrap());
    assert_eq!(amount(&receipt), "200");
    assert_eq!(base.path, Path::Base);
    assert_eq!(base.package.as_deref(), Some(PACKAGE));
    assert_eq!(base.source_closure_sha256, SOURCES);
    let expected_id = digest(&base).unwrap();
    assert_eq!(check(&expected_id, Some(&base)).unwrap(), Status::Match);
    assert_eq!(check(&expected_id, None).unwrap(), Status::Unknown);

    let (root, rebuilt) = observe(
        Selection::Root(&spec),
        expected,
        &request(false),
        Policy::AsRequested,
    )
    .unwrap();
    assert_eq!(root.package, None);
    assert_eq!(root.effective_program_id, base.effective_program_id);
    assert_eq!(amount(&rebuilt), "200");
    assert!(check(&expected_id, Some(&root)).is_err());

    let (scenario, changed) =
        observe(named(), expected, &request(true), Policy::AsRequested).unwrap();
    assert_eq!(amount(&changed), "150");
    assert_eq!(scenario.path, Path::Scenario);
    assert_eq!(scenario.base_artifact_sha256, base.base_artifact_sha256);
    assert_ne!(scenario.effective_program_id, base.effective_program_id);
    // Core computes both digests, so this shows only that it dropped no pins.
    assert_eq!(scenario.requested_pins_sha256, scenario.applied_pins_sha256);

    // A successful pin can leave the amount unchanged. The engine's trace shows
    // the pinned value in the expression it ran.
    let same_amount = request(true).replace("750", "1000");
    let (same, matching) = observe(named(), expected, &same_amount, Policy::AsRequested).unwrap();
    assert_eq!(amount(&matching), amount(&receipt));
    assert_eq!(same.path, Path::Scenario);
    assert_ne!(same.effective_program_id, base.effective_program_id);
    // Two pin values are two programs.
    assert_ne!(same.effective_program_id, scenario.effective_program_id);
    let result = serde_json::to_value(&matching.result).unwrap();
    let executed = result["results"][0]["trace"][PINNED_RULE]["executed_expression"].as_str();
    let pinned = "(if (0 == 0) then 1000 else ";
    assert!(executed.unwrap().starts_with(pinned));

    let (fallback, retried) = observe(named(), expected, &request(true), Policy::UseBase).unwrap();
    assert_eq!(amount(&retried), "200");
    assert_eq!(fallback.path, Path::Fallback);
    assert_eq!(
        fallback.requested_pins_sha256,
        scenario.requested_pins_sha256
    );
    assert_eq!(fallback.applied_pins_sha256, base.applied_pins_sha256);
    assert_eq!(fallback.effective_program_id, base.effective_program_id);
    assert!(check(&digest(&scenario).unwrap(), Some(&fallback)).is_err());
    assert!(check(&expected_id, Some(&fallback)).is_err());
    let projection = serde_json::to_string(&scenario).unwrap();
    for sensitive in [
        "synthetic:1",
        "snap_countable_earned_income",
        "\"1000\"",
        "\"750\"",
    ] {
        assert!(!projection.contains(sensitive));
    }
}

#[test]
fn record_requested_and_actual_modes() {
    let (spec, packages) = fixture();
    let expected = &packages[PACKAGE].manifest_sha256;
    let run =
        |raw: &str| observe(Selection::Root(&spec), expected, raw, Policy::AsRequested).unwrap();

    // The engine runs this request in either mode. Only the modes differ.
    let (explain, _) = run(&request(false));
    let (mut fast, receipt) = run(&request(false).replace("explain", "fast"));
    assert_eq!(amount(&receipt), "200");
    assert_eq!(fast.requested_mode, ExecutionMode::Fast);
    assert_eq!(fast.actual_mode, ExecutionMode::Fast);
    let explain_id = digest(&explain).unwrap();
    let err = check(&explain_id, Some(&fast)).unwrap_err();
    assert_eq!(err.code, "identity_mismatch");
    fast.requested_mode = ExecutionMode::Explain;
    fast.actual_mode = ExecutionMode::Explain;
    assert_eq!(check(&explain_id, Some(&fast)).unwrap(), Status::Match);

    // The engine switches a fast request for a parameter output to explain.
    let rate = request(false).replace(OUTPUT, RATE);
    let (explain, _) = run(&rate);
    // Both ran in explain mode, so only the requested output differs.
    let err = check(&explain_id, Some(&explain)).unwrap_err();
    assert_eq!(err.code, "identity_mismatch");
    let (switched, receipt) = run(&rate.replace("explain", "fast"));
    assert_eq!(switched.requested_mode, ExecutionMode::Fast);
    assert_eq!(switched.actual_mode, ExecutionMode::Explain);
    assert!(receipt.result.metadata.fallback_reason.is_some());
    assert_eq!(switched.path, Path::Base);
    assert!(check(&digest(&explain).unwrap(), Some(&switched)).is_err());
}

#[test]
fn reject_values_hidden_in_positional_records() {
    let (spec, packages) = fixture();
    let expected = &packages[PACKAGE].manifest_sha256;
    let verified = bundle::verify(&packages[PACKAGE], expected).unwrap();
    let valid: Value = serde_json::from_str(&request(true)).unwrap();
    let query = &valid["queries"][0];
    let mut period = query["period"].clone();
    period["assessed"] = json!("2026-01-10");
    let mut input = valid["dataset"]["inputs"][0].clone();
    input["value"]["note"] = json!("hidden");

    // Each list hides a value that the same record with names may not hold.
    for (record, hiding) in [
        (
            "/queries/0",
            json!([
                query["entity_id"],
                query["period"],
                query["outputs"],
                "2026-01-10"
            ]),
        ),
        (
            "/queries/0",
            json!([query["entity_id"], period, query["outputs"]]),
        ),
        (
            "/pins/0",
            json!([valid["pins"][0]["rule"], {"kind":"decimal", "value":"750", "note":"hidden"}]),
        ),
        (
            "/dataset/inputs/0",
            json!([
                input["name"],
                input["entity"],
                input["entity_id"],
                input["interval"],
                input["value"]
            ]),
        ),
    ] {
        let mut changed = valid.clone();
        *changed.pointer_mut(record).unwrap() = hiding;
        let raw = changed.to_string();
        let executed = execution::execute(&verified, &raw).unwrap_err();
        assert_eq!(executed.code, "positional_request_record", "{record}");
        let root = Selection::Root(&spec);
        let observed = observe(root, expected, &raw, Policy::AsRequested).unwrap_err();
        assert_eq!(observed.code, "positional_request_record", "{record}");
    }
}

#[test]
fn reject_substitutions_and_never_retry_a_failed_scenario() {
    let (spec, mut packages) = fixture();
    let expected = packages[PACKAGE].manifest_sha256.clone();
    let named = || Selection::Named {
        packages: &packages,
        name: PACKAGE,
    };
    let (base, _) = observe(named(), &expected, &request(false), Policy::AsRequested).unwrap();
    let expected_id = digest(&base).unwrap();
    let mut altered = base.clone();
    altered.executor_sha256 = "0".repeat(64);
    assert!(check(&expected_id, Some(&altered)).is_err());
    let mut altered = base.clone();
    altered.adapter_source_sha256 = "0".repeat(64);
    assert!(check(&expected_id, Some(&altered)).is_err());
    let changed = request(false).replace("2026-01-31", "2026-02-01");
    let (different_month, _) = observe(named(), &expected, &changed, Policy::AsRequested).unwrap();
    assert!(check(&expected_id, Some(&different_month)).is_err());

    let invalid = request(true).replace("snap_earned_income_subject_to_deduction", "private-pin");
    let err = observe(named(), &expected, &invalid, Policy::AsRequested).unwrap_err();
    assert_eq!(err.code, "execution_failed");
    assert!(!err.to_string().contains("private-pin"));
    // UseBase discards the pin before the engine could reject it.
    let (fallback, _) = observe(named(), &expected, &invalid, Policy::UseBase).unwrap();
    assert_eq!(fallback.path, Path::Fallback);
    assert_eq!(fallback.effective_program_id, base.effective_program_id);
    assert_eq!(
        observe(named(), &expected, &request(false), Policy::UseBase)
            .unwrap_err()
            .code,
        "no_scenario"
    );
    let unknown = Selection::Named {
        packages: &packages,
        name: "co-snap/unknown",
    };
    let err = observe(unknown, &expected, &request(false), Policy::AsRequested).unwrap_err();
    assert_eq!(err.code, "unknown_package");
    let root = Selection::Root(&spec);
    let wrong = "0".repeat(64);
    let err = observe(root, &wrong, &request(false), Policy::AsRequested).unwrap_err();
    assert_eq!(err.code, "bundle_digest_mismatch");

    packages.get_mut(PACKAGE).unwrap().artifact_json.push(' ');
    let same_name = Selection::Named {
        packages: &packages,
        name: PACKAGE,
    };
    let err = observe(same_name, &expected, &request(false), Policy::AsRequested).unwrap_err();
    assert_eq!(err.code, "artifact_digest_mismatch");
}
