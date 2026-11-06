//! The whole-app zoom, 50%-200% (AppZoom.swift's steps): the window's rem size, so every size in rems follows it.

pub const STEPS: [f32; 11] = [8., 11., 12., 13., 14., 16., 18., 20., 24., 28., 32.];

/// Zoom as a fraction: 1.0 is 100%.
pub fn steps() -> Vec<f32> {
    STEPS.iter().map(|s| s / 16.).collect()
}

/// The step nearest `zoom`, 50%-200%; 100% for one that isn't a number.
pub fn snap(zoom: f32) -> f32 {
    if !zoom.is_finite() {
        return 1.0;
    }
    steps().into_iter().min_by(|a, b| (a - zoom).abs().total_cmp(&(b - zoom).abs())).unwrap()
}

/// The step after `zoom` up (1) or down (-1); None past the last.
pub fn step(by: i32, zoom: f32) -> Option<f32> {
    let s = steps();
    if by > 0 { s.into_iter().find(|x| *x > zoom + 0.001) } else { s.into_iter().rev().find(|x| *x < zoom - 0.001) }
}

pub const BASE_REM: f32 = 16.0;

pub fn apply(window: &mut gpui::Window, zoom: f32) {
    window.set_rem_size(gpui::px(BASE_REM * zoom));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_and_steps() {
        assert_eq!(snap(1.1), 1.125);
        assert_eq!(snap(0.1), 0.5);
        assert_eq!(snap(9.0), 2.0);
        assert_eq!(snap(f32::NAN), 1.0);
        assert_eq!(step(1, 1.0), Some(1.125));
        assert_eq!(step(-1, 1.0), Some(0.875));
        assert_eq!(step(1, 2.0), None);
        assert_eq!(step(-1, 0.5), None);
        assert_eq!(steps().first(), Some(&0.5));
        assert_eq!(steps().last(), Some(&2.0));
    }
}
