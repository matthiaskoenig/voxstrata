//! `model/1`, the phase catalog and the attributes of `geometry/1`.

use std::path::{Path, PathBuf};

use contracts::model::{Condition, Domain, Rule, Shape, SourceKind, Value};
use contracts::{GeometryAttrs, Model, PHASE_CATALOG, PHASE_CATALOG_VERSION, PhaseKey};
use serde_json::{Value as Json, json};

/// The file the models of these tests claim to come from.
fn origin() -> &'static Path {
    Path::new("/models/tumor.model.json")
}

fn load(value: Json) -> Result<Model, String> {
    Model::from_value(value, origin()).map_err(|e| e.to_string())
}

fn refused(value: Json) -> String {
    load(value).expect_err("the model is refused")
}

/// The model of the spec's section `model/1`, its rules with their options under their name.
fn spec_model() -> Json {
    json!({
      "version": "model/1",
      "id": "cube_quad_1000_tumor",
      "dimension": 3,
      "sources": [
        {"id": "trees", "kind": "vessels", "path": "/data/vessels/Cube_quad_1000",
         "units": {"length": "mm"}},
        {"id": "hull", "kind": "ply", "path": "/data/vessels/Cube_quad_100000/cube_1.5L.ply",
         "units": {"length": "mm"}},
        {"id": "tumor", "kind": "shape",
         "shape": {"ellipsoid": {"centre_um": [57000, 57000, 57000],
                                 "semiaxes_um": [10000, 8000, 6000]}}}
      ],
      "domain": {"inside": "hull"},
      "tissues": [
        {"id": "lumen", "rule": {"lumen": {"source": "trees", "trees": ["A", "P", "V"]}}},
        {"id": "tumor", "rule": {"inside": "tumor"}},
        {"id": "liver", "rule": "rest"}
      ],
      "selections": [
        {"id": "A_root", "rule": {"roots": {"source": "trees", "trees": ["A"]}}},
        {"id": "periportal", "rule": {"all": [
          {"region": "liver"},
          {"near": {"source": "trees", "trees": ["P"], "within_um": 500}}
        ]}}
      ],
      "modules": [
        {"use": "modules/perfusion_trees.module.json", "tissues": ["lumen", "liver", "tumor"]},
        {"use": "modules/gadoxetate_hepatocyte.module.json", "tissues": ["liver"]},
        {"use": "modules/hcc_lenvatinib.module.json", "tissues": ["tumor"],
         "parameters": {"k_kill": {"value": 0.2, "unit": "1/d"}}}
      ],
      "boundaries": [
        {"on": "A_root", "pressure": {"data": "trees.params.pressures.root.A"}},
        {"on": "A_root", "field": "ged", "dirichlet": {"parameter": "ged_inflow"}}
      ],
      "parameters": {"ged_inflow": {"value": 0.5, "unit": "mM"}}
    })
}

/// A small valid model: a box domain, one tissue, one shape source.
fn small_model() -> Json {
    json!({
      "version": "model/1",
      "id": "small",
      "dimension": 3,
      "sources": [
        {"id": "ball", "kind": "shape",
         "shape": {"sphere": {"centre_um": [0, 0, 0], "radius_um": 10}}}
      ],
      "domain": {"bounds_um": [[-20, -20, -20], [20, 20, 20]]},
      "tissues": [{"id": "all", "rule": "rest"}]
    })
}

#[test]
fn the_spec_example_loads() {
    let model = load(spec_model()).unwrap();
    assert_eq!(model.sources.len(), 3);
    assert_eq!(model.tissues.len(), 3);
    assert_eq!(model.selections.len(), 2);
    assert!(matches!(model.domain, Domain::Rule(Rule::Inside(ref s)) if s == "hull"));
    assert!(matches!(model.tissues[2].rule, Rule::Rest));
    assert!(matches!(
        model.sources[2].kind,
        SourceKind::Shape {
            shape: Shape::Ellipsoid { .. }
        }
    ));
    assert!(matches!(
        &model.boundaries[1].condition,
        Condition::Dirichlet { field, value: Value::Parameter { parameter } }
            if field == "ged" && parameter == "ged_inflow"
    ));
    // Paths resolve against the directory of the model file.
    assert_eq!(
        model.modules[0].use_,
        PathBuf::from("/models/modules/perfusion_trees.module.json")
    );
    // What was read writes back to the same JSON, absolute paths aside.
    let again = load(serde_json::to_value(&model).unwrap()).unwrap();
    assert_eq!(again, model);
}

