//! The batches of a study's fields, the fields that share a sweep operator (the same phase,
//! advection and coupling), their lanes in the order of their diffusion classes, and the plan of
//! a phase apart from its lanes: a tissue cell's storage per lane, today's bits.

use std::path::Path;

use contracts::{Phase, Study, VoxelOptions};
use voxel::transport::PhasePlan;
use voxel::transport::batch::{
    BatchLimits, BatchSpec, Coupling, Lanes, batch_limits, batches, set_batch_limits,
};

mod common;

use common::fields::{STORAGE_PIN, six_fields};
use common::transport::{on_one_thread, plan_at, set_10_flow_at};

/// The lanes of each batch: the study indices of its fields in lane order.
fn lanes_of(batches: &[BatchSpec]) -> Vec<Vec<usize>> {
    batches.iter().map(|b| b.fields.clone()).collect()
}

#[test]
fn fields_of_one_phase_advection_and_coupling_form_one_batch() {
    let batches = batches(&six_fields(), &[], usize::MAX);
    assert_eq!(batches.len(), 1, "{batches:?}");
    assert_eq!(batches[0].phase, Phase::Blood);
    assert!(batches[0].advection);
    assert_eq!(batches[0].coupling, Coupling::Free);
}

#[test]
fn lanes_are_ordered_by_their_diffusion_class() {
    // f2 joins f0's class (0.15, 300).
    assert_eq!(
        batches(&six_fields(), &[], usize::MAX)[0].fields,
        vec![0, 2, 1, 3, 4, 5]
    );
}

#[test]
fn fields_that_differ_in_advection_fall_in_two_batches() {
    let mut fields = six_fields();
    fields[4].advection = false;
    let batches = batches(&fields, &[], usize::MAX);
    assert_eq!(lanes_of(&batches), vec![vec![0, 2, 1, 3, 5], vec![4]]);
    assert!(batches[0].advection);
    assert!(!batches[1].advection);
}

#[test]
fn linked_fields_form_a_batch_apart_from_free_ones() {
    let batches = batches(&six_fields(), &[1, 3], usize::MAX);
    assert_eq!(lanes_of(&batches), vec![vec![0, 2, 4, 5], vec![1, 3]]);
    assert_eq!(batches[0].coupling, Coupling::Free);
    assert_eq!(batches[1].coupling, Coupling::Cells);
}

#[test]
fn fields_of_the_bile_phase_form_their_own_batch() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/studies/voxels/vessels_10_ged_trees_bile.study.json");
    let study = Study::load(path).unwrap();
    let ids: Vec<&str> = study.fields.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(ids, ["ged", "ged_bile"]);
    for linked in [&[][..], &[0, 1]] {
        let batches = batches(&study.fields, linked, usize::MAX);
        assert_eq!(lanes_of(&batches), vec![vec![0], vec![1]], "{linked:?}");
        assert_eq!(batches[0].phase, Phase::Blood);
        assert_eq!(batches[1].phase, Phase::Bile);
    }
}

#[test]
fn max_lanes_cuts_a_batch_in_order() {
    let batches = batches(&six_fields(), &[], 4);
    assert_eq!(lanes_of(&batches), vec![vec![0, 2, 1, 3], vec![4, 5]]);
}

#[test]
fn the_phase_plan_storage_equals_today_s_bit_for_bit() {
    let (problem, flow, field) = set_10_flow_at("trees", 400.0);
    assert_eq!(field.porosity, contracts::Coefficient::Constant(0.15));
    let phase =
        on_one_thread(|| PhasePlan::new(&problem, &flow, &VoxelOptions::default(), true)).unwrap();
    let storage: Vec<f64> = (0..phase.cells()).map(|c| phase.storage(c, 0.15)).collect();
    assert_eq!(
        common::fnv1a(0xcbf2_9ce4_8422_2325, &storage),
        STORAGE_PIN,
        "the storage of set 10 trees at 400 um"
    );
}

#[test]
fn a_plan_into_a_batch_gives_its_phase_and_its_one_lane() {
    let (problem, flow, field) = set_10_flow_at("trees", 1000.0);
    let options = VoxelOptions::default();
    let plan = plan_at(&problem, &flow, &field, &options, 0.25);
    let storage = plan.storage().to_vec();
    let boundaries = plan.boundaries().to_vec();
    let (phase, lanes) = plan.into_batch();
    assert_eq!(lanes.lanes.len(), 1);
    assert_eq!(
        (lanes.dt, lanes.advection, lanes.phase),
        (0.25, true, Phase::Blood)
    );
    let lane = &lanes.lanes[0];
    assert_eq!(lane.field, field.id);
    assert_eq!(lane.boundaries, boundaries);
    let tags: Vec<&str> = boundaries.iter().map(|b| b.tag.as_str()).collect();
    assert_eq!(phase.boundary_tags(), tags);
    for (c, s) in storage.iter().enumerate() {
        assert_eq!(
            phase.storage(c, lane.porosity).to_bits(),
            s.to_bits(),
            "cell {c}"
        );
    }
    // The lanes of the field alone are those of the batch.
    let alone = Lanes::of(&problem, &[&field], &options, 0.25).unwrap();
    assert_eq!(alone, lanes);
}

#[test]
fn lanes_of_two_advections_or_phases_are_refused_naming_the_fields() {
    let (problem, _, _) = set_10_flow_at("trees", 1000.0);
    let mut fields = six_fields();
    fields[4].advection = false;
    let options = VoxelOptions::default();
    let error = Lanes::of(&problem, &[&fields[0], &fields[4]], &options, 0.25)
        .unwrap_err()
        .to_string();
    assert!(error.contains("'f0'") && error.contains("'f4'"), "{error}");
    let error = Lanes::of(&problem, &[&fields[0]], &options, -1.0)
        .unwrap_err()
        .to_string();
    assert!(error.contains("'f0'"), "{error}");
    let error = Lanes::of(&problem, &[], &options, 0.25)
        .unwrap_err()
        .to_string();
    assert!(error.contains("no field"), "{error}");
    let mut bile = fields[1].clone();
    bile.phase = Phase::Bile;
    let error = Lanes::of(&problem, &[&fields[0], &bile], &options, 0.25)
        .unwrap_err()
        .to_string();
    assert!(error.contains("'f1'"), "{error}");
}

#[test]
fn the_batch_limits_are_restored_when_their_guard_drops() {
    assert_eq!(batch_limits(), BatchLimits::default());
    let limits = BatchLimits {
        tile: Some(3),
        diffusion_tile: Some(2),
    };
    {
        let _guard = set_batch_limits(limits);
        assert_eq!(batch_limits(), limits);
        {
            let _inner = set_batch_limits(BatchLimits {
                tile: Some(1),
                diffusion_tile: None,
            });
            assert_eq!(batch_limits().tile, Some(1));
        }
        assert_eq!(batch_limits(), limits);
    }
    assert_eq!(batch_limits(), BatchLimits::default());
}
