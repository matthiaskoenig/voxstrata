//! The driven coupling's arithmetic: the drive, the secant with its guard, the chord, release-only
//! links, the history, the distance, the safety ratio, the verdict and bf16.

use driven::{
    Before, Coefficients, Limits, Verdict, beyond_rounding, bf16, coefficients, distance, drive,
    history, limits, reduction_key, release_only, safety_ratio, set_limits, verdict,
};

/// The coefficients of a pass, with the slope it keeps.
fn coefficients_and_slope(
    before: Option<Before>,
    slope: f64,
    mean: f64,
    exchanged: f64,
    h: f64,
    storage: f64,
    floor: f64,
) -> (Coefficients, f64) {
    let mut slope = slope;
    let c = coefficients(before, &mut slope, mean, exchanged, h, storage, floor);
    (c, slope)
}

#[test]
fn the_drive_ends_at_m1_with_the_mean_mbar() {
    let d = drive(2.0, 1.25, 10.0, 2.0);
    assert_eq!((d.start, d.slope, d.mean), (0.5, 0.15, 1.25));
    assert!(!d.clamped);
    // The start would be -1: the path runs from 0 to 2 mbar.
    let d = drive(3.0, 1.0, 10.0, 3.0);
    assert_eq!((d.start, d.slope), (0.0, 0.2));
    assert_eq!(d.mean, 1.0);
    // A time mean below zero beyond the rounding is clamped and counted.
    let d = drive(1.0, -1e-9, 1.0, 1.0);
    assert!(d.clamped);
    assert_eq!((d.start, d.slope, d.mean), (0.0, 0.0, 0.0));
    // Within the rounding it is set to zero, not counted.
    let d = drive(1.0, -1e-13, 1.0, 1.0);
    assert!(!d.clamped);
    assert_eq!(d.mean, 0.0);
}

/// An element which a remainder emptied and which then stays empty (a dead end, no flow refills
/// it): its means sit below zero by the rounding of what it held before the remainder (2.6e-16 of
/// it at most on the finite elements, measured). Counted against that scale, as the finite
/// elements keep it from step to step, no clamp counts: neither the mean at the start of the next
/// step nor its time mean, though both ends are 0 once clamped. Against the clamped values (scale
/// 0) every such rounding would count; a real negative value counts against either.
#[test]
fn an_emptied_element_that_stays_empty_counts_no_clamp() {
    // What the element held before the remainder emptied it (mM), and its values after.
    let held = 4.4e-9;
    let (start, end, time_mean) = (-8.3e-25, 0.0, -4.1e-25);
    // The mean at the start of the next step, against what the element held.
    assert!(!beyond_rounding(start, held));
    // Its drive: both ends clamped at 0, the scale still what the element held.
    let scale = held.max(end);
    let d = drive(end, time_mean, 5.0, scale);
    assert!(!d.clamped);
    assert_eq!((d.start, d.slope, d.mean), (0.0, 0.0, 0.0));
    // The steps after, while it stays empty: the same scale, no count.
    for _ in 0..3 {
        assert!(!drive(end, time_mean, 5.0, scale).clamped);
    }
    // Against the clamped values every rounding would count.
    assert!(beyond_rounding(start, 0.0));
    assert!(drive(end, time_mean, 5.0, 0.0).clamped);
    // A real negative value counts against either scale.
    assert!(beyond_rounding(-1e-9 * held, held));
    assert!(drive(end, -1e-9 * held, 5.0, scale).clamped);
}

#[test]
fn the_secant_relaxes_towards_the_cells_value() {
    let before = Before {
        mean: 1.0,
        exchanged: -1.0,
    };
    let (c, slope) = coefficients_and_slope(Some(before), 0.0, 2.0, -3.0, 1.0, 10.0, 1e-6);
    assert_eq!(slope, 2.0);
    assert_eq!(
        c,
        Coefficients {
            kappa: 0.2,
            source: 1.0
        }
    );
}