#[test]
fn version_checked() {
    let mut m = spec_model();
    m["version"] = json!("model/2");
    let e = refused(m);
    assert!(e.contains("model/1") && e.contains("model/2"), "{e}");
}

#[test]
fn every_refusal_names_the_model_file() {
    let mut version = spec_model();
    version["version"] = json!("model/2");
    let mut duplicate = spec_model();
    duplicate["sources"][1]["id"] = json!("trees");
    let mut unknown = small_model();
    unknown["sorces"] = json!([]);
    for m in [version, duplicate, unknown] {
        let e = refused(m);
        assert!(e.starts_with("/models/tumor.model.json: "), "{e}");
        assert_eq!(e.matches("tumor.model.json").count(), 1, "{e}");
    }
}

#[test]
fn unknown_key_refused() {
    let mut m = small_model();
    m["sorces"] = json!([]);
    let e = refused(m);
    assert!(e.contains("sorces"), "{e}");
    // In a source, its kind's keys, a shape, a rule's options, a boundary, a quantity.
    let cases = [
        ("/sources/0/colour", json!("red")),
        ("/sources/0/shape/sphere/centre", json!([0, 0, 0])),
        ("/tissues/0/size", json!(1)),
    ];
    for (pointer, extra) in cases {
        let mut m = small_model();
        let (parent, key) = pointer.rsplit_once('/').unwrap();
        m.pointer_mut(parent).unwrap()[key] = extra;
        let e = refused(m);
        assert!(e.contains(key), "{pointer}: {e}");
    }
    let mut m = spec_model();
    m["boundaries"][0]["side"] = json!("left");
    assert!(refused(m).contains("side"));
    let mut m = spec_model();
    m["selections"][1]["rule"]["all"][1]["near"]["within"] = json!(5);
    assert!(refused(m).contains("within"));
    let mut m = spec_model();
    m["parameters"]["ged_inflow"]["units"] = json!("mM");
    assert!(refused(m).contains("units"));
}

#[test]
fn duplicate_ids_refused() {
    let mut m = spec_model();
    m["sources"][1]["id"] = json!("trees");
    let e = refused(m);
    assert!(e.contains("duplicate") && e.contains("'trees'"), "{e}");
    let mut m = spec_model();
    m["selections"][0]["id"] = json!("liver");
    let e = refused(m);
    assert!(e.contains("duplicate") && e.contains("'liver'"), "{e}");
}

#[test]
fn ids_have_the_grammar_of_field_ids() {
    for id in ["", "1a", "a-b", "a.b"] {
        let mut m = small_model();
        m["tissues"][0]["id"] = json!(id);
        let e = refused(m);
        assert!(e.contains("^[A-Za-z][A-Za-z0-9_]*$"), "{id}: {e}");
    }
}

#[test]
fn region_cycle_refused() {
    let mut m = small_model();
    m["tissues"] = json!([
        {"id": "a", "rule": {"region": "b"}},
        {"id": "rest_of_it", "rule": "rest"}
    ]);
    m["selections"] = json!([{"id": "b", "rule": {"not": {"region": "a"}}}]);
    let e = refused(m);
    assert!(e.contains("cycle") && e.contains("a -> b -> a"), "{e}");
    let mut m = small_model();
    m["selections"] = json!([{"id": "s", "rule": {"region": "s"}}]);
    let e = refused(m);
    assert!(e.contains("s -> s"), "{e}");
}

#[test]
fn unknown_region_refused() {
    let mut m = small_model();
    m["selections"] = json!([{"id": "s", "rule": {"region": "nowhere"}}]);
    let e = refused(m);
    assert!(
        e.contains("'nowhere'") && e.contains("selection 's'"),
        "{e}"
    );
}

#[test]
fn rest_only_last_tissue() {
    let mut m = small_model();
    m["selections"] = json!([{"id": "s", "rule": "rest"}]);
    let e = refused(m);
    assert!(e.contains("rest") && e.contains("selection 's'"), "{e}");
    let mut m = small_model();
    m["tissues"] = json!([
        {"id": "first", "rule": "rest"},
        {"id": "ball", "rule": {"inside": "ball"}}
    ]);
    let e = refused(m);
    assert!(e.contains("rest") && e.contains("tissue 'first'"), "{e}");
    let mut m = small_model();
    m["tissues"][0]["rule"] = json!({"not": "rest"});
    let e = refused(m);
    assert!(e.contains("rest") && e.contains("tissue 'all'"), "{e}");
    let mut m = small_model();
    m["domain"] = json!("rest");
    assert!(refused(m).contains("domain"));
}

