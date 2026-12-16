use super::*;
use contracts::DarcyChannel;

fn grid(n: usize, drop: f64) -> Grid {
    let h = 3000. / n as f64;
    Grid {
        dims: [n; 3],
        h,
        porosity: 0.2,
        diffusion: 100.,
        mobility: 1.,
        channel: DarcyChannel {
            axis: 0,
            tags: ["x_min", "x_max"],
            pressure_pa: [drop, 0.],
            face_flow: drop * h * h / 3000.,
            reservoirs: [true, true],
        },
        concentrations: [4e-6, 0.],
    }
}

fn options() -> ExclusiveOptions {
    ExclusiveOptions {
        coupling: Default::default(),
        version: "exclusive/1".into(),
        seed: 42,
        step_s: 3600.,
        tumor_fraction: 1.,
        resistant_fraction: 0.,
        center_um: [1500.; 3],
        semiaxes_um: [600.; 3],
        rotation_deg: [0.; 3],
    }
}

#[test]
fn ellipsoidal_initialization_keeps_a_rounded_boundary_and_centered_resistant_core() {
    for n in [20, 30, 60] {
        for fraction in [0.2, 1.] {
            let mut opt = options();
            opt.tumor_fraction = fraction;
            opt.resistant_fraction = 0.35;
            opt.semiaxes_um = [900., 600., 750.];
            opt.rotation_deg = [0., 0., 30.];
            let region = InitialState {
                id: String::new(),
                center_um: opt.center_um,
                inside: 1.,
                outside: 0.,
                shape: InitialShape::Ellipsoid {
                    semiaxes_um: opt.semiaxes_um,
                    rotation_deg: Some(opt.rotation_deg),
                },
            }
            .region();
            let run = Exclusive::new(grid(n, 60.), 0., &opt, [0.; 3]).unwrap();
            let mut radii = [Vec::new(), Vec::new(), Vec::new()];
            let mut eligible = 0;
            for (i, patch) in run.patches.iter().enumerate() {
                let center = run
                    .transport
                    .grid
                    .coordinates(i)
                    .map(|p| (p as f64 + 0.5) * run.transport.grid.h);
                let r = region.normalized_radius(center);
                eligible += usize::from(r <= 1.);
                radii[patch.state as usize].push(r);
            }
            let [healthy, sensitive, resistant] = radii;
            let count = (eligible as f64 * fraction).round() as usize;
            assert_eq!(sensitive.len() + resistant.len(), count);
            assert_eq!(
                resistant.len(),
                (count as f64 * opt.resistant_fraction).round() as usize
            );
            let max = |r: &[f64]| r.iter().copied().fold(0., f64::max);
            let min = |r: &[f64]| r.iter().copied().fold(f64::INFINITY, f64::min);
            assert!(max(&resistant) <= min(&sensitive) + 1e-12);
            assert!(max(&sensitive) <= min(&healthy) + 1e-12);
            // Both the core and its complete tumor remain face connected.
            for states in [&[Resistant][..], &[Sensitive, Resistant][..]] {
                let indices: Vec<_> = run
                    .patches
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| states.contains(&p.state))
                    .map(|(i, _)| i)
                    .collect();
                let mut seen = vec![false; run.patches.len()];
                let mut queue = VecDeque::from([indices[0]]);
                seen[indices[0]] = true;
                while let Some(i) = queue.pop_front() {
                    for j in run.transport.neighbors(i) {
                        if !seen[j] && states.contains(&run.patches[j].state) {
                            seen[j] = true;
                            queue.push_back(j);
                        }
                    }
                }
                assert_eq!(seen.into_iter().filter(|v| *v).count(), indices.len());
            }
        }
    }
}

#[test]
fn mobile_volume_changes_preserve_constant_concentration_and_boundary_balance() {
    for drop in [-60., 0., 60.] {
        let c = 4e-6;
        let mut g = grid(6, drop);
        g.concentrations = [c; 2];
        let mut t = Transport::new(g, c).unwrap();
        let initial = t.balance.fluid_stored;
        let mut mobile = vec![g.porosity; g.len()];
        for (i, f) in [(86, 1.), (87, 1.), (87, 0.2), (86, 0.2)] {
            mobile[i] = f;
            t.step(1800., &mobile).unwrap();
            assert!(t.concentration.iter().all(|v| (v - c).abs() < 2e-17));
            let b = t.balance;
            assert!(b.solute_residual.abs() < 1e-6);
            assert!(b.fluid_residual.abs() < 1e-4);
            assert!((b.solute_stored - c * b.fluid_stored).abs() < 1e-6);
        }
        assert!((t.balance.fluid_stored - initial).abs() < 1e-6);
    }
}

