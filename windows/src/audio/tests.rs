use super::*;

const OPEN: f32 = 50000.0;
const MENU: f32 = 300.0;

// A stereo sine, the same in both ears.
fn sine(hz: f32, frames: usize) -> Vec<f32> {
    let mut samples = Vec::new();
    for i in 0..frames {
        let sample = (i as f32 * hz * std::f32::consts::TAU / 44100.0).sin();
        samples.push(sample);
        samples.push(sample);
    }
    samples
}

// The loudest sample in the second half (the filter's settled by then).
fn peak(samples: &[f32]) -> f32 {
    let mut peak: f32 = 0.0;
    for sample in samples[samples.len() / 2..].iter() {
        peak = peak.max(sample.abs());
    }
    peak
}

#[test]
fn the_low_pass_takes_the_highs_and_leaves_the_lows() {
    let mut low = sine(50.0, 8820);
    low_pass(&mut low, MENU, &mut [0.0, 0.0]);
    assert!(peak(&low) > 0.95, "{}", peak(&low));

    let mut high = sine(6000.0, 8820);
    low_pass(&mut high, MENU, &mut [0.0, 0.0]);
    assert!(peak(&high) < 0.08, "{}", peak(&high));
}

#[test]
fn buffers_join_up() {
    let mut whole = sine(440.0, 1000);
    low_pass(&mut whole, MENU, &mut [0.0, 0.0]);

    let mut pieces = sine(440.0, 1000);
    let mut state = [0.0, 0.0];
    let (a, b) = pieces.split_at_mut(2 * 137);
    low_pass(a, MENU, &mut state);
    low_pass(b, MENU, &mut state);
    assert_eq!(whole, pieces);
}

#[test]
fn the_cutoff_eases_there_and_back() {
    let mut hz = f32::MAX;
    hz = ease_cutoff(hz, OPEN, OPEN, 8.0);
    assert_eq!(hz, OPEN);

    // Most of the way (in octaves) in a third of a second, and there in a second.
    for _ in 0..20 {
        hz = ease_cutoff(hz, MENU, OPEN, 8.0);
    }
    assert!(hz > MENU && hz < 600.0, "{}", hz);
    for _ in 0..40 {
        hz = ease_cutoff(hz, MENU, OPEN, 8.0);
    }
    assert_eq!(hz, MENU);

    for _ in 0..60 {
        hz = ease_cutoff(hz, OPEN, OPEN, 8.0);
    }
    assert_eq!(hz, OPEN);
}

#[test]
fn a_broken_config_still_gives_a_cutoff() {
    // A missing or mistyped value is 0.
    let hz = ease_cutoff(ease_cutoff(f32::MAX, 0.0, 0.0, 0.0), OPEN, OPEN, 8.0);
    assert!(hz.is_finite() && hz >= 1.0, "{}", hz);
}