#[test]
fn source_reference_checked() {
    let mut m = small_model();
    m["tissues"] = json!([{"id": "t", "rule": {"inside": "hull"}}]);
    let e = refused(m);
    assert!(e.contains("'hull'") && e.contains("tissue 't'"), "{e}");
    // A rule of the vessels needs a vessels source.
    let mut m = spec_model();
    m["tissues"][0]["rule"]["lumen"]["source"] = json!("hull");
    let e = refused(m);
    assert!(e.contains("'hull'") && e.contains("vessels"), "{e}");
    // The source of a label and of a data path.
    let mut m = small_model();
    m["selections"] = json!([{"id": "s", "rule": {"label": "mesh.portal"}}]);
    assert!(refused(m).contains("'mesh'"));
    let mut m = spec_model();
    m["boundaries"][0]["pressure"]["data"] = json!("graphs.params.pressures.root.A");
    let e = refused(m);
    assert!(e.contains("'graphs'") && e.contains("boundaries[0]"), "{e}");
    // A boundary on a selection or tissue, a module on tissues, a parameter that exists.
    let mut m = spec_model();
    m["boundaries"][1]["on"] = json!("B_root");
    assert!(refused(m).contains("'B_root'"));
    let mut m = spec_model();
    m["modules"][1]["tissues"] = json!(["A_root"]);
    let e = refused(m);
    assert!(e.contains("'A_root'") && e.contains("modules[1]"), "{e}");
    let mut m = spec_model();
    m["boundaries"][1]["dirichlet"]["parameter"] = json!("ged_outflow");
    assert!(refused(m).contains("'ged_outflow'"));
    // No vessel graphs in a 2D model.
    let mut m = spec_model();
    m["dimension"] = json!(2);
    let e = refused(m);
    assert!(e.contains("'trees'") && e.contains("dimension 2"), "{e}");
}

#[test]
fn boundary_takes_one_condition() {
    let mut m = spec_model();
    m["boundaries"][0]["inflow"] = json!({"value": 1, "unit": "um^3/s"});
    let e = refused(m);
    assert!(e.contains("exactly one"), "{e}");
    let mut m = spec_model();
    m["boundaries"][1]
        .as_object_mut()
        .unwrap()
        .remove("field")
        .unwrap();
    let e = refused(m);
    assert!(e.contains("field"), "{e}");
}

#[test]
fn length_unit_required() {
    let mut m = spec_model();
    m["sources"][1].as_object_mut().unwrap().remove("units");
    let e = refused(m);
    assert!(e.contains("'hull'") && e.contains("units.length"), "{e}");
    let mut m = spec_model();
    m["sources"][0]["units"] = json!({});
    let e = refused(m);
    assert!(e.contains("'trees'") && e.contains("units.length"), "{e}");
}

#[test]
fn px_needs_um_per_px() {
    let raster = |units: Json| {
        let mut m = small_model();
        m["sources"] = json!([{"id": "map", "kind": "raster", "path": "map.zarr",
                               "units": units, "origin_um": [0, 0, 0], "value_unit": "1"}]);
        m
    };
    let e = refused(raster(json!({"length": "px"})));
    assert!(e.contains("'map'") && e.contains("um_per_px"), "{e}");
    for bad in [json!(0), json!(-1.5)] {
        let e = refused(raster(json!({"length": "px", "um_per_px": bad})));
        assert!(e.contains("'map'") && e.contains("um_per_px"), "{e}");
    }
    let e = refused(raster(json!({"length": "um", "um_per_px": 0.5})));
    assert!(e.contains("'map'") && e.contains("px"), "{e}");
    let model = load(raster(json!({"length": "px", "um_per_px": 0.5}))).unwrap();
    assert_eq!(model.sources[0].units.um_per_px, Some(0.5));
    assert_eq!(
        model.sources[0].kind.path(),
        Some(Path::new("/models/map.zarr"))
    );
}

