use contracts::schema_serve;
use contracts::serve::{
    RunRecord, RunRequest, RunState, RunStateAt, SERVE_FORMAT, ServeInfo, ServeMessage, StoreEntry,
    StoreState,
};
use serde_json::{Value, json};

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
            RunStateAt {
                state: RunState::Starting,
                at: "2026-12-17T10:00:00Z".into(),
            },
            RunStateAt {
                state: RunState::Running,
                at: "2026-12-17T10:00:01Z".into(),
            },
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

/// The validator of the serve-1 schema as it is generated.
fn validator() -> jsonschema::Validator {
    jsonschema::validator_for(&serde_json::to_value(schema_serve()).unwrap()).unwrap()
}

#[test]
fn the_states_of_a_run_are_objects_of_a_state_and_its_time() {
    let value = serde_json::to_value(record()).unwrap();
    assert_eq!(
        value["states"],
        json!([
            {"state": "starting", "at": "2026-12-17T10:00:00Z"},
            {"state": "running", "at": "2026-12-17T10:00:01Z"},
        ])
    );
}

/// The variant of the tag `tag` in the schema `schema`.
fn variant<'a>(schema: &'a Value, tag: &str) -> &'a Value {
    let quoted = format!("\"const\":\"{tag}\"");
    (schema["oneOf"].as_array().unwrap().iter())
        .find(|v| {
            let mut v = (*v).clone();
            if let Some(all) = v.get_mut("allOf") {
                all[0] = Value::Null;
            }
            v.to_string().contains(&quoted)
        })
        .unwrap_or_else(|| panic!("no variant {tag}"))
}

/// Each variant of a struct is the struct's definition and the tag, side by side in `allOf`:
/// a generator of types which drops the siblings of a `$ref` loses neither. The request, which
/// refuses keys it does not name, is whole in its variant, the tag among its properties.
#[test]
fn a_variant_of_a_struct_is_its_definition_and_its_tag() {
    let schema = serde_json::to_value(schema_serve()).unwrap();
    for (tag, def) in [
        ("info", "ServeInfo"),
        ("store", "StoreEntry"),
        ("run", "RunRecord"),
    ] {
        let variant = variant(&schema, tag);
        assert!(variant.get("$ref").is_none(), "{variant}");
        let all = variant["allOf"].as_array().expect("allOf");
        assert_eq!(all[0], json!({"$ref": format!("#/$defs/{def}")}), "{tag}");
        assert_eq!(all[1]["properties"]["type"]["const"], tag);
        assert_eq!(all[1]["required"], json!(["type"]));
    }
    let request = variant(&schema, "run_request");
    assert_eq!(request["title"], "RunRequest");
    assert_eq!(request["additionalProperties"], false);
    assert_eq!(request["required"], json!(["type", "study", "out"]));
    assert_eq!(request["properties"]["voxel_um"]["exclusiveMinimum"], 0);
    let defs = &schema["$defs"];
    assert_eq!(
        defs["ServeInfo"]["properties"]["format"]["const"],
        "serve-1"
    );
}

#[test]
fn the_schema_holds_the_server_to_its_contract() {
    let validator = validator();
    let mut info = serde_json::to_value(&messages()[0]).unwrap();
    assert!(validator.is_valid(&info));
    info["format"] = "serve-2".into();
    assert!(!validator.is_valid(&info), "another format");
    let mut store = serde_json::to_value(&messages()[2]).unwrap();
    store.as_object_mut().unwrap().remove("written");
    assert!(!validator.is_valid(&store), "a store without written");
    let request = |extra: Value| {
        let mut value = json!({"type": "run_request", "study": "s.json", "out": "o"});
        value
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        value
    };
    assert!(validator.is_valid(&request(json!({}))));
    assert!(validator.is_valid(&request(json!({"engine": "voxel", "voxel_um": 10.0}))));
    assert!(
        !validator.is_valid(&request(json!({"voxel_um": 0.0}))),
        "voxel_um 0"
    );
    assert!(
        !validator.is_valid(&request(json!({"voxelUm": 10.0}))),
        "a key misspelt"
    );
    let mut run = serde_json::to_value(&messages()[3]).unwrap();
    run["states"] = json!([["starting", "2026-12-17T10:00:00Z"]]);
    assert!(!validator.is_valid(&run), "a state as a pair");
}

#[test]
fn a_run_request_with_an_unknown_key_is_refused() {
    let bare = json!({"study": "s.json", "out": "o", "voxelUm": 10.0});
    assert!(serde_json::from_value::<RunRequest>(bare).is_err());
    let tagged = json!({"type": "run_request", "study": "s.json", "out": "o", "threds": 2});
    assert!(serde_json::from_value::<ServeMessage>(tagged).is_err());
    let good = json!({"type": "run_request", "study": "s.json", "out": "o", "threads": 2});
    assert!(serde_json::from_value::<ServeMessage>(good).is_ok());
}

/// The descriptions of the schemas the package ships are plain sentences: no links to Rust items,
/// no `None`, no paths of Rust items.
#[test]
fn the_descriptions_of_the_shipped_schemas_are_plain() {
    fn descriptions<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
        match value {
            Value::Object(map) => {
                for (key, value) in map {
                    match (key.as_str(), value) {
                        ("description", Value::String(text)) => out.push(text),
                        _ => descriptions(value, out),
                    }
                }
            }
            Value::Array(items) => items.iter().for_each(|v| descriptions(v, out)),
            _ => {}
        }
    }
    let rust = ["[`", "`None`", "`Some", "Self::", "crate::", "::"];
    for (name, schema) in [
        ("serve-1", serde_json::to_value(schema_serve()).unwrap()),
        ("result-5", contracts::schema_result_voxel()),
        ("image-info", contracts::schema_image_info()),
    ] {
        let mut all = Vec::new();
        descriptions(&schema, &mut all);
        let bad: Vec<&&str> = (all.iter())
            .filter(|d| rust.iter().any(|r| d.contains(r)))
            .collect();
        assert!(bad.is_empty(), "{name}: {bad:#?}");
    }
}