#[test]
fn exclusive_clearance_reference() {
    // Shared with the Node SBML test. Kill all sensitive cells, then clear
    // all debris. The event times differ with rates but no new patch can
    // act in the same interval. Transport depends only on the accepted set.
    let g = grid(6, 60.);
    let mut run = Exclusive::new(g, 0., &options(), [0.; 3]).unwrap();
    let clocks = vec![[0., 100., 0., 0., 0., 100.]; g.len()];
    run.begin_tick().unwrap();
    run.finish_tick(&clocks).unwrap();
    assert_eq!(run.events.len(), 8);
    assert_eq!(run.patches.iter().filter(|v| v.state == Dead).count(), 8);
    assert_eq!(run.transport.balance.debris_cleared, 0.);
    run.begin_tick().unwrap();
    run.finish_tick(&clocks).unwrap();
    assert_eq!(run.patches.iter().filter(|v| v.state == Vacant).count(), 8);
    assert_eq!(run.transport.balance.debris_cleared, 8e8);
    assert_eq!(run.transport.balance.fluid_stored, 6.2e9);
    assert!(run.transport.balance.fluid_residual.abs() < 1e-4);
    assert!(run.transport.balance.solute_residual.abs() < 1e-6);
    let t = &run.transport;
    assert!((t.concentration[86] - 1.997982927152183e-6).abs() < 1e-16);
    assert!((t.pressure[86] + 36.18597645692361).abs() < 1e-9);
    assert!((t.flux[86][0] - 2.565858115057944e-7).abs() < 1e-16);
    assert!(t.velocity[86][1] > 0.);
}

#[test]
fn two_parents_one_target_and_phenotype_switch_keep_lineage() {
    let mut g = grid(3, 0.);
    g.dims = [3, 1, 1];
    let mut o = options();
    o.tumor_fraction = 0.;
    let mut run = Exclusive::new(g, 0., &o, [0.; 3]).unwrap();
    for i in [0, 2] {
        run.patches[i].state = Sensitive;
        run.patches[i].clone_id = i as u32 + 1;
    }
    run.begin_tick().unwrap();
    run.finish_tick(&[[600., 0., 0., 0., 0., 0.]; 3]).unwrap();
    assert_eq!(run.events.len(), 1);
    let event = run.events[0];
    assert_eq!(event.target, 1);
    assert_eq!(event.previous_id, 2);
    assert_eq!(event.cell_id, 4);
    let parent = run.patches[event.source];
    assert_eq!(event.parent_id, parent.cell_id);
    assert_eq!(event.clone, parent.clone_id);
    assert_eq!(run.transport.balance.biomass_added, 8e8);
    assert_eq!(run.transport.balance.healthy_exported, 8e8);
    let before = run.patches[1];
    run.begin_tick().unwrap();
    run.finish_tick(&[[0., 0., 100., 0., 0., 0.]; 3]).unwrap();
    assert_eq!(
        run.patches[1],
        Patch {
            state: Resistant,
            ..before
        }
    );
}

#[test]
fn variable_porosity_transient_refines_and_stays_positive() {
    let g = grid(5, 60.);
    let mut mobile = vec![0.2; g.len()];
    mobile[62] = 1.;
    let solve = |steps: usize| {
        let mut t = Transport::new(g, 0.).unwrap();
        t.step(100., &mobile).unwrap();
        for _ in 0..steps {
            t.step(1800. / steps as f64, &mobile).unwrap();
        }
        assert!(t.concentration.iter().all(|&v| (0.0..=4e-6).contains(&v)));
        assert!(t.balance.solute_residual.abs() < 1e-6);
        t.concentration
    };
    let reference = solve(128);
    let error = |n| {
        solve(n)
            .iter()
            .zip(&reference)
            .map(|(x, y)| (x - y).abs())
            .sum::<f64>()
    };
    assert!(error(8) < error(4));
    assert!(error(16) < error(8));
}

