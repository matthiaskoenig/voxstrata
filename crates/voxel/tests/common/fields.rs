//! The fields of the batched transport's tests and the bits of today's one-field transport,
//! pinned per field: [`six_fields`], the hash of a transport's results ([`pin_hash`]) and the
//! table of the pins ([`PINS`]) `batch_pins.rs` captured on main before the batched transport
//! (`capture_today_s_pins`), which every later task proves itself bit-identical against.

use contracts::{FieldSpec, Inflow, VoxelOptions};
use voxel::transport::BoundaryTotals;
use voxel::transport::batch::batches;

/// The diffusion coefficients of [`six_fields`] in um^2/s.
pub const DIFFUSION: [f64; 6] = [300.0, 700.0, 300.0, 700.0, 0.0, 300.0];

/// The porosities of [`six_fields`].
pub const POROSITY: [f64; 6] = [0.15, 0.15, 0.15, 0.1, 0.15, 0.1];

/// The initial concentrations of [`six_fields`] in mM.
pub const INITIAL: [f64; 6] = [0.0, 0.0, 0.1, 0.0, 0.0, 0.0];

/// Six fields `f0` to `f5` of the blood phase, advected, with the diffusion, porosity and initial
/// concentration of [`DIFFUSION`], [`POROSITY`] and [`INITIAL`]; their inflows come from
/// [`six_inflow`] (a field of its own boundaries has none).
pub fn six_fields() -> Vec<FieldSpec> {
    (0..6)
        .map(|k| {
            let text = format!(
                r#"{{"id": "f{k}", "phase": "blood", "diffusion": {}, "porosity": {},
                    "advection": true, "initial": {}}}"#,
                DIFFUSION[k], POROSITY[k], INITIAL[k]
            );
            serde_json::from_str(&text).unwrap()
        })
        .collect()
}

/// [`six_fields`] with every diffusion 0: the fields of the device tests that do not diffuse.
pub fn six_fields_still() -> Vec<FieldSpec> {
    let mut fields = six_fields();
    for field in &mut fields {
        field.diffusion = contracts::Coefficient::Constant(0.0);
    }
    fields
}

/// The inflow of field `f<k>`: a bolus of 1 mM for 20 s delayed by `2 k` s. Without delay it is
/// as the bolus of the reference cases (1 mM from time 0 to 20 s, falling to 0 over the next
/// second); a delayed bolus is 0 until the delay and rises to 1 mM over the second after it, to
/// fall at 20 s after the delay, again over a second.
pub fn bolus(k: usize) -> Vec<[f64; 2]> {
    let delay = 2.0 * k as f64;
    match k {
        0 => vec![[0.0, 1.0], [20.0, 1.0], [21.0, 0.0]],
        _ => vec![
            [0.0, 0.0],
            [delay, 0.0],
            [delay + 1.0, 1.0],
            [delay + 20.0, 1.0],
            [delay + 21.0, 0.0],
        ],
    }
}

/// The inflow table of every field `f<k>` of `fields` (ids `f0` to `f5`) at each of `tags` (the
/// inflow tags of a mode: `A_root` and `P_root`, or `A_terminal` and `P_terminal`).
pub fn six_inflow(fields: &[FieldSpec], tags: [&str; 2]) -> Vec<Inflow> {
    (fields.iter())
        .flat_map(|field| {
            let k: usize = field.id[1..].parse().unwrap();
            tags.map(|tag| Inflow {
                tag: tag.into(),
                field: field.id.clone(),
                points: bolus(k),
            })
        })
        .collect()
}

/// The inflow tags of `mode`: `A_root` and `P_root` with the trees, `A_terminal` and
/// `P_terminal` with the beads.
pub fn tags(mode: &str) -> [&'static str; 2] {
    match mode {
        "trees" => ["A_root", "P_root"],
        _ => ["A_terminal", "P_terminal"],
    }
}

/// The fields of `ids` among `fields` in the order of their batch's lanes ([`batches`]): one
/// batch, its lanes by their diffusion class.
pub fn batch_order<'a>(fields: &'a [FieldSpec], ids: &[&str]) -> Vec<&'a FieldSpec> {
    let chosen: Vec<&FieldSpec> = (ids.iter())
        .map(|id| fields.iter().find(|f| f.id == *id).unwrap())
        .collect();
    let owned: Vec<FieldSpec> = chosen.iter().map(|&f| f.clone()).collect();
    let batches = batches(&owned, &[], usize::MAX);
    assert_eq!(batches.len(), 1, "{ids:?} form one batch");
    batches[0].fields.iter().map(|&i| chosen[i]).collect()
}

/// The options with [`six_inflow`] of `fields` at `tags`.
pub fn six_options(fields: &[FieldSpec], tags: [&str; 2]) -> VoxelOptions {
    VoxelOptions {
        inflow: six_inflow(fields, tags),
        ..VoxelOptions::default()
    }
}

