use crate::settings::Settings;
use std::collections::VecDeque;
const STEP: f64 = 1.0 / 60.0;
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}
#[derive(Clone, Debug, PartialEq)]
pub enum DrawCommand {
    Line {
        from: Point,
        to: Point,
        width: f32,
        color: Color,
    },
    Rect {
        center: Point,
        size: f32,
        color: Color,
    },
    Flower {
        center: Point,
        size: f32,
        rotation: f32,
        color: Color,
    },
}
#[derive(Clone, Copy)]
struct Sample {
    point: Point,
    born: f64,
}
#[derive(Clone, Copy)]
struct Particle {
    point: Point,
    born: f64,
    vx: f32,
    vy: f32,
    rotation: f32,
    spin: f32,
    phase: f32,
    scale: f32,
    lifetime: f64,
}
pub struct Engine {
    samples: VecDeque<Sample>,
    particles: VecDeque<Particle>,
    head: Option<Sample>,
    last: Option<Point>,
    clock: f64,
    accumulator: f64,
    rng: u64,
    palette: Vec<Color>,
    colors: Vec<String>,
    flower_anchor: Option<Point>,
    sakura_active: bool,
}
impl Engine {
    pub fn new() -> Self {
        Self {
            samples: VecDeque::with_capacity(64),
            particles: VecDeque::with_capacity(64),
            head: None,
            last: None,
            clock: 0.0,
            accumulator: 0.0,
            rng: 0x8a5c7d3921e4b603,
            palette: Vec::new(),
            colors: Vec::new(),
            flower_anchor: None,
            sakura_active: false,
        }
    }
    pub fn reset(&mut self) {
        *self = Self::new();
    }
    pub fn tick(&mut self, point: Point, dt: f32, s: &Settings) -> bool {
        if self.sakura_active != s.sakura_trail_enabled {
            self.sakura_active = s.sakura_trail_enabled;
            self.particles.clear();
            self.flower_anchor = None;
        }
        if self.colors != s.gradient_colors {
            self.colors = s.gradient_colors.clone();
            self.palette = self.colors.iter().filter_map(|c| parse_hex(c)).collect();
        }
        if !point.x.is_finite() || !point.y.is_finite() {
            return false;
        }
        let Some(previous) = self.last else {
            self.last = Some(point);
            self.emit(point, self.clock, s);
            self.head = Some(Sample {
                point,
                born: self.clock,
            });
            return true;
        };
        let moved = distance(previous, point) > 0.0001;
        let had = self.visible();
        self.last = Some(point);
        if !had {
            if !moved {
                return false;
            }
            self.accumulator = 0.0;
            self.flower_anchor = None;
            self.emit(point, self.clock, s);
            self.head = Some(Sample {
                point,
                born: self.clock,
            });
            return true;
        }
        let elapsed = if !dt.is_finite() || dt < 0.0 {
            0.0
        } else if dt > 0.25 {
            STEP
        } else {
            (dt as f64).min(0.1)
        };
        let start = self.clock;
        self.clock += elapsed;
        let first = STEP - self.accumulator;
        let total = self.accumulator + elapsed;
        let count = ((total + 1e-10) / STEP).floor() as usize;
        self.accumulator = (total - count as f64 * STEP).max(0.0);
        if moved {
            for i in 0..count {
                let offset = (first + i as f64 * STEP).min(elapsed);
                let t = if elapsed > 0.0 {
                    (offset / elapsed) as f32
                } else {
                    1.0
                };
                self.emit(lerp(previous, point, t), start + offset, s);
            }
            self.head = Some(Sample {
                point,
                born: self.clock,
            });
        }
        let life = s.trail_length.clamp(1, 512) as f64 * STEP;
        while self
            .samples
            .front()
            .is_some_and(|p| self.clock - p.born >= life - 1e-10)
        {
            self.samples.pop_front();
        }
        self.particles.retain(|p| self.clock - p.born < p.lifetime);
        if self
            .head
            .is_some_and(|p| self.clock - p.born >= life - 1e-10)
        {
            self.head = None;
        }
        while self.samples.len() > s.trail_length.clamp(1, 512) + 1 {
            self.samples.pop_front();
        }
        while self.particles.len() > s.trail_length.clamp(1, 512) * 2 {
            self.particles.pop_front();
        }
        had || self.visible()
    }
    fn visible(&self) -> bool {
        !self.samples.is_empty() || self.head.is_some() || !self.particles.is_empty()
    }
    fn random(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        (x >> 40) as f32 / 16777215.0
    }
    fn emit(&mut self, point: Point, born: f64, s: &Settings) {
        self.samples.push_back(Sample { point, born });
        if s.sakura_trail_enabled {
            let Some(mut anchor) = self.flower_anchor else {
                self.flower_anchor = Some(point);
                self.add_flower(point, born, s);
                return;
            };
            let spacing = (s.trail_width * 0.95).clamp(5.0, 14.0);
            for _ in 0..6 {
                let length = distance(anchor, point).sqrt();
                if length < spacing {
                    break;
                }
                anchor = lerp(anchor, point, spacing / length);
                let jitter = (s.trail_width * 0.22).max(1.2);
                let position = Point {
                    x: anchor.x + (self.random() - 0.5) * jitter * 2.0,
                    y: anchor.y + (self.random() - 0.5) * jitter * 2.0,
                };
                self.add_flower(position, born, s);
            }
            self.flower_anchor = Some(anchor);
        }
    }
    fn add_flower(&mut self, point: Point, born: f64, s: &Settings) {
        let p = Particle {
            point,
            born,
            vx: (self.random() - 0.5) * 15.0,
            vy: (self.random() - 0.5) * 14.0,
            rotation: self.random() * std::f32::consts::TAU,
            spin: (self.random() - 0.5) * 3.0,
            phase: self.random() * std::f32::consts::TAU,
            scale: 0.85 + self.random() * 0.35,
            lifetime: (34.0 + self.random() as f64 * 24.0) / 60.0,
        };
        self.particles.push_back(p);
        while self.particles.len() > s.trail_length.clamp(1, 512) * 2 {
            self.particles.pop_front();
        }
    }
    fn path_len(&self) -> usize {
        self.samples.len()
            + usize::from(self.head.is_some_and(|h| {
                self.samples
                    .back()
                    .is_none_or(|p| distance(p.point, h.point) > 0.0001)
            }))
    }
    fn sample(&self, index: usize) -> Sample {
        self.samples
            .get(index)
            .copied()
            .unwrap_or_else(|| self.head.unwrap())
    }
    fn remaining(&self, born: f64, life: f64) -> f32 {
        (1.0 - (self.clock - born) / life).clamp(0.0, 1.0) as f32
    }
    pub fn draw_commands(&self, s: &Settings, out: &mut Vec<DrawCommand>) {
        out.clear();
        if !self.visible() || s.alpha == 0 {
            return;
        }
        let life = s.trail_length.clamp(1, 512) as f64 * STEP;
        let width = if s.trail_width.is_finite() {
            s.trail_width.clamp(0.5, 128.0)
        } else {
            8.0
        };
        for layer in 0..5 {
            if s.sakura_trail_enabled && layer != 4 {
                continue;
            }
            if layer < 3 && !s.glow_enabled || layer == 3 && !s.outline_enabled {
                continue;
            }
            if s.sakura_trail_enabled {
                for p in &self.particles {
                    let age = (self.clock - p.born) as f32;
                    let remain = self.remaining(p.born, p.lifetime);
                    let center = Point {
                        x: p.point.x + p.vx * age + (p.phase + age * 2.4).sin() * age * 2.0,
                        y: p.point.y + p.vy * age,
                    };
                    let color = Color {
                        r: 1.0,
                        g: 0.64,
                        b: 0.78,
                        a: s.alpha as f32 / 255.0 * remain.powf(1.35),
                    };
                    let (size, color) = layer_style(
                        layer,
                        (width * 1.9).max(10.0)
                            * 1.45
                            * p.scale
                            * (0.38 + 0.62 * remain.powf(0.85)),
                        color,
                        s,
                    );
                    if color.a > 0.001 {
                        out.push(DrawCommand::Flower {
                            center,
                            size,
                            rotation: p.rotation + p.spin * age,
                            color,
                        });
                    }
                }
                continue;
            }
            let n = self.path_len();
            if n == 0 {
                continue;
            }
            if s.pixel_trail_enabled {
                for i in 0..n {
                    let p = self.sample(i);
                    let r = self.remaining(p.born, life);
                    let c = self.color(s, r);
                    let (size, color) =
                        layer_style(layer, width * 1.5 * r + (width * 0.7).max(2.0), c, s);
                    if color.a > 0.001 {
                        out.push(DrawCommand::Rect {
                            center: p.point,
                            size,
                            color,
                        });
                    }
                }
                continue;
            }
            if n == 1 {
                continue;
            }
            for i in 0..n - 1 {
                let p0 = self.sample(i.saturating_sub(1));
                let p1 = self.sample(i);
                let p2 = self.sample(i + 1);
                let p3 = self.sample((i + 2).min(n - 1));
                let steps = if distance(p1.point, p2.point) > 1.0 {
                    3
                } else {
                    1
                };
                for step in 0..steps {
                    let a = step as f32 / steps as f32;
                    let b = (step + 1) as f32 / steps as f32;
                    let r =
                        self.remaining(p1.born + (p2.born - p1.born) * (a + b) as f64 * 0.5, life);
                    let (size, color) = layer_style(layer, width * r + 2.0, self.color(s, r), s);
                    if color.a > 0.001 {
                        out.push(DrawCommand::Line {
                            from: curve(p0.point, p1.point, p2.point, p3.point, a),
                            to: curve(p0.point, p1.point, p2.point, p3.point, b),
                            width: size,
                            color,
                        });
                    }
                }
            }
        }
    }
    fn color(&self, s: &Settings, r: f32) -> Color {
        let mut c = if s.rgb_trail_enabled {
            hsv((self.clock as f32 * 1.2 + 1.0 - r).rem_euclid(1.0))
        } else {
            gradient(&self.palette, 1.0 - r)
        };
        c.a *= s.alpha as f32 / 255.0;
        if s.fade_enabled {
            c.a *= r.powf(1.5)
        }
        c
    }
}
fn layer_style(layer: usize, size: f32, c: Color, s: &Settings) -> (f32, Color) {
    if layer < 3 {
        let mut g = if s.rgb_trail_enabled {
            c
        } else {
            parse_hex(&s.glow_color).unwrap_or(c)
        };
        g.a = c.a * [0.12, 0.18, 0.25][layer];
        (size * [4.0, 2.5, 1.5][layer], g)
    } else if layer == 3 {
        let mut o = parse_hex(&s.outline_color).unwrap_or(c);
        o.a = c.a;
        (size + 4.0, o)
    } else {
        (size, c)
    }
}
fn distance(a: Point, b: Point) -> f32 {
    (a.x - b.x).powi(2) + (a.y - b.y).powi(2)
}
fn lerp(a: Point, b: Point, t: f32) -> Point {
    Point {
        x: a.x + (b.x - a.x) * t,
        y: a.y + (b.y - a.y) * t,
    }
}
fn curve(p0: Point, p1: Point, p2: Point, p3: Point, t: f32) -> Point {
    let c = |a: f32, b: f32, c: f32, d: f32| {
        0.5 * (2.0 * b
            + (-a + c) * t
            + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t
            + (-a + 3.0 * b - 3.0 * c + d) * t * t * t)
    };
    Point {
        x: c(p0.x, p1.x, p2.x, p3.x),
        y: c(p0.y, p1.y, p2.y, p3.y),
    }
}
pub fn parse_hex(s: &str) -> Option<Color> {
    let h = s.trim().strip_prefix('#')?;
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let c = |i| {
        u8::from_str_radix(&h[i..i + 2], 16)
            .ok()
            .map(|v| v as f32 / 255.0)
    };
    Some(Color {
        r: c(0)?,
        g: c(2)?,
        b: c(4)?,
        a: 1.0,
    })
}
fn gradient(colors: &[Color], t: f32) -> Color {
    if colors.is_empty() {
        return Color {
            r: 0.2,
            g: 0.6,
            b: 1.0,
            a: 1.0,
        };
    }
    let pos = t.clamp(0.0, 1.0) * (colors.len() - 1) as f32;
    let i = (pos as usize).min(colors.len() - 1);
    let a = colors[i];
    let b = colors[(i + 1).min(colors.len() - 1)];
    let f = pos - i as f32;
    Color {
        r: a.r + (b.r - a.r) * f,
        g: a.g + (b.g - a.g) * f,
        b: a.b + (b.b - a.b) * f,
        a: 1.0,
    }
}
fn hsv(h: f32) -> Color {
    let h = h * 6.0;
    let f = h - h.floor();
    let (r, g, b) = match h as usize % 6 {
        0 => (1.0, f, 0.0),
        1 => (1.0 - f, 1.0, 0.0),
        2 => (0.0, 1.0, f),
        3 => (0.0, 1.0 - f, 1.0),
        4 => (f, 0.0, 1.0),
        _ => (1.0, 0.0, 1.0 - f),
    };
    Color { r, g, b, a: 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn moving(fps: usize, s: &Settings) -> Engine {
        let mut e = Engine::new();
        e.tick(Point::default(), 0.0, s);
        for i in 1..=fps * 2 {
            e.tick(
                Point {
                    x: i as f32 / fps as f32 * 600.0,
                    y: 25.0,
                },
                1.0 / fps as f32,
                s,
            );
        }
        e
    }
    #[test]
    fn length_is_independent_of_refresh_rate() {
        let s = Settings::default();
        let a = moving(60, &s);
        let b = moving(144, &s);
        assert!(a.samples.len().abs_diff(b.samples.len()) <= 1);
        assert!((a.clock - b.clock).abs() < 0.0001);
        assert!(
            (a.samples.front().unwrap().point.x - b.samples.front().unwrap().point.x).abs() < 12.0
        );
    }
    #[test]
    fn high_refresh_head_updates_between_samples() {
        let s = Settings::default();
        let mut e = Engine::new();
        e.tick(Point::default(), 0.0, &s);
        e.tick(Point { x: 8.0, y: 3.0 }, 1.0 / 240.0, &s);
        assert_eq!(e.samples.len(), 1);
        let mut c = Vec::new();
        e.draw_commands(&s, &mut c);
        assert!(
            c.iter()
                .any(|c| matches!(c,DrawCommand::Line{to,..}if (to.x-8.0).abs()<0.001))
        );
    }
    #[test]
    fn idle_clears_once_then_sleeps() {
        let s = Settings::default();
        let mut e = moving(60, &s);
        let p = e.last.unwrap();
        let mut clear = false;
        for _ in 0..120 {
            let changed = e.tick(p, 1.0 / 60.0, &s);
            clear |= changed && !e.visible();
        }
        assert!(clear);
        assert!(!e.tick(p, 1.0 / 60.0, &s));
        let mut c = Vec::new();
        e.draw_commands(&s, &mut c);
        assert!(c.is_empty());
    }
    #[test]
    fn all_modes_have_valid_geometry_and_alpha() {
        for mode in 0..3 {
            let s = Settings {
                pixel_trail_enabled: mode == 1,
                sakura_trail_enabled: mode == 2,
                alpha: 128,
                glow_enabled: true,
                outline_enabled: true,
                ..Settings::default()
            };
            let e = moving(144, &s);
            let mut c = Vec::new();
            e.draw_commands(&s, &mut c);
            assert!(!c.is_empty());
            for c in c {
                let (size, color) = match c {
                    DrawCommand::Line { width, color, .. } => (width, color),
                    DrawCommand::Rect { size, color, .. }
                    | DrawCommand::Flower { size, color, .. } => (size, color),
                };
                assert!(size.is_finite() && size > 0.0);
                assert!(color.a >= 0.0 && color.a <= 128.0 / 255.0 + 0.0001);
            }
        }
    }
    #[test]
    fn gradient_head_matches_python_first_stop() {
        let s = Settings {
            gradient_colors: vec!["#ff0000".into(), "#0000ff".into()],
            ..Settings::default()
        };
        let e = moving(60, &s);
        let c = e.color(&s, 1.0);
        assert_eq!((c.r, c.g, c.b), (1.0, 0.0, 0.0));
    }
    #[test]
    fn invalid_input_is_rejected_and_history_bounded() {
        let s = Settings::default();
        let mut e = Engine::new();
        assert!(!e.tick(
            Point {
                x: f32::NAN,
                y: 0.0
            },
            0.0,
            &s
        ));
        for i in 0..10000 {
            e.tick(
                Point {
                    x: i as f32,
                    y: 0.0,
                },
                1.0 / 144.0,
                &s,
            );
        }
        assert!(e.samples.len() <= s.trail_length + 1);
        assert!(e.particles.is_empty());
    }
}