#[test]
fn the_two_stage_event_clock_converges_under_step_refinement() {
    // All patches are independent here. Equal hazards for death and
    // clearance give an Erlang(2) time to vacancy. A patch cannot take
    // both transitions during one tick, a bias which vanishes as dt -> 0.
    let mut g = grid(16, 0.);
    g.concentrations = [0.; 2];
    let mut opt = options();
    opt.semiaxes_um = [3000.; 3];
    let mut errors = Vec::new();
    let exact = 1. - 3. * (-2.0_f64).exp();
    for steps in [1, 2, 4, 16] {
        opt.step_s = 3600. / steps as f64;
        let mut run = Exclusive::new(g, 0., &opt, [0.; 3]).unwrap();
        let increment = 2. / steps as f64;
        let clocks = vec![[0., increment, 0., 0., 0., increment]; g.len()];
        for _ in 0..steps {
            run.begin_tick().unwrap();
            run.finish_tick(&clocks).unwrap();
        }
        let fraction =
            run.patches.iter().filter(|v| v.state == Vacant).count() as f64 / g.len() as f64;
        errors.push((fraction - exact).abs());
    }
    assert!(errors.windows(2).all(|p| p[1] < p[0]), "{errors:?}");
    assert!(errors[3] < 0.05, "{errors:?}");
}

#[test]
fn pure_lumen_is_neither_a_founder_nor_a_division_target() {
    let mut o = options();
    o.center_um = [1.5, 0.5, 0.5];
    o.semiaxes_um = [1.1; 3];
    let mut run = Scheduler::new([3, 1, 1], 1., vec![true, false, false], &o, [0.; 3]).unwrap();
    assert_eq!(run.patches[0].state, Sensitive);
    assert_eq!(run.patches[1].cell_id, 0);
    run.finish_tick(&[[600., 0., 0., 0., 0., 0.]; 3]).unwrap();
    assert!(run.events.is_empty());
    assert_eq!(run.patches[1].cell_id, 0);
}

#[test]
fn masked_ellipsoid_keeps_the_central_tissue_component() {
    let mut o = options();
    o.center_um = [3.5, 0.5, 0.5];
    o.semiaxes_um = [4., 1., 1.];
    o.resistant_fraction = 0.25;
    let tissue = [0.125, 0., 1., 1., 1., 0.25, 0., 0.5];
    // Ordinary seeding remains strict.
    assert!(matches!(
        Scheduler::new(
            [8, 1, 1],
            1.,
            tissue.iter().map(|&v| v > 0.).collect(),
            &o,
            [0.; 3]
        ),
        Err("the seed is not face connected at this grid resolution")
    ));
    let (run, seed) = Scheduler::new_in_region([8, 1, 1], 1., &tissue, &o, [0.; 3]).unwrap();
    assert_eq!(seed.anchor_ijk, Some([3, 0, 0]));
    assert_eq!(seed.component_voxels, 4);
    assert_eq!(seed.excluded_components, 2);
    assert_eq!(seed.excluded_voxels, 2);
    assert_eq!(seed.excluded_tissue_um3, 0.625);
    for i in [0, 7] {
        assert_eq!(run.patches[i].state, Liver);
        assert_eq!(run.patches[i].cell_id, i as u32 + 1);
        assert_eq!(run.patches[i].clone_id, 0);
    }
    for i in [1, 6] {
        assert_eq!(run.patches[i].cell_id, 0);
    }
    for i in [2, 4, 5] {
        assert_eq!(run.patches[i].state, Sensitive);
    }
    assert_eq!(run.patches[3].state, Resistant);
    o.tumor_fraction = 0.5;
    let (partial, _) = Scheduler::new_in_region([8, 1, 1], 1., &tissue, &o, [0.; 3]).unwrap();
    assert_eq!(
        partial.patches.iter().filter(|p| p.clone_id != 0).count(),
        2
    );
    assert_eq!(partial.patches[2].state, Sensitive);
    assert_eq!(partial.patches[3].state, Resistant);
}

#[test]
#[cfg(feature = "parallel")]
fn parallel_proposals_preserve_each_event_and_lineage() {
    let mut options = options();
    options.center_um = [64., 64., 2.];
    options.semiaxes_um = [61., 53., 6.];
    options.resistant_fraction = 0.3;
    let new = || Scheduler::new([128, 128, 4], 1., vec![true; 65536], &options, [0.; 3]).unwrap();
    let mut reference = new();
    let mut parallel = new();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    for _ in 0..6 {
        let increments = |i: usize| [4., 0.1 + 0.01 * (i % 13) as f64, 0.15, 3., 0.2, 1.3];
        reference.finish_tick_with(increments).unwrap();
        pool.install(|| parallel.finish_tick_parallel(increments))
            .unwrap();
        assert_eq!(reference.patches, parallel.patches);
        assert_eq!(reference.events, parallel.events);
        assert_eq!(reference.next_id, parallel.next_id);
    }
    assert!(reference.events.iter().any(|e| e.source != e.target));
}