#[test]
fn the_chord_takes_an_uptake_as_a_sink_and_a_release_as_a_source() {
    let (c, slope) = coefficients_and_slope(None, 0.0, 2.0, -4.0, 1.0, 10.0, 1e-6);
    assert_eq!(slope, 0.0);
    assert_eq!(
        c,
        Coefficients {
            kappa: 0.2,
            source: 0.0
        }
    );
    let (c, _) = coefficients_and_slope(None, 0.0, 2.0, 4.0, 1.0, 10.0, 1e-6);
    assert_eq!(
        c,
        Coefficients {
            kappa: 0.0,
            source: 4.0
        }
    );
    // Within the floor: nothing.
    let (c, _) = coefficients_and_slope(None, 0.0, 2.0, 1e-9, 1.0, 10.0, 1e-6);
    assert_eq!(
        c,
        Coefficients {
            kappa: 0.0,
            source: 0.0
        }
    );
    // An uptake from a subnormal mean: its sink would be infinite, so it takes nothing.
    let mean = f64::from_bits(1);
    assert!((4.0 / (1.0 * 10.0 * mean)).is_infinite());
    let (c, _) = coefficients_and_slope(None, 0.0, mean, -4.0, 1.0, 10.0, 1e-6);
    assert_eq!(
        c,
        Coefficients {
            kappa: 0.0,
            source: 0.0
        }
    );
}

#[test]
fn the_guard_refuses_a_secant_below_the_floor() {
    // The means differ by 2e-3 of them, but the blood holds 1e-4, below the floor 1e-3.
    let before = Before {
        mean: 1e-10,
        exchanged: 2.0,
    };
    let (c, slope) = coefficients_and_slope(Some(before), 0.0, 1.002e-10, 1.0, 0.5, 1e6, 1e-3);
    assert_eq!(slope, 0.0);
    assert_eq!(
        c,
        Coefficients {
            kappa: 0.0,
            source: 2.0
        }
    );
}

#[test]
fn the_guard_refuses_a_secant_whose_slope_overflows() {
    // The spike's bile values: the secant b = 1.5e308 is finite, b / h is not.
    let before = Before {
        mean: 1e-10,
        exchanged: 3e295,
    };
    let (c, slope) = coefficients_and_slope(Some(before), 0.0, 1.002e-10, 0.0, 0.5, 1e15, 1e-3);
    assert!(c.kappa.is_finite() && c.source.is_finite() && slope.is_finite());
    assert_eq!(slope, 0.0);
    // The chord, of an exchange within the floor.
    assert_eq!(
        c,
        Coefficients {
            kappa: 0.0,
            source: 0.0
        }
    );
}

#[test]
fn a_release_only_link_takes_its_release_alone() {
    assert_eq!(
        release_only(3.0, 0.5),
        Coefficients {
            kappa: 0.0,
            source: 6.0
        }
    );
    // An uptake goes to the remainder.
    let c = release_only(-1.0, 0.5);
    assert_eq!((c.kappa, c.source), (0.0, 0.0));
}

#[test]
fn the_history_recovers_the_exchange_on_each_line() {
    let (h, storage) = (1.0, 10.0);
    // The relaxation, the uptake chord and the release chord: (before, mean, exchanged).
    let cases = [
        (
            Some(Before {
                mean: 1.0,
                exchanged: -1.0,
            }),
            2.0,
            -3.0,
        ),
        (None, 2.0, -4.0),
        (None, 2.0, 4.0),
    ];
    for (before, mean, exchanged) in cases {
        let (c, _) = coefficients_and_slope(before, 0.0, mean, exchanged, h, storage, 1e-6);
        let e0 = history(c, storage, mean, h);
        assert!(
            (e0 - exchanged).abs() <= 1e-15 * exchanged.abs(),
            "{c:?}: {e0} against {exchanged}"
        );
    }
}

#[test]
fn the_distance_and_the_ratio_scale_with_the_tolerance_and_the_floor() {
    assert!((distance(1.0, 1.0005, 2.0, 0.0, 1e-3) - 0.25).abs() <= 1e-9);
    assert_eq!(safety_ratio(3.0, 1.0, 1.0, 1.0), 1.0);
    assert_eq!(safety_ratio(1.0, 3.0, 1.0, 1.0), -1.0);
    // A bound at most 0: infinite beyond it, never NaN nor minus infinity.
    assert!(safety_ratio(0.0, 0.0, -2.0, 1.0).is_infinite());
    assert_eq!(safety_ratio(0.0, 0.0, 0.0, 0.0), 0.0);
}