#[test]
fn transforms_take_the_form_of_the_dimension() {
    let with = |transform: Json| {
        let mut m = spec_model();
        m["sources"][1]["transform"] = transform;
        m
    };
    load(with(
        json!({"scale": 1000, "rotate_deg": [0, 0, 90], "translate_um": [1, 2, 3]}),
    ))
    .unwrap();
    load(with(
        json!({"matrix": [[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]}),
    ))
    .unwrap();
    for bad in [
        json!({"rotate_deg": 90}),
        json!({"translate_um": [1, 2]}),
        json!({"scale": 0}),
        json!({"matrix": [[1, 0, 0], [0, 1, 0], [0, 0, 1]]}),
        json!({"matrix": [[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [1, 0, 0, 1]]}),
    ] {
        let e = refused(with(bad.clone()));
        assert!(
            e.contains("'hull'") && e.contains("transform"),
            "{bad}: {e}"
        );
    }
}

#[test]
fn shapes_have_positive_sizes() {
    for shape in [
        json!({"sphere": {"centre_um": [0, 0, 0], "radius_um": 0}}),
        json!({"sphere": {"centre_um": [0, 0], "radius_um": 1}}),
        json!({"box": {"min_um": [0, 0, 0], "max_um": [1, 0, 1]}}),
        json!({"cylinder": {"a_um": [0, 0, 0], "b_um": [0, 0, 0], "radius_um": 1}}),
        json!({"capsule": {"a_um": [0, 0, 0], "b_um": [0, 0, 1], "radius_um": -1}}),
        json!({"ellipsoid": {"centre_um": [0, 0, 0], "semiaxes_um": [1, 0, 1]}}),
    ] {
        let mut m = small_model();
        m["sources"][0]["shape"] = shape.clone();
        let e = refused(m);
        assert!(e.contains("'ball'"), "{shape}: {e}");
    }
}

#[test]
fn phase_catalog_is_the_models_one() {
    assert_eq!(PhaseKey::ALL.len(), 11);
    let catalog: Json = serde_json::from_str(PHASE_CATALOG).unwrap();
    assert_eq!(catalog["catalog_version"], json!(PHASE_CATALOG_VERSION));
    let phases = catalog["phases"].as_object().unwrap();
    assert_eq!(phases.len(), PhaseKey::ALL.len());
    for key in phases.keys() {
        let phase: PhaseKey = serde_json::from_value(json!(key)).unwrap();
        assert_eq!(phase.as_str(), key);
        assert!(PhaseKey::ALL.contains(&phase));
    }
}

#[test]
fn geometry_attrs_check_their_format() {
    let attrs = json!({
      "format": "geometry/1",
      "dimension": 3,
      "frame": {"length": "um"},
      "bounds_um": [[0.0, 0.0, 0.0], [1.0, 1.0, 1.0]],
      "sources": [{"id": "trees", "kind": "vessels", "length_unit": "mm",
                   "files": [{"path": "graphs/A.arrow", "bytes": 10, "sha256": "ab"}],
                   "columns": "scaled"}],
      "provenance": {"voxstrata": "0.1.0", "commit": "abc", "dirty": false}
    });
    let read = GeometryAttrs::from_value(attrs.clone()).unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), attrs);
    assert_eq!(read.provenance.dirty, Some(false));
    assert_eq!(
        read.sources[0].columns,
        Some(contracts::model::Columns::Scaled)
    );
    let mut other = attrs.clone();
    other["sources"][0]["columns"] = json!("mixed");
    let e = GeometryAttrs::from_value(other).unwrap_err().to_string();
    assert!(e.contains("mixed"), "{e}");
    let mut other = attrs.clone();
    other["format"] = json!("geometry/2");
    let e = GeometryAttrs::from_value(other).unwrap_err().to_string();
    assert!(e.contains("geometry/1") && e.contains("geometry/2"), "{e}");
    let mut other = attrs;
    other["frame"]["length"] = json!("mm");
    let e = GeometryAttrs::from_value(other).unwrap_err().to_string();
    assert!(e.contains("frame.length"), "{e}");
}

#[test]
fn schemas_are_current() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    for (name, schema) in [
        ("model-1.schema.json", contracts::schema_model()),
        ("geometry-1.schema.json", contracts::schema_geometry()),
    ] {
        let text = std::fs::read_to_string(dir.join(name)).unwrap_or_default();
        let on_disk: Json = serde_json::from_str(&text).unwrap_or_default();
        assert_eq!(
            on_disk, schema,
            "schemas/{name} is stale, run `cargo run -p contracts --example write-schemas`"
        );
    }
}

