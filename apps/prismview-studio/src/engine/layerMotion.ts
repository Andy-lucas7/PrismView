// Espelho de `crates/prismview-engine/src/core/bindings/{motion,layers}.rs`: a prévia do Estúdio
// usa as mesmas curvas, presets e molas do motor. Mudar um lado exige mudar o outro.
import type { LayerMotion, LayerReaction, LayerReactionTarget, PointerMotion } from "../types/prismBase.ts";
import { TOKENS } from "./motionTokens.gen.ts";

export interface LayerFx {
  x: number;
  y: number;
  rotation: number;
  /** Relativa: efetiva = base × (1 + scale). */
  scale: number;
  /** Fração removida da opacidade. */
  fade: number;
}

export const restFx = (): LayerFx => ({ x: 0, y: 0, rotation: 0, scale: 0, fade: 0 });

const HOVER_S = TOKENS.duration.fast / 1000;
const PRESS_S = TOKENS.duration.instant / 1000;
const RELEASE_S = TOKENS.duration.fast / 1000;

export function bezier([x1, y1, x2, y2]: readonly [number, number, number, number], p: number): number {
  if (p <= 0) return 0;
  if (p >= 1) return 1;
  const at = (a: number, b: number, t: number) => 3 * (1 - t) ** 2 * t * a + 3 * (1 - t) * t * t * b + t ** 3;
  let lo = 0;
  let hi = 1;
  for (let i = 0; i < 22; i++) {
    const mid = (lo + hi) / 2;
    if (at(x1, x2, mid) < p) lo = mid;
    else hi = mid;
  }
  return at(y1, y2, (lo + hi) / 2);
}

function add(fx: LayerFx, x: number, y: number, rotation: number, scale: number, fade: number) {
  fx.x += x;
  fx.y += y;
  fx.rotation += rotation;
  fx.scale = (1 + fx.scale) * (1 + scale) - 1;
  fx.fade = 1 - (1 - fx.fade) * (1 - Math.max(0, Math.min(1, fade)));
}

/** Progresso linear de hover/pressionar depois de `dt` segundos. */
export function pointerStep(value: number, on: boolean, dt: number, kind: "hover" | "press"): number {
  if (on) return Math.min(1, value + dt / (kind === "hover" ? HOVER_S : PRESS_S));
  return Math.max(0, value - dt / (kind === "hover" ? HOVER_S : RELEASE_S));
}

/** Soma em `fx` a animação no instante `clock` (s) com os progressos `hover`/`press` (0..1). */
export function applyMotion(fx: LayerFx, motion: LayerMotion, clock: number, hover: number, press: number) {
  const e = motion.enter;
  let enterEnd = 0;
  if (e) {
    const delay = Math.max(0, e.delayMs);
    const duration = Math.max(1, e.durationMs);
    enterEnd = (delay + duration) / 1000;
    const left = 1 - bezier(TOKENS.easing.decelerate, (clock * 1000 - delay) / duration);
    if (left > 0) {
      const [x, y, s] = {
        FADE: [0, 0, 0],
        RISE: [0, 24, 0],
        DROP: [0, -24, 0],
        SCALE: [0, 0, TOKENS.scale.enter - 1],
        SLIDE_LEFT: [40, 0, 0],
        SLIDE_RIGHT: [-40, 0, 0],
      }[e.preset];
      add(fx, x * left, y * left, 0, s * left, left);
    }
  }
  const l = motion.loop;
  const since = clock - enterEnd;
  if (l && since > 0) {
    const turns = (since / (Math.max(200, l.periodMs) / 1000)) % 1;
    const angle = turns * Math.PI * 2;
    const amount = (def: number) => (l.amount ? l.amount : def);
    if (l.preset === "FLOAT") add(fx, 0, amount(8) * Math.sin(angle), 0, 0, 0);
    else if (l.preset === "BREATHE") add(fx, 0, 0, 0, amount(0.04) * Math.sin(angle), 0);
    else if (l.preset === "PULSE") add(fx, 0, 0, 0, 0, amount(0.35) * 0.5 * (1 - Math.cos(angle)));
    else if (l.preset === "SWING") add(fx, 0, 0, amount(4) * Math.sin(angle), 0, 0);
    else add(fx, 0, 0, 360 * turns, 0, 0);
  }
  const pointer = (m: PointerMotion | undefined, w: number) => {
    if (m && w > 0) add(fx, 0, m.offsetY * w, m.rotationDeg * w, (m.scale - 1) * w, (1 - m.opacity) * w);
  };
  pointer(motion.hover, bezier(TOKENS.easing.emphasized, hover));
  pointer(motion.press, bezier(TOKENS.easing.press, press));
}

export const REACTION_DEFAULT_STRENGTH: Record<LayerReactionTarget, number> = {
  OFFSET_X: 24,
  OFFSET_Y: 24,
  ROTATE: 12,
  SCALE_PULSE: 0.12,
  OPACITY: -0.5,
  GLASS_BLUR: 18,
  GLASS_REFRACTION: 24,
  GLASS_DISPERSION: 0.006,
  GLASS_SPECULAR: 0.8,
  GLASS_RIM: 0.6,
  GLASS_FROST: 0.3,
};

/** Mola do motor (`spring_alpha` + `spring_step`). */
export function springStep(value: number, target: number, smoothing: number, dt: number): number {
  const k = smoothing > 0 ? smoothing : 0.18;
  const next = value + (target - value) * (1 - Math.exp(-Math.max(0.02, Math.min(0.45, k)) * 60 * dt));
  return Math.abs(target - next) < 1e-4 ? target : next;
}

/** Soma uma reação já suavizada (`weight`). Alvos de vidro e opacidade só aparecem no desktop/`fade`. */
export function applyReaction(fx: LayerFx, r: LayerReaction, weight: number) {
  const v = weight * (r.strength || REACTION_DEFAULT_STRENGTH[r.target]) * (r.invert ? -1 : 1);
  if (r.target === "OFFSET_X") fx.x += v;
  else if (r.target === "OFFSET_Y") fx.y += v;
  else if (r.target === "ROTATE") fx.rotation += v;
  else if (r.target === "SCALE_PULSE") fx.scale = (1 + fx.scale) * (1 + v) - 1;
  else if (r.target === "OPACITY" && v < 0) fx.fade = 1 - (1 - fx.fade) * (1 - Math.min(1, -v));
}
