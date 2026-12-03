//! Autonomous preview motion. Desktop pointer input never enters this engine.
use eframe::egui::Vec2;

#[derive(Default)]
pub struct PreviewMotion {
    phase: f64,
    size: Vec2,
}

impl PreviewMotion {
    pub fn advance(&mut self, size: Vec2, dt: f32) -> (Vec2, bool) {
        self.phase =
            (self.phase + dt.clamp(0.0, 0.05) as f64 * 0.92) % (std::f64::consts::TAU * 100.0);
        let resized = self.size != size;
        self.size = size;
        let phase = self.phase as f32;
        (
            Vec2::new(
                size.x * (0.5 + 0.34 * phase.sin()),
                size.y * (0.5 + 0.30 * (phase * 2.0).sin()),
            ),
            resized,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trajectory_is_time_based_and_stays_inside_preview() {
        for hz in [60, 144, 240] {
            let mut motion = PreviewMotion::default();
            let size = Vec2::new(800.0, 112.0);
            for _ in 0..hz * 10 {
                let (p, _) = motion.advance(size, 1.0 / hz as f32);
                assert!(p.is_finite());
                assert!(p.x > 100.0 && p.x < 700.0 && p.y > 20.0 && p.y < 92.0);
            }
            let (p, _) = motion.advance(size, 0.0);
            let expected = Vec2::new(
                size.x * (0.5 + 0.34 * 9.2_f32.sin()),
                size.y * (0.5 + 0.30 * 18.4_f32.sin()),
            );
            assert!((p - expected).length() < 0.02);
        }
    }
    #[test]
    fn resize_is_reported_once_without_restarting_the_demo() {
        let mut motion = PreviewMotion::default();
        assert!(motion.advance(Vec2::new(800.0, 112.0), 0.016).1);
        assert!(!motion.advance(Vec2::new(800.0, 112.0), 0.016).1);
        let phase = motion.phase;
        assert!(motion.advance(Vec2::new(400.0, 100.0), 0.016).1);
        assert!(motion.phase > phase);
    }
}
