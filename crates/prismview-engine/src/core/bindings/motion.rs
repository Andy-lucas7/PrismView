//! Animações por camada (entrada, contínua, mouse por cima, pressionar) de `LayerNode::motion`.
//! Puro e sem alocação por quadro: o resultado é somado aos deltas de [`LayerFx`].
//! `apps/prismview-studio/src/engine/layerMotion.ts` espelha estas curvas na prévia.

use prism_core::schema::{EnterPreset, LayerMotion, LoopPreset, PointerMotion};

use super::LayerFx;

// docs/motion.tokens.json (conferido em `tokens_match_the_shared_motion_file`).
const DECELERATE: [f32; 4] = [0.05, 0.7, 0.1, 1.0];
const EMPHASIZED: [f32; 4] = [0.2, 0.0, 0.0, 1.0];
const PRESS: [f32; 4] = [0.22, 1.0, 0.36, 1.0];
const ENTER_SCALE: f32 = 0.96;
const HOVER_S: f32 = 0.16; // duration.fast
const PRESS_S: f32 = 0.09; // duration.instant
const RELEASE_S: f32 = 0.16; // duration.fast

/// `cubic-bezier` do CSS: `y` no ponto em que `x(t) = p`.
pub fn bezier([x1, y1, x2, y2]: [f32; 4], p: f32) -> f32 {
    if p <= 0.0 {
        return 0.0;
    }
    if p >= 1.0 {
        return 1.0;
    }
    let at = |a: f32, b: f32, t: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    // Bisseção: x(t) é monótona para x1, x2 em 0..=1.
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..22 {
        let mid = 0.5 * (lo + hi);
        if at(x1, x2, mid) < p {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    at(y1, y2, 0.5 * (lo + hi))
}

/// Soma um delta: deslocamento/rotação somam; escala e desaparecimento compõem.
fn add(fx: &mut LayerFx, offset: [f32; 2], rotation_deg: f32, scale: f32, fade: f32) {
    fx.offset[0] += offset[0];
    fx.offset[1] += offset[1];
    fx.rotation_deg += rotation_deg;
    fx.scale = (1.0 + fx.scale) * (1.0 + scale) - 1.0;
    fx.fade = 1.0 - (1.0 - fx.fade) * (1.0 - fade.clamp(0.0, 1.0));
}

#[derive(Debug)]
pub struct MotionState {
    pub layer_id: String,
    spec: LayerMotion,
    /// Segundos desde o carregamento.
    clock: f64,
    /// Progresso linear 0..=1 de cada interação.
    hover: f32,
    press: f32,
    pub hovered: bool,
    pub pressed: bool,
}

impl MotionState {
    pub fn new(layer_id: String, spec: LayerMotion) -> Self {
        Self { layer_id, spec, clock: 0.0, hover: 0.0, press: 0.0, hovered: false, pressed: false }
    }

    pub fn wants_pointer(&self) -> bool {
        self.spec.hover.is_some() || self.spec.press.is_some()
    }

    fn enter_end(&self) -> f64 {
        self.spec.enter.as_ref().map_or(0.0, |e| f64::from((e.delay_ms.max(0.0) + e.duration_ms.max(1.0)) / 1000.0))
    }

    /// Ainda há quadro novo a produzir.
    pub fn moving(&self) -> bool {
        let target = |on: bool| if on { 1.0 } else { 0.0 };
        self.clock < self.enter_end()
            || self.spec.idle.is_some()
            || (self.spec.hover.is_some() && self.hover != target(self.hovered))
            || (self.spec.press.is_some() && self.press != target(self.pressed))
    }

    /// A entrada ainda não terminou.
    pub fn entering(&self) -> bool {
        self.clock < self.enter_end()
    }

    /// Avança `dt` segundos.
    pub fn advance(&mut self, dt: f32) {
        self.clock += f64::from(dt);
        let step = |v: &mut f32, on: bool, up: f32, down: f32| {
            *v = if on { (*v + dt / up).min(1.0) } else { (*v - dt / down).max(0.0) };
        };
        step(&mut self.hover, self.hovered, HOVER_S, HOVER_S);
        step(&mut self.press, self.pressed, PRESS_S, RELEASE_S);
    }

    /// Termina a entrada de imediato (energia congelada: nada pode ficar invisível).
    pub fn finish(&mut self) {
        self.clock = self.clock.max(self.enter_end());
    }

    pub fn apply(&self, fx: &mut LayerFx) {
        if let Some(e) = &self.spec.enter {
            let p = ((self.clock * 1000.0) as f32 - e.delay_ms.max(0.0)) / e.duration_ms.max(1.0);
            let left = 1.0 - bezier(DECELERATE, p);
            if left > 0.0 {
                let (offset, scale) = match e.preset {
                    EnterPreset::Fade => ([0.0, 0.0], 0.0),
                    EnterPreset::Rise => ([0.0, 24.0], 0.0),
                    EnterPreset::Drop => ([0.0, -24.0], 0.0),
                    EnterPreset::Scale => ([0.0, 0.0], ENTER_SCALE - 1.0),
                    EnterPreset::SlideLeft => ([40.0, 0.0], 0.0),
                    EnterPreset::SlideRight => ([-40.0, 0.0], 0.0),
                };
                add(fx, [offset[0] * left, offset[1] * left], 0.0, scale * left, left);
            }
        }
        let since = self.clock - self.enter_end();
        if let Some(l) = self.spec.idle.as_ref().filter(|_| since > 0.0) {
            let turns = (since / f64::from(l.period_ms.max(200.0) / 1000.0)).fract() as f32;
            let angle = turns * std::f32::consts::TAU;
            let amount = |default: f32| if l.amount.abs() > f32::EPSILON { l.amount } else { default };
            match l.preset {
                LoopPreset::Float => add(fx, [0.0, amount(8.0) * angle.sin()], 0.0, 0.0, 0.0),
                LoopPreset::Breathe => add(fx, [0.0, 0.0], 0.0, amount(0.04) * angle.sin(), 0.0),
                LoopPreset::Pulse => add(fx, [0.0, 0.0], 0.0, 0.0, amount(0.35) * 0.5 * (1.0 - angle.cos())),
                LoopPreset::Swing => add(fx, [0.0, 0.0], amount(4.0) * angle.sin(), 0.0, 0.0),
                LoopPreset::Spin => add(fx, [0.0, 0.0], 360.0 * turns, 0.0, 0.0),
            }
        }
        let mut pointer = |m: &Option<PointerMotion>, w: f32| {
            if let Some(m) = m.as_ref().filter(|_| w > 0.0) {
                add(fx, [0.0, m.offset_y * w], m.rotation_deg * w, (m.scale - 1.0) * w, (1.0 - m.opacity) * w);
            }
        };
        pointer(&self.spec.hover, bezier(EMPHASIZED, self.hover));
        pointer(&self.spec.press, bezier(PRESS, self.press));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prism_core::schema::{EnterMotion, LoopMotion};

    fn fx_of(state: &MotionState) -> LayerFx {
        let mut fx = LayerFx::default();
        state.apply(&mut fx);
        fx
    }

    #[test]
    fn entrance_starts_hidden_and_ends_at_rest() {
        let spec = LayerMotion {
            enter: Some(EnterMotion { preset: EnterPreset::Rise, duration_ms: 400.0, delay_ms: 100.0 }),
            ..LayerMotion::default()
        };
        let mut s = MotionState::new("a".into(), spec);
        assert_eq!(fx_of(&s).fade, 1.0);
        assert_eq!(fx_of(&s).offset, [0.0, 24.0]);
        for _ in 0..40 {
            s.advance(1.0 / 60.0);
        }
        assert!(!s.moving());
        assert_eq!(fx_of(&s), LayerFx::default());
    }

    #[test]
    fn hover_settles_and_returns_without_drift() {
        let spec = LayerMotion {
            hover: Some(PointerMotion { scale: 1.1, ..PointerMotion::default() }),
            ..LayerMotion::default()
        };
        let mut s = MotionState::new("a".into(), spec);
        assert!(!s.moving());
        s.hovered = true;
        for _ in 0..30 {
            s.advance(1.0 / 60.0);
        }
        assert!(!s.moving());
        assert!((fx_of(&s).scale - 0.1).abs() < 1e-5);
        s.hovered = false;
        for _ in 0..30 {
            s.advance(1.0 / 60.0);
        }
        assert_eq!(fx_of(&s), LayerFx::default());
    }

    #[test]
    fn loop_keeps_moving_and_swings_around_zero() {
        let spec = LayerMotion {
            idle: Some(LoopMotion { preset: LoopPreset::Swing, period_ms: 1000.0, amount: 0.0 }),
            ..LayerMotion::default()
        };
        let mut s = MotionState::new("a".into(), spec);
        s.advance(0.25);
        assert!(s.moving());
        assert!((fx_of(&s).rotation_deg - 4.0).abs() < 1e-3);
    }

    #[test]
    fn tokens_match_the_shared_motion_file() {
        let t: serde_json::Value = serde_json::from_str(include_str!("../../../../../docs/motion.tokens.json")).unwrap();
        let curve = |name: &str| -> Vec<f32> { serde_json::from_value(t["easing"][name].clone()).unwrap() };
        assert_eq!(curve("decelerate"), DECELERATE);
        assert_eq!(curve("emphasized"), EMPHASIZED);
        assert_eq!(curve("press"), PRESS);
        assert_eq!(t["scale"]["enter"].as_f64().unwrap() as f32, ENTER_SCALE);
        assert_eq!(t["duration"]["fast"].as_f64().unwrap() as f32 / 1000.0, HOVER_S);
        assert_eq!(t["duration"]["instant"].as_f64().unwrap() as f32 / 1000.0, PRESS_S);
    }
}