/// The FNV-1a hash of `bytes` from the hash `hash`.
fn fnv_bytes(hash: u64, bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes.into_iter().fold(hash, |h, byte| {
        (h ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// The hash of a transport's results: FNV-1a over the bits of `state` (each value's eight bytes
/// from the lowest), the `fixed` amounts of single precision on a device (`None` in double and on
/// the CPU), then the bits of the totals' inflows, outflows and continuity. Independent of the
/// `Transport` API, so that every transport of the batched engine calls it with its lane's
/// results.
pub fn pin_hash(state: &[f64], fixed: Option<&[i64]>, totals: &BoundaryTotals) -> u64 {
    let mut hash = super::fnv1a(0xcbf2_9ce4_8422_2325, state);
    for amount in fixed.unwrap_or_default() {
        hash = fnv_bytes(hash, amount.to_le_bytes());
    }
    let totals = (totals.inflow.iter())
        .chain(&totals.outflow)
        .chain([&totals.continuity])
        .copied()
        .collect::<Vec<f64>>();
    super::fnv1a(hash, &totals)
}

/// The hash of an image's level `values`, each widened to double: the pin of a field of a run
/// at its last output.
pub fn level_hash(values: &[f32]) -> u64 {
    let wide: Vec<f64> = values.iter().map(|&v| f64::from(v)).collect();
    super::fnv1a(0xcbf2_9ce4_8422_2325, &wide)
}

/// The hash of every cell's storage bits of set 10 trees at 400 um, porosity 0.15, captured on
/// main before the batched transport (`capture_today_s_pins`).
pub const STORAGE_PIN: u64 = 0x14226a28be49f7da;

/// The pins: the case, the field's id, the steps (0 for a run, whose field is read at its last
/// output) and the hash, captured on main before the batched transport.
#[rustfmt::skip]
pub const PINS: &[(&str, &str, u32, u64)] = &[
    ("cpu-trees-1000", "ged", 3, 0xcb2d6a160fdc6044),
    ("cpu-trees-1000", "ged", 20, 0xc8ff9761e76171fc),
    ("cpu-trees-1000", "ged", 80, 0xcab56707481e190a),
    ("cpu-beads-1000", "ged", 3, 0xd5af0cfdea51c8e3),
    ("cpu-beads-1000", "ged", 20, 0x7e2c2da55e9a91b9),
    ("cpu-beads-1000", "ged", 80, 0x2353b41bd6436a4d),
    ("cpu-trees-400", "ged", 3, 0xf45607ca9912bc98),
    ("cpu-trees-400", "ged", 20, 0xcc11c60cd17de818),
    ("cpu-trees-400", "ged", 80, 0xe86b1643c0be4b9f),
    ("cpu-beads-400", "ged", 3, 0x08f6f8adae613894),
    ("cpu-beads-400", "ged", 20, 0x091cadc1471195e2),
    ("cpu-beads-400", "ged", 80, 0x7b2c786c1f489dae),
    ("cpu-six-trees-400", "f0", 3, 0x6f0399cc1682cc50),
    ("cpu-six-trees-400", "f0", 20, 0x02f91190ebf10d56),
    ("cpu-six-trees-400", "f0", 80, 0x21e09c539b58bdbc),
    ("cpu-six-trees-400", "f1", 3, 0x8d81aebe56b54dc5),
    ("cpu-six-trees-400", "f1", 20, 0x7f7939342915d0f0),
    ("cpu-six-trees-400", "f1", 80, 0xeecc6ad68f4c16ce),
    ("cpu-six-trees-400", "f2", 3, 0xcc7566467d3df457),
    ("cpu-six-trees-400", "f2", 20, 0x0301a075a6371250),
    ("cpu-six-trees-400", "f2", 80, 0x51ecdcce8c87e3c6),
    ("cpu-six-trees-400", "f3", 3, 0x8d81aebe56b54dc5),
    ("cpu-six-trees-400", "f3", 20, 0x8d81aebe56b54dc5),
    ("cpu-six-trees-400", "f3", 80, 0xefd1f2463760c4ae),
    ("cpu-six-trees-400", "f4", 3, 0x8d81aebe56b54dc5),
    ("cpu-six-trees-400", "f4", 20, 0x8d81aebe56b54dc5),
    ("cpu-six-trees-400", "f4", 80, 0x99a3d4cd8854e9e9),
    ("cpu-six-trees-400", "f5", 3, 0x8d81aebe56b54dc5),
    ("cpu-six-trees-400", "f5", 20, 0x8d81aebe56b54dc5),
    ("cpu-six-trees-400", "f5", 80, 0x120389fd20cad897),
    ("cpu-six-beads-400", "f0", 3, 0x7b70466bf236c2e2),
    ("cpu-six-beads-400", "f0", 20, 0x178d42599df95862),
    ("cpu-six-beads-400", "f0", 80, 0xe7ab0c196b43ab86),
    ("cpu-six-beads-400", "f1", 3, 0x69aad4229b6ff325),
    ("cpu-six-beads-400", "f1", 20, 0xe124ffb9da1f0284),
    ("cpu-six-beads-400", "f1", 80, 0x6898582a8c172f03),
    ("cpu-six-beads-400", "f2", 3, 0xa8e9e043618036dd),
    ("cpu-six-beads-400", "f2", 20, 0xf0769f62a9aa91a0),
    ("cpu-six-beads-400", "f2", 80, 0x7802ce0e2e5ec60b),
    ("cpu-six-beads-400", "f3", 3, 0x69aad4229b6ff325),
    ("cpu-six-beads-400", "f3", 20, 0x69aad4229b6ff325),
    ("cpu-six-beads-400", "f3", 80, 0xfb738ebc2b122f3e),
    ("cpu-six-beads-400", "f4", 3, 0x69aad4229b6ff325),
    ("cpu-six-beads-400", "f4", 20, 0x69aad4229b6ff325),
    ("cpu-six-beads-400", "f4", 80, 0x77483ccb20c4a765),
    ("cpu-six-beads-400", "f5", 3, 0x69aad4229b6ff325),
    ("cpu-six-beads-400", "f5", 20, 0x69aad4229b6ff325),
    ("cpu-six-beads-400", "f5", 80, 0xd82b302ecc44c4b2),
    ("cpu-still-beads-400", "f0", 3, 0xba32533d20b7b3af),
    ("cpu-still-beads-400", "f0", 20, 0x2ea3563767d2a5c3),
    ("cpu-still-beads-400", "f0", 80, 0x601454ce9e098feb),
    ("cpu-still-beads-400", "f1", 3, 0x69aad4229b6ff325),
    ("cpu-still-beads-400", "f1", 20, 0xb9b06f3b99cf8eb3),
    ("cpu-still-beads-400", "f1", 80, 0x6aeb05b87f4eaf64),
    ("cpu-still-beads-400", "f2", 3, 0x1691164159d83e92),
    ("cpu-still-beads-400", "f2", 20, 0xeff89d29d338195b),
    ("cpu-still-beads-400", "f2", 80, 0x36c0c17d51a06fc1),
    ("cpu-still-beads-400", "f3", 3, 0x69aad4229b6ff325),
    ("cpu-still-beads-400", "f3", 20, 0x69aad4229b6ff325),
    ("cpu-still-beads-400", "f3", 80, 0x67fc8753194caa21),
    ("cpu-still-beads-400", "f4", 3, 0x69aad4229b6ff325),
    ("cpu-still-beads-400", "f4", 20, 0x69aad4229b6ff325),
    ("cpu-still-beads-400", "f4", 80, 0x77483ccb20c4a765),
    ("cpu-still-beads-400", "f5", 3, 0x69aad4229b6ff325),
    ("cpu-still-beads-400", "f5", 20, 0x69aad4229b6ff325),
    ("cpu-still-beads-400", "f5", 80, 0x3cf7c6092f4d196b),
    ("cpu-still-trees-400", "f0", 3, 0xd0425053b0ac1268),
    ("cpu-still-trees-400", "f0", 20, 0x20ba67f8cd820965),
    ("cpu-still-trees-400", "f0", 80, 0xaa296f4d981fade0),
    ("cpu-still-trees-400", "f1", 3, 0x8d81aebe56b54dc5),
    ("cpu-still-trees-400", "f1", 20, 0x802027f5734e2303),
    ("cpu-still-trees-400", "f1", 80, 0x55e8773ed3b02c1b),
    ("cpu-still-trees-400", "f2", 3, 0x6ea9481c7095ef5f),
    ("cpu-still-trees-400", "f2", 20, 0xf63a66ccd308332d),
    ("cpu-still-trees-400", "f2", 80, 0x5ab769e25028755b),
    ("cpu-still-trees-400", "f3", 3, 0x8d81aebe56b54dc5),
    ("cpu-still-trees-400", "f3", 20, 0x8d81aebe56b54dc5),
    ("cpu-still-trees-400", "f3", 80, 0x6be20f2e64927284),
    ("cpu-still-trees-400", "f4", 3, 0x8d81aebe56b54dc5),
    ("cpu-still-trees-400", "f4", 20, 0x8d81aebe56b54dc5),
    ("cpu-still-trees-400", "f4", 80, 0x99a3d4cd8854e9e9),
    ("cpu-still-trees-400", "f5", 3, 0x8d81aebe56b54dc5),
    ("cpu-still-trees-400", "f5", 20, 0x8d81aebe56b54dc5),
    ("cpu-still-trees-400", "f5", 80, 0x1b57dd9343152a4b),
    ("cpu-still-chain-400", "f0", 3, 0xb393bb1cdc7e60db),
    ("cpu-still-chain-400", "f0", 20, 0xaf71b9f9dcbb8b49),
    ("cpu-still-chain-400", "f0", 80, 0xcbefe80700459d50),
    ("cpu-still-chain-400", "f1", 3, 0x8d81aebe56b54dc5),
    ("cpu-still-chain-400", "f1", 20, 0x5d6c8def89c27f97),
    ("cpu-still-chain-400", "f1", 80, 0x02ff217a36bcf506),
    ("cpu-still-chain-400", "f2", 3, 0xa676dd33b3f092d1),
    ("cpu-still-chain-400", "f2", 20, 0x71a7d5b619ff2728),
    ("cpu-still-chain-400", "f2", 80, 0x4ddeee6aac817202),
    ("cpu-still-chain-400", "f3", 3, 0x8d81aebe56b54dc5),
    ("cpu-still-chain-400", "f3", 20, 0x8d81aebe56b54dc5),
    ("cpu-still-chain-400", "f3", 80, 0x76b2f4974c06b60f),
    ("cpu-still-chain-400", "f4", 3, 0x8d81aebe56b54dc5),
    ("cpu-still-chain-400", "f4", 20, 0x8d81aebe56b54dc5),
    ("cpu-still-chain-400", "f4", 80, 0x19d1eaaaba47ec61),
    ("cpu-still-chain-400", "f5", 3, 0x8d81aebe56b54dc5),
    ("cpu-still-chain-400", "f5", 20, 0x8d81aebe56b54dc5),
    ("cpu-still-chain-400", "f5", 80, 0xf9dce6f02d5bc12d),
    ("run-cpu-ged-cells-1000", "ged", 0, 0xdef3d9c985eae8a0),
    ("run-cpu-ged-bile-1000", "ged", 0, 0xbcf1b587e923900f),
    ("run-cpu-ged-bile-1000", "ged_bile", 0, 0xda5bbb98c6601874),
    ("run-cpu-spt-lobule", "S", 0, 0x24f7d2fd2eae2861),
    ("run-cpu-spt-lobule", "P", 0, 0xe9f09df646bb4a33),
    ("run-cpu-linked-six-1000", "ged", 0, 0xdef3d9c985eae8a0),
    ("run-cpu-linked-six-1000", "f1", 0, 0xc684ca72b36d178c),
    ("run-cpu-linked-six-1000", "f2", 0, 0x364f7e7f333282e1),
    ("run-cpu-linked-six-1000", "f3", 0, 0xec620f064d27f679),
    ("run-cpu-linked-six-1000", "f4", 0, 0x2a8900283451a674),
    ("run-cpu-linked-six-1000", "f5", 0, 0xc437cd90a06503d5),
    ("gpu-double-trees-1000", "ged", 3, 0xcb2d6a160fdc6044),
    ("gpu-double-trees-1000", "ged", 20, 0xc8ff9761e76171fc),
    ("gpu-double-trees-1000", "ged", 80, 0xcab56707481e190a),
    ("gpu-double-beads-1000", "ged", 3, 0xd5af0cfdea51c8e3),
    ("gpu-double-beads-1000", "ged", 20, 0x7e2c2da55e9a91b9),
    ("gpu-double-beads-1000", "ged", 80, 0x2353b41bd6436a4d),
    ("gpu-double-trees-400", "ged", 3, 0xf45607ca9912bc98),
    ("gpu-double-trees-400", "ged", 20, 0xcc11c60cd17de818),
    ("gpu-double-trees-400", "ged", 80, 0xe86b1643c0be4b9f),
    ("gpu-double-beads-400", "ged", 3, 0x08f6f8adae613894),
    ("gpu-double-beads-400", "ged", 20, 0x091cadc1471195e2),
    ("gpu-double-beads-400", "ged", 80, 0x7b2c786c1f489dae),
    ("gpu-double-six-trees-400", "f0", 3, 0x6f0399cc1682cc50),
    ("gpu-double-six-trees-400", "f0", 20, 0x02f91190ebf10d56),
    ("gpu-double-six-trees-400", "f0", 80, 0x21e09c539b58bdbc),
    ("gpu-double-six-trees-400", "f1", 3, 0x8d81aebe56b54dc5),
    ("gpu-double-six-trees-400", "f1", 20, 0x7f7939342915d0f0),
    ("gpu-double-six-trees-400", "f1", 80, 0xeecc6ad68f4c16ce),
    ("gpu-double-six-trees-400", "f2", 3, 0xcc7566467d3df457),
    ("gpu-double-six-trees-400", "f2", 20, 0x0301a075a6371250),
    ("gpu-double-six-trees-400", "f2", 80, 0x51ecdcce8c87e3c6),
    ("gpu-double-six-trees-400", "f3", 3, 0x8d81aebe56b54dc5),
    ("gpu-double-six-trees-400", "f3", 20, 0x8d81aebe56b54dc5),
    ("gpu-double-six-trees-400", "f3", 80, 0xefd1f2463760c4ae),
    ("gpu-double-six-trees-400", "f4", 3, 0x8d81aebe56b54dc5),
    ("gpu-double-six-trees-400", "f4", 20, 0x8d81aebe56b54dc5),
    ("gpu-double-six-trees-400", "f4", 80, 0x99a3d4cd8854e9e9),
    ("gpu-double-six-trees-400", "f5", 3, 0x8d81aebe56b54dc5),
    ("gpu-double-six-trees-400", "f5", 20, 0x8d81aebe56b54dc5),
    ("gpu-double-six-trees-400", "f5", 80, 0x120389fd20cad897),
    ("gpu-double-six-beads-400", "f0", 3, 0x7b70466bf236c2e2),
    ("gpu-double-six-beads-400", "f0", 20, 0x178d42599df95862),
    ("gpu-double-six-beads-400", "f0", 80, 0xe7ab0c196b43ab86),
    ("gpu-double-six-beads-400", "f1", 3, 0x69aad4229b6ff325),
    ("gpu-double-six-beads-400", "f1", 20, 0xe124ffb9da1f0284),
    ("gpu-double-six-beads-400", "f1", 80, 0x6898582a8c172f03),
    ("gpu-double-six-beads-400", "f2", 3, 0xa8e9e043618036dd),
    ("gpu-double-six-beads-400", "f2", 20, 0xf0769f62a9aa91a0),
    ("gpu-double-six-beads-400", "f2", 80, 0x7802ce0e2e5ec60b),
    ("gpu-double-six-beads-400", "f3", 3, 0x69aad4229b6ff325),
    ("gpu-double-six-beads-400", "f3", 20, 0x69aad4229b6ff325),
    ("gpu-double-six-beads-400", "f3", 80, 0xfb738ebc2b122f3e),
    ("gpu-double-six-beads-400", "f4", 3, 0x69aad4229b6ff325),
    ("gpu-double-six-beads-400", "f4", 20, 0x69aad4229b6ff325),
    ("gpu-double-six-beads-400", "f4", 80, 0x77483ccb20c4a765),
    ("gpu-double-six-beads-400", "f5", 3, 0x69aad4229b6ff325),
    ("gpu-double-six-beads-400", "f5", 20, 0x69aad4229b6ff325),
    ("gpu-double-six-beads-400", "f5", 80, 0xd82b302ecc44c4b2),
    ("gpu-double-still-beads-400", "f0", 3, 0xba32533d20b7b3af),
    ("gpu-double-still-beads-400", "f0", 20, 0x2ea3563767d2a5c3),
    ("gpu-double-still-beads-400", "f0", 80, 0x601454ce9e098feb),
    ("gpu-double-still-beads-400", "f1", 3, 0x69aad4229b6ff325),
    ("gpu-double-still-beads-400", "f1", 20, 0xb9b06f3b99cf8eb3),
    ("gpu-double-still-beads-400", "f1", 80, 0x6aeb05b87f4eaf64),
    ("gpu-double-still-beads-400", "f2", 3, 0x1691164159d83e92),
    ("gpu-double-still-beads-400", "f2", 20, 0xeff89d29d338195b),
    ("gpu-double-still-beads-400", "f2", 80, 0x36c0c17d51a06fc1),
    ("gpu-double-still-beads-400", "f3", 3, 0x69aad4229b6ff325),
    ("gpu-double-still-beads-400", "f3", 20, 0x69aad4229b6ff325),
    ("gpu-double-still-beads-400", "f3", 80, 0x67fc8753194caa21),
    ("gpu-double-still-beads-400", "f4", 3, 0x69aad4229b6ff325),
    ("gpu-double-still-beads-400", "f4", 20, 0x69aad4229b6ff325),
    ("gpu-double-still-beads-400", "f4", 80, 0x77483ccb20c4a765),
    ("gpu-double-still-beads-400", "f5", 3, 0x69aad4229b6ff325),
    ("gpu-double-still-beads-400", "f5", 20, 0x69aad4229b6ff325),
    ("gpu-double-still-beads-400", "f5", 80, 0x3cf7c6092f4d196b),
    ("gpu-double-still-trees-400", "f0", 3, 0xd0425053b0ac1268),
    ("gpu-double-still-trees-400", "f0", 20, 0x20ba67f8cd820965),
    ("gpu-double-still-trees-400", "f0", 80, 0xaa296f4d981fade0),
    ("gpu-double-still-trees-400", "f1", 3, 0x8d81aebe56b54dc5),
    ("gpu-double-still-trees-400", "f1", 20, 0x802027f5734e2303),
    ("gpu-double-still-trees-400", "f1", 80, 0x55e8773ed3b02c1b),
    ("gpu-double-still-trees-400", "f2", 3, 0x6ea9481c7095ef5f),
    ("gpu-double-still-trees-400", "f2", 20, 0xf63a66ccd308332d),
    ("gpu-double-still-trees-400", "f2", 80, 0x5ab769e25028755b),
    ("gpu-double-still-trees-400", "f3", 3, 0x8d81aebe56b54dc5),
    ("gpu-double-still-trees-400", "f3", 20, 0x8d81aebe56b54dc5),
    ("gpu-double-still-trees-400", "f3", 80, 0x6be20f2e64927284),
    ("gpu-double-still-trees-400", "f4", 3, 0x8d81aebe56b54dc5),
    ("gpu-double-still-trees-400", "f4", 20, 0x8d81aebe56b54dc5),
    ("gpu-double-still-trees-400", "f4", 80, 0x99a3d4cd8854e9e9),
    ("gpu-double-still-trees-400", "f5", 3, 0x8d81aebe56b54dc5),
    ("gpu-double-still-trees-400", "f5", 20, 0x8d81aebe56b54dc5),
    ("gpu-double-still-trees-400", "f5", 80, 0x1b57dd9343152a4b),
    ("gpu-double-still-chain-400", "f0", 3, 0xb393bb1cdc7e60db),
    ("gpu-double-still-chain-400", "f0", 20, 0xaf71b9f9dcbb8b49),
    ("gpu-double-still-chain-400", "f0", 80, 0xcbefe80700459d50),
    ("gpu-double-still-chain-400", "f1", 3, 0x8d81aebe56b54dc5),
    ("gpu-double-still-chain-400", "f1", 20, 0x5d6c8def89c27f97),
    ("gpu-double-still-chain-400", "f1", 80, 0x02ff217a36bcf506),
    ("gpu-double-still-chain-400", "f2", 3, 0xa676dd33b3f092d1),
    ("gpu-double-still-chain-400", "f2", 20, 0x71a7d5b619ff2728),
    ("gpu-double-still-chain-400", "f2", 80, 0x4ddeee6aac817202),
    ("gpu-double-still-chain-400", "f3", 3, 0x8d81aebe56b54dc5),
    ("gpu-double-still-chain-400", "f3", 20, 0x8d81aebe56b54dc5),
    ("gpu-double-still-chain-400", "f3", 80, 0x76b2f4974c06b60f),
    ("gpu-double-still-chain-400", "f4", 3, 0x8d81aebe56b54dc5),
    ("gpu-double-still-chain-400", "f4", 20, 0x8d81aebe56b54dc5),
    ("gpu-double-still-chain-400", "f4", 80, 0x19d1eaaaba47ec61),
    ("gpu-double-still-chain-400", "f5", 3, 0x8d81aebe56b54dc5),
    ("gpu-double-still-chain-400", "f5", 20, 0x8d81aebe56b54dc5),
    ("gpu-double-still-chain-400", "f5", 80, 0xf9dce6f02d5bc12d),
    ("run-gpu-double-ged-cells-1000", "ged", 0, 0xb0b60ad2f1a2a7a0),
    ("run-gpu-double-ged-bile-1000", "ged", 0, 0xd9dbad24c103598f),
    ("run-gpu-double-ged-bile-1000", "ged_bile", 0, 0x09ce2eb2026e9714),
    ("run-gpu-double-spt-lobule", "S", 0, 0x24f7d2fd2eae2861),
    ("run-gpu-double-spt-lobule", "P", 0, 0xe9f09df646bb4a33),
    ("run-gpu-double-linked-six-1000", "ged", 0, 0xb0b60ad2f1a2a7a0),
    ("run-gpu-double-linked-six-1000", "f1", 0, 0x0171ccddfd5310cc),
    ("run-gpu-double-linked-six-1000", "f2", 0, 0x8c170bc4d3137960),
    ("run-gpu-double-linked-six-1000", "f3", 0, 0xb5b2d2bb59df7399),
    ("run-gpu-double-linked-six-1000", "f4", 0, 0x496a5580daedbdd3),
    ("run-gpu-double-linked-six-1000", "f5", 0, 0x5360520fd091eb2d),
    ("gpu-single-trees-1000", "ged", 3, 0xc7646b4e79607985),
    ("gpu-single-trees-1000", "ged", 20, 0xbe4c2b65d4bfad2b),
    ("gpu-single-trees-1000", "ged", 80, 0x47d78c230f6a1698),
    ("gpu-single-beads-1000", "ged", 3, 0x49c28da83869ef5c),
    ("gpu-single-beads-1000", "ged", 20, 0xc799869d7f719d62),
    ("gpu-single-beads-1000", "ged", 80, 0x50e368f26d32bfb0),
    ("gpu-single-trees-400", "ged", 3, 0x8fc1b225ba5d1fe6),
    ("gpu-single-trees-400", "ged", 20, 0x9120f57791f6b621),
    ("gpu-single-trees-400", "ged", 80, 0x1f3a35485c58b3ae),
    ("gpu-single-beads-400", "ged", 3, 0x7cfc1e5934f75954),
    ("gpu-single-beads-400", "ged", 20, 0xf3709c42fb826c31),
    ("gpu-single-beads-400", "ged", 80, 0xfaf8abce05618d04),
    ("gpu-single-six-trees-400", "f0", 3, 0xc4ae15c1efcd762c),
    ("gpu-single-six-trees-400", "f0", 20, 0x0934a456a4e5abfe),
    ("gpu-single-six-trees-400", "f0", 80, 0x2a6535f236a084af),
    ("gpu-single-six-trees-400", "f1", 3, 0xe21cd13d47268605),
    ("gpu-single-six-trees-400", "f1", 20, 0xc1d58219a74dd5b3),
    ("gpu-single-six-trees-400", "f1", 80, 0x1197037bef45a7f0),
    ("gpu-single-six-trees-400", "f2", 3, 0x9c927fd78b99fc63),
    ("gpu-single-six-trees-400", "f2", 20, 0x5d89be72d5c30145),
    ("gpu-single-six-trees-400", "f2", 80, 0xff667baa13580220),
    ("gpu-single-six-trees-400", "f3", 3, 0xe21cd13d47268605),
    ("gpu-single-six-trees-400", "f3", 20, 0xe21cd13d47268605),
    ("gpu-single-six-trees-400", "f3", 80, 0xddea662591994826),
    ("gpu-single-six-trees-400", "f4", 3, 0xe21cd13d47268605),
    ("gpu-single-six-trees-400", "f4", 20, 0xe21cd13d47268605),
    ("gpu-single-six-trees-400", "f4", 80, 0x35d4583450a82da7),
    ("gpu-single-six-trees-400", "f5", 3, 0xe21cd13d47268605),
    ("gpu-single-six-trees-400", "f5", 20, 0xe21cd13d47268605),
    ("gpu-single-six-trees-400", "f5", 80, 0x47716a899bc1105e),
    ("gpu-single-six-beads-400", "f0", 3, 0x9b1f226e43d3e96c),
    ("gpu-single-six-beads-400", "f0", 20, 0x2fcb3d53a680d33f),
    ("gpu-single-six-beads-400", "f0", 80, 0xe608977a3f8fd028),
    ("gpu-single-six-beads-400", "f1", 3, 0x56751f3548a554c5),
    ("gpu-single-six-beads-400", "f1", 20, 0x436d319ef13f34fd),
    ("gpu-single-six-beads-400", "f1", 80, 0x0f4460c784cb8cf3),
    ("gpu-single-six-beads-400", "f2", 3, 0x5e7b449ecdbc677b),
    ("gpu-single-six-beads-400", "f2", 20, 0x42c5edb1bbade06e),
    ("gpu-single-six-beads-400", "f2", 80, 0xe0f71f5b247ec24c),
    ("gpu-single-six-beads-400", "f3", 3, 0x56751f3548a554c5),
    ("gpu-single-six-beads-400", "f3", 20, 0x56751f3548a554c5),
    ("gpu-single-six-beads-400", "f3", 80, 0xf3046282775fc9a3),
    ("gpu-single-six-beads-400", "f4", 3, 0x56751f3548a554c5),
    ("gpu-single-six-beads-400", "f4", 20, 0x56751f3548a554c5),
    ("gpu-single-six-beads-400", "f4", 80, 0x861712157db3e7ad),
    ("gpu-single-six-beads-400", "f5", 3, 0x56751f3548a554c5),
    ("gpu-single-six-beads-400", "f5", 20, 0x56751f3548a554c5),
    ("gpu-single-six-beads-400", "f5", 80, 0x4a056af01b8d0cc2),
    ("gpu-single-still-beads-400", "f0", 3, 0xfa1d680d7d088099),
    ("gpu-single-still-beads-400", "f0", 20, 0xca40f8de88226b34),
    ("gpu-single-still-beads-400", "f0", 80, 0xd12bc28833f44f89),
    ("gpu-single-still-beads-400", "f1", 3, 0x56751f3548a554c5),
    ("gpu-single-still-beads-400", "f1", 20, 0x5764d551a7653868),
    ("gpu-single-still-beads-400", "f1", 80, 0xd8caa1612b69d024),
    ("gpu-single-still-beads-400", "f2", 3, 0x4d922af3386dbbdb),
    ("gpu-single-still-beads-400", "f2", 20, 0x0307ca4e4016a42e),
    ("gpu-single-still-beads-400", "f2", 80, 0x0418cb07233d7007),
    ("gpu-single-still-beads-400", "f3", 3, 0x56751f3548a554c5),
    ("gpu-single-still-beads-400", "f3", 20, 0x56751f3548a554c5),
    ("gpu-single-still-beads-400", "f3", 80, 0x6f8daa99230bc3a7),
    ("gpu-single-still-beads-400", "f4", 3, 0x56751f3548a554c5),
    ("gpu-single-still-beads-400", "f4", 20, 0x56751f3548a554c5),
    ("gpu-single-still-beads-400", "f4", 80, 0x861712157db3e7ad),
    ("gpu-single-still-beads-400", "f5", 3, 0x56751f3548a554c5),
    ("gpu-single-still-beads-400", "f5", 20, 0x56751f3548a554c5),
    ("gpu-single-still-beads-400", "f5", 80, 0x2a2397fc21e88530),
    ("gpu-single-still-trees-400", "f0", 3, 0x50c5789398b37c7b),
    ("gpu-single-still-trees-400", "f0", 20, 0xb5db4811287d1dc5),
    ("gpu-single-still-trees-400", "f0", 80, 0xefc83b938ad3b0a3),
    ("gpu-single-still-trees-400", "f1", 3, 0xe21cd13d47268605),
    ("gpu-single-still-trees-400", "f1", 20, 0x1a954427b39f9771),
    ("gpu-single-still-trees-400", "f1", 80, 0x6506f76f4d935fb6),
    ("gpu-single-still-trees-400", "f2", 3, 0xb0bc627b9b179414),
    ("gpu-single-still-trees-400", "f2", 20, 0x065e5dcaf8908896),
    ("gpu-single-still-trees-400", "f2", 80, 0x79970f2991231d65),
    ("gpu-single-still-trees-400", "f3", 3, 0xe21cd13d47268605),
    ("gpu-single-still-trees-400", "f3", 20, 0xe21cd13d47268605),
    ("gpu-single-still-trees-400", "f3", 80, 0x3c56b48721ff689a),
    ("gpu-single-still-trees-400", "f4", 3, 0xe21cd13d47268605),
    ("gpu-single-still-trees-400", "f4", 20, 0xe21cd13d47268605),
    ("gpu-single-still-trees-400", "f4", 80, 0x35d4583450a82da7),
    ("gpu-single-still-trees-400", "f5", 3, 0xe21cd13d47268605),
    ("gpu-single-still-trees-400", "f5", 20, 0xe21cd13d47268605),
    ("gpu-single-still-trees-400", "f5", 80, 0x8633e701bf8be5c3),
    ("gpu-single-still-chain-400", "f0", 3, 0xaac24c3b80bd3856),
    ("gpu-single-still-chain-400", "f0", 20, 0x2aa358525dac2750),
    ("gpu-single-still-chain-400", "f0", 80, 0xdc5a660bd345c78a),
    ("gpu-single-still-chain-400", "f1", 3, 0xe21cd13d47268605),
    ("gpu-single-still-chain-400", "f1", 20, 0x60b196f7a61be9d5),
    ("gpu-single-still-chain-400", "f1", 80, 0xb58441829f51acbf),
    ("gpu-single-still-chain-400", "f2", 3, 0x3b053147c099d0af),
    ("gpu-single-still-chain-400", "f2", 20, 0xec24730117b890c1),
    ("gpu-single-still-chain-400", "f2", 80, 0x5acd84db3af1be0c),
    ("gpu-single-still-chain-400", "f3", 3, 0xe21cd13d47268605),
    ("gpu-single-still-chain-400", "f3", 20, 0xe21cd13d47268605),
    ("gpu-single-still-chain-400", "f3", 80, 0x42d76486b25f9b96),
    ("gpu-single-still-chain-400", "f4", 3, 0xe21cd13d47268605),
    ("gpu-single-still-chain-400", "f4", 20, 0xe21cd13d47268605),
    ("gpu-single-still-chain-400", "f4", 80, 0x3865a41a0de06d47),
    ("gpu-single-still-chain-400", "f5", 3, 0xe21cd13d47268605),
    ("gpu-single-still-chain-400", "f5", 20, 0xe21cd13d47268605),
    ("gpu-single-still-chain-400", "f5", 80, 0x42a50a554cf21184),
    ("gpu-single-trees-200", "ged", 3, 0x71af07c4037f02d5),
    ("gpu-single-trees-200", "ged", 20, 0x68f35a59e52046bf),
    ("gpu-single-trees-200", "ged", 80, 0x94ca8ef1e203cb6b),
    ("run-gpu-single-ged-cells-1000", "ged", 0, 0x38db2b453d517a5d),
    ("run-gpu-single-ged-bile-1000", "ged", 0, 0xf4ef1eb92be8c8d2),
    ("run-gpu-single-ged-bile-1000", "ged_bile", 0, 0x30b238e9fa37e63f),
    ("run-gpu-single-spt-lobule", "S", 0, 0x102744917147f4d7),
    ("run-gpu-single-spt-lobule", "P", 0, 0xa4b24c037f69aa20),
    ("run-gpu-single-linked-six-1000", "ged", 0, 0x38db2b453d517a5d),
    ("run-gpu-single-linked-six-1000", "f1", 0, 0xc85fe9120a57e976),
    ("run-gpu-single-linked-six-1000", "f2", 0, 0xb6951ed94509d15a),
    ("run-gpu-single-linked-six-1000", "f3", 0, 0xc99eb23a9ffafd53),
    ("run-gpu-single-linked-six-1000", "f4", 0, 0x87ee3d1393b8b4a4),
    ("run-gpu-single-linked-six-1000", "f5", 0, 0xe78f01ca0073af0f),
];

/// The pin of `field` of `case` after `steps` steps.
///
/// Panics naming the entry where the table has none.
pub fn pin(case: &str, field: &str, steps: u32) -> u64 {
    (PINS.iter())
        .find(|p| (p.0, p.1, p.2) == (case, field, steps))
        .unwrap_or_else(|| panic!("no pin for {case} {field} after {steps} steps"))
        .3
}