#[test]
fn the_spec_example_is_valid_under_the_schema() {
    let schema = jsonschema::validator_for(&contracts::schema_model()).unwrap();
    let model = spec_model();
    let errors: Vec<String> = schema.iter_errors(&model).map(|e| e.to_string()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let mut m = spec_model();
    m["boundaries"][0]["flux"] = json!({"value": 1, "unit": "mM*um/s"});
    assert!(!schema.is_valid(&m));
    let mut m = spec_model();
    m["sources"][0]["colour"] = json!("red");
    assert!(!schema.is_valid(&m));
}

#[test]
fn geometry_attrs_carry_params() {
    let attrs = json!({
      "format": "geometry/1",
      "dimension": 2,
      "frame": {"length": "um"},
      "bounds_um": [[0.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
      "sources": [],
      "params": {"lobule": {"source": "lobule", "values": {"radius": {"value": 500.0, "unit": "um"}}}},
      "provenance": {"voxstrata": "0.1.0", "commit": ""}
    });
    let read = GeometryAttrs::from_value(attrs.clone()).unwrap();
    assert_eq!(read.params["lobule"].values["radius"].value, 500.0);
    assert_eq!(serde_json::to_value(&read).unwrap(), attrs);
}

/// A 2D model of one slide-frame raster source.
fn slide_model() -> Json {
    json!({
      "version": "model/1",
      "id": "slide_small",
      "dimension": 2,
      "slide": {"name": "mouse_apap_281mg_m1_he", "um_per_px": 0.2210677572676025},
      "sources": [
        {"id": "map", "kind": "raster", "path": "map.zarr",
         "units": {"length": "px", "um_per_px": 0.2210677572676025},
         "origin_um": [0, 0], "value_unit": "1"}
      ],
      "domain": {"bounds_um": [[0, 0], [100, 100]]},
      "tissues": [{"id": "all", "rule": "rest"}]
    })
}

#[test]
fn slide_frame_in_a_2d_model() {
    let model = load(slide_model()).unwrap();
    assert_eq!(model.slide.unwrap().um_per_px, 0.2210677572676025);
}

#[test]
fn slide_refused_in_3d() {
    let mut m = small_model();
    m["slide"] = json!({"name": "mouse_apap_281mg_m1_he", "um_per_px": 0.22});
    let e = refused(m);
    assert!(e.contains("slide") && e.contains("dimension 3"), "{e}");
}

#[test]
fn slide_checked() {
    let mut m = slide_model();
    m["slide"]["um_per_px"] = json!(0);
    let e = refused(m);
    assert!(e.contains("slide") && e.contains("um_per_px"), "{e}");
    let mut m = slide_model();
    m["slide"]["name"] = json!("");
    let e = refused(m);
    assert!(e.contains("slide") && e.contains("name"), "{e}");
}

#[test]
fn raster_needs_value_unit() {
    let mut m = slide_model();
    m["sources"][0]
        .as_object_mut()
        .unwrap()
        .remove("value_unit");
    let e = refused(m);
    assert!(e.contains("value_unit"), "{e}");
    let mut m = slide_model();
    m["sources"][0]["value_unit"] = json!("");
    let e = refused(m);
    assert!(e.contains("'map'") && e.contains("value_unit"), "{e}");
}

#[test]
fn polygons_need_2d() {
    let mut m = small_model();
    m["sources"] = json!([{"id": "tags", "kind": "polygons", "path": "tags.polygons",
                           "units": {"length": "um"}}]);
    let e = refused(m);
    assert!(e.contains("'tags'") && e.contains("dimension 3"), "{e}");
}

#[test]
fn geometry_attrs_carry_slide() {
    let attrs = json!({
      "format": "geometry/1",
      "dimension": 2,
      "frame": {"length": "um",
                "slide": {"name": "mouse_apap_281mg_m1_he", "um_per_px": 0.2210677572676025}},
      "bounds_um": [[0.0, 0.0, 0.0], [500.0, 500.0, 0.0]],
      "sources": [],
      "provenance": {"voxstrata": "0.1.0", "commit": "abc"}
    });
    let read = GeometryAttrs::from_value(attrs.clone()).unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), attrs);
    let slide = read.frame.slide.unwrap();
    assert_eq!(slide.name, "mouse_apap_281mg_m1_he");
    assert_eq!(slide.um_per_px, 0.2210677572676025);
    // the slide of a store is checked on load as a model's is
    let mut other = attrs;
    other["frame"]["slide"]["um_per_px"] = json!(0);
    let e = GeometryAttrs::from_value(other).unwrap_err().to_string();
    assert!(e.contains("slide") && e.contains("um_per_px"), "{e}");
}
