use contracts::schema_serve;
use contracts::serve::{
    RunRecord, RunRequest, RunState, SERVE_FORMAT, ServeInfo, ServeMessage, StoreEntry, StoreState,
};
use serde_json::Value;

fn entry() -> StoreEntry {
    StoreEntry {
        path: "runs/a/b".into(),
        format: "result/5".into(),
        written: 3,
        times: 10,
        state: StoreState::Running,
        generation: "0123456789ab".into(),
        href: "g/0123456789ab/stores/runs/a/b/result.zarr".into(),
    }
}

fn record() -> RunRecord {
    RunRecord {
        id: "r1".into(),
        study: "study.json".into(),
        out: "runs/a".into(),
        store: Some("runs/a/b".into()),
        state: RunState::Running,
        states: vec![
            (RunState::Starting, "2026-12-17T10:00:00Z".into()),
            (RunState::Running, "2026-12-17T10:00:01Z".into()),
        ],
        exit: None,
        log_tail: vec!["step 1".into()],
    }
}

fn messages() -> Vec<ServeMessage> {
    vec![
        ServeMessage::Info(ServeInfo {
            format: SERVE_FORMAT.into(),
            voxstrata: "1.2.3".into(),
            formats: vec!["result/5".into(), "result/4".into()],
            runs: true,
            max_runs: 2,
        }),
        ServeMessage::Stores {
            stores: vec![entry()],
        },
        ServeMessage::Store(entry()),
        ServeMessage::Run(record()),
        ServeMessage::Runs {
            runs: vec![record()],
        },
        ServeMessage::RunRequest(RunRequest {
            study: "study.json".into(),
            out: "runs/a".into(),
            engine: Some(contracts::serve::RunEngine::Voxel),
            voxel_um: Some(10.0),
            threads: Some(2),
        }),
        ServeMessage::RunRequest(RunRequest {
            study: "study.json".into(),
            out: "runs/b".into(),
            engine: None,
            voxel_um: None,
            threads: None,
        }),
        ServeMessage::Error {
            message: "no such run".into(),
        },
    ]
}

#[test]
fn every_message_round_trips() {
    for message in messages() {
        let text = serde_json::to_string(&message).unwrap();
        let back: ServeMessage = serde_json::from_str(&text).unwrap();
        assert_eq!(back, message);
    }
}

#[test]
fn a_store_names_its_generation_and_href() {
    let value = serde_json::to_value(entry()).unwrap();
    assert_eq!(value["generation"], "0123456789ab");
    assert_eq!(value["href"], "g/0123456789ab/stores/runs/a/b/result.zarr");
    let back: StoreEntry = serde_json::from_value(value).unwrap();
    assert_eq!(back, entry());
}

#[test]
fn messages_carry_their_type() {
    let types: Vec<String> = messages()
        .iter()
        .map(|m| {
            serde_json::to_value(m).unwrap()["type"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(
        types,
        [
            "info",
            "stores",
            "store",
            "run",
            "runs",
            "run_request",
            "run_request",
            "error"
        ]
    );
    assert_eq!(
        serde_json::to_value(entry().state).unwrap(),
        Value::from("running")
    );
    assert_eq!(
        serde_json::to_value(RunState::Stopped).unwrap(),
        Value::from("stopped")
    );
}

/// The committed schema is the generated one, compared as JSON: the order of its keys is that of
/// the build which wrote it (serde_json sorts them unless a crate of the build turns on
/// `preserve_order`, as zarrs does in a build with the voxel engine).
#[test]
fn the_schema_is_written() {
    let written = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/serve-1.schema.json"),
    )
    .unwrap();
    let written: Value = serde_json::from_str(&written).unwrap();
    assert_eq!(
        written,
        serde_json::to_value(schema_serve()).unwrap(),
        "schemas/serve-1.schema.json is stale, run `cargo run -p contracts --example write-schemas`"
    );
}

#[test]
fn the_schema_validates_each_variant() {
    let validator =
        jsonschema::validator_for(&serde_json::to_value(schema_serve()).unwrap()).unwrap();
    for message in messages() {
        let value = serde_json::to_value(&message).unwrap();
        assert!(validator.is_valid(&value), "{value}");
    }
    assert!(!validator.is_valid(&serde_json::json!({"type": "nope"})));
}