/// A NaN distance or ratio reduces as infinite, never as the 0 of `max(x, 0)`: it reads as
/// neither at the fixed point nor safe. Every key is a non-negative double, `+0.0` for any value
/// at most 0, whose bits order as the values do (the device's integer `atomicMax`).
#[test]
fn a_nan_distance_or_ratio_reduces_as_infinite() {
    let nan_ratio = safety_ratio(f64::NAN, 1.0, 1.0, 1.0);
    let nan_distance = distance(f64::NAN, 1.0, 1.0, 0.0, 1e-3);
    assert!(nan_ratio.is_nan() && nan_distance.is_nan());
    assert_eq!(reduction_key(nan_ratio), f64::INFINITY);
    assert_eq!(reduction_key(nan_distance), f64::INFINITY);
    // `max(x, 0)` alone would lose it.
    assert_eq!(f64::NAN.max(0.0), 0.0);
    // Reduced with the others, it stays infinite.
    let largest = [0.5, nan_ratio, 0.25]
        .iter()
        .fold(0.0_f64, |m, x| m.max(reduction_key(*x)));
    assert_eq!(largest, f64::INFINITY);
    // At most 0: +0.0, never -0.0; above it: the value.
    for x in [-1.0, -0.0, 0.0, f64::NEG_INFINITY] {
        assert_eq!(reduction_key(x).to_bits(), 0.0_f64.to_bits(), "{x}");
    }
    assert_eq!(reduction_key(2.5), 2.5);
    // The bits of the keys order as the keys.
    let keys = [0.0, 1e-300, 0.5, 1.0, 2.0, 1e300, f64::INFINITY].map(reduction_key);
    assert!(keys.windows(2).all(|w| w[0].to_bits() < w[1].to_bits()));
}

#[test]
fn the_verdict_accepts_the_fixed_point_then_a_safe_pass_then_clamps() {
    let l = Limits::default();
    assert_eq!(
        verdict(1, 0.5, 9.0, &l),
        Verdict::Accept {
            converged: true,
            guarded: false
        }
    );
    assert_eq!(verdict(2, 2.0, 0.5, &l), Verdict::Again);
    assert_eq!(
        verdict(3, 2.0, 0.5, &l),
        Verdict::Accept {
            converged: false,
            guarded: false
        }
    );
    assert_eq!(verdict(3, 2.0, 2.0, &l), Verdict::Again);
    assert_eq!(
        verdict(4, 2.0, 0.5, &l),
        Verdict::Accept {
            converged: false,
            guarded: true
        }
    );
    assert_eq!(verdict(20, 2.0, 2.0, &l), Verdict::Clamp);
    // A NaN distance is not the fixed point, and a NaN ratio is not safe: as the values and as
    // their keys, which are infinite.
    for key in [false, true] {
        let k = |x: f64| if key { reduction_key(x) } else { x };
        assert_eq!(verdict(1, k(f64::NAN), k(9.0), &l), Verdict::Again);
        assert_eq!(verdict(3, k(2.0), k(f64::NAN), &l), Verdict::Again);
        assert_eq!(verdict(20, k(f64::NAN), k(f64::NAN), &l), Verdict::Clamp);
    }
}

#[test]
fn bf16_rounds_to_nearest_even_and_keeps_large_slopes() {
    let x = 1e8;
    assert!((bf16::decode(bf16::encode(x)) - x).abs() <= 2f64.powi(-8) * x);
    // A tie: 1 + 2^-8 lies halfway between 1 and 1 + 2^-7, and goes to the even 1.
    assert_eq!(bf16::encode(1.0 + 2f64.powi(-8)), bf16::encode(1.0));
    // The odd tie: 1 + 3 2^-8 lies halfway between the odd 1 + 2^-7 and the even 1 + 2^-6, and
    // goes up to the even one (truncation would give the odd one).
    assert_eq!(
        bf16::encode(1.0 + 3.0 * 2f64.powi(-8)),
        bf16::encode(1.0 + 2f64.powi(-6))
    );
    // Just above half an ulp goes up (truncation would give 1).
    assert_eq!(
        bf16::encode(1.0 + 2f64.powi(-8) + 2f64.powi(-20)),
        bf16::encode(1.0 + 2f64.powi(-7))
    );
    let huge = bf16::decode(bf16::encode(f64::MAX));
    assert!(huge.is_infinite());
    // Such a slope is refused by the finiteness test of `coefficients`: the chord is taken.
    let (c, _) = coefficients_and_slope(None, huge, 2.0, -4.0, 1.0, 10.0, 1e-6);
    assert_eq!(
        c,
        Coefficients {
            kappa: 0.2,
            source: 0.0
        }
    );
}

#[test]
#[should_panic(expected = "positive limits")]
fn set_limits_panics_on_zero() {
    let set = Limits {
        max_passes: 1,
        safe_passes: 1,
        accept_tol: 1e-2,
    };
    set_limits(Some(set));
    assert_eq!(limits(), set);
    set_limits(None);
    assert_eq!(limits(), Limits::default());
    set_limits(Some(Limits {
        max_passes: 0,
        ..Limits::default()
    }));
}
