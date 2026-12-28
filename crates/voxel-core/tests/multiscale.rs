//! The levels of a multiscale image of the voxel grid: the means of the blocks, their weights
//! and their NaNs, the same with and without the feature `parallel`.

use voxel_core::multiscale::{
    Compartment, ImageSource, ImageWeight, coarse_levels, image_weight, or_levels, range,
};

/// A grid of 70 x 3 x 1 voxels, whose levels are 70 x 3 x 1 and 35 x 2 x 1.
fn levels() -> Vec<[usize; 3]> {
    contracts::level_dims([70, 3, 1])
}

#[test]
fn a_one_chunk_image_has_no_coarse_level() {
    let levels = contracts::level_dims([64, 64, 64]);
    assert_eq!(levels.len(), 1);
    assert!(coarse_levels(&levels, &vec![1.0; 64 * 64 * 64], None, 1).is_empty());
}

#[test]
fn a_coarse_voxel_is_the_weighted_mean_of_its_block() {
    let levels = levels();
    let values: Vec<f32> = (0..210).map(|n| n as f32).collect();
    let plain = coarse_levels(&levels, &values, None, 1);
    assert_eq!(plain.len(), 1);
    // The block at (0, 0): voxels 0, 1, 70, 71.
    assert_eq!(plain[0][0], (0.0 + 1.0 + 70.0 + 71.0) / 4.0);
    // The last row of the grid has one row in its block.
    assert_eq!(plain[0][35], (140.0 + 141.0) / 2.0);
    let weight: Vec<f32> = (0..210)
        .map(|n| if n % 2 == 0 { 3.0 } else { 1.0 })
        .collect();
    let weighted = coarse_levels(&levels, &values, Some(&weight), 1);
    assert_eq!(weighted[0][0], (3.0 * 0.0 + 1.0 + 3.0 * 70.0 + 71.0) / 8.0);
}

#[test]
fn a_block_without_weight_is_nan() {
    let levels = levels();
    let mut values = vec![1.0f32; 210];
    for n in [0, 1, 70, 71] {
        values[n] = f32::NAN;
    }
    let coarse = coarse_levels(&levels, &values, None, 1);
    assert!(coarse[0][0].is_nan());
    assert_eq!(coarse[0][1], 1.0);
    let zero = vec![0.0f32; 210];
    assert!(coarse_levels(&levels, &vec![1.0; 210], Some(&zero), 1)[0][0].is_nan());
}

#[test]
fn the_weight_of_an_image_is_the_product_rounded_once() {
    assert_eq!(image_weight(0.2, 1.0), 0.2f32);
    assert_eq!(image_weight(0.2, 0.75), (0.2f64 * 0.75) as f32);
    assert_eq!(image_weight(1.0, 0.0), 0.0);
}

#[test]
fn the_tags_of_a_block_are_ored_and_the_range_is_the_finite_extent() {
    let mut bits = vec![0u8; 210];
    bits[71] = 0b100;
    bits[1] = 0b001;
    let coarse = or_levels([70, 3, 1], &bits);
    assert_eq!(coarse[0][0], 0b101);
    assert_eq!(coarse[0][1], 0);
    assert_eq!(
        range(&[f32::NAN, 2.0, -1.0, f32::INFINITY]),
        Some([-1.0, 2.0])
    );
    assert_eq!(range(&[f32::NAN]), None);
}

#[test]
fn an_image_is_weighed_by_the_volume_of_its_compartment() {
    use Compartment::*;
    let weight = |source: ImageSource| source.weight().share(0.2, 0.75, 0.05);
    assert_eq!(weight(ImageSource::Field), Some(0.2));
    assert_eq!(weight(ImageSource::Cell(Blood)), Some(0.2));
    assert_eq!(weight(ImageSource::Cell(Cells)), Some(1.0 - 0.2 - 0.05));
    assert_eq!(weight(ImageSource::Cell(Bile)), Some(0.05));
    assert_eq!(weight(ImageSource::Cell(Other)), None);
    assert_eq!(ImageSource::Cell(Other).weight(), ImageWeight::Plain);
}
