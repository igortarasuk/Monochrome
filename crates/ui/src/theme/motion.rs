use std::time::Duration;

pub(crate) const FAST: Duration = Duration::from_millis(120);
pub(crate) const BASE: Duration = Duration::from_millis(180);
#[cfg(test)]
pub(crate) const SLOW: Duration = Duration::from_millis(300);
pub(crate) const AMBIENT_MIN: Duration = Duration::from_secs(30);
pub(crate) const AMBIENT_MAX: Duration = Duration::from_secs(60);
pub(crate) const AMBIENT_TICK: Duration = Duration::from_millis(33);
pub(crate) const AMBIENT_STEP: Duration = Duration::from_millis(100);

pub(crate) fn progress(elapsed: Duration, span: Duration) -> f32 {
    if span.is_zero() {
        return 1.0;
    }
    (elapsed.as_secs_f32() / span.as_secs_f32()).clamp(0.0, 1.0)
}

pub(crate) fn ease_out(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

pub(crate) fn ease_in(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t
}

pub(crate) fn linear(t: f32) -> f32 {
    t.clamp(0.0, 1.0)
}

pub(crate) fn ambient(pick: f32) -> Duration {
    let (lo, hi) = (AMBIENT_MIN.as_secs_f32(), AMBIENT_MAX.as_secs_f32());
    Duration::from_secs_f32(lo + (hi - lo) * pick.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEPS: [f32; 11] = [0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0];

    #[test]
    fn the_scale_is_the_doc_scale() {
        assert_eq!([FAST, BASE, SLOW].map(|d| d.as_millis()), [120, 180, 300]);
        assert_eq!((AMBIENT_MIN.as_secs(), AMBIENT_MAX.as_secs()), (30, 60));
        assert!(FAST < BASE && BASE < SLOW && SLOW < AMBIENT_MIN);
        assert!(AMBIENT_TICK < AMBIENT_STEP);
    }

    #[test]
    fn every_easing_runs_from_zero_to_one_without_overshoot() {
        for ease in [ease_out, ease_in, linear] {
            assert!(ease(0.0).abs() < 1e-6 && (ease(1.0) - 1.0).abs() < 1e-6);
            let mut last = 0.0;
            for t in STEPS {
                let v = ease(t);
                assert!((0.0..=1.0).contains(&v), "{t} -> {v}");
                assert!(v >= last, "monotonic at {t}");
                last = v;
            }
            assert!(ease(-1.0).abs() < 1e-6 && (ease(2.0) - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn ease_out_leads_ease_in_trails_and_linear_is_even() {
        for t in &STEPS[1..10] {
            assert!(ease_out(*t) > *t && ease_in(*t) < *t, "{t}");
            assert!((linear(*t) - t).abs() < 1e-6);
        }
        assert!((ease_out(0.5) - 0.875).abs() < 1e-6);
        assert!((ease_in(0.5) - 0.125).abs() < 1e-6);
    }

    #[test]
    fn progress_clamps_and_an_empty_span_is_done() {
        let ms = Duration::from_millis;
        assert!((progress(ms(90), BASE) - 0.5).abs() < 1e-6);
        assert!((progress(ms(900), BASE) - 1.0).abs() < 1e-6);
        assert!(progress(ms(0), BASE).abs() < 1e-6);
        assert!((progress(ms(5), Duration::ZERO) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn an_ambient_pass_stays_in_the_ambient_range() {
        assert_eq!(ambient(0.0), AMBIENT_MIN);
        assert_eq!(ambient(1.0), AMBIENT_MAX);
        assert_eq!(ambient(7.0), AMBIENT_MAX);
        assert_eq!(ambient(0.5), Duration::from_secs(45));
    }
}
