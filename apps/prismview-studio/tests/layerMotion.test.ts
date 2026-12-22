// Mesmos casos de `core/bindings/motion.rs`: a prévia precisa bater com o motor.
import test from "node:test";
import assert from "node:assert/strict";
import { applyMotion, applyReaction, pointerStep, restFx, springStep } from "../src/engine/layerMotion.ts";

test("entrada começa escondida e termina em repouso", () => {
  const motion = { enter: { preset: "RISE" as const, durationMs: 400, delayMs: 100 } };
  const start = restFx();
  applyMotion(start, motion, 0, 0, 0);
  assert.equal(start.fade, 1);
  assert.equal(start.y, 24);
  const end = restFx();
  applyMotion(end, motion, 0.6, 0, 0);
  assert.deepEqual(end, restFx());
});

test("hover chega ao alvo em duration.fast e volta ao repouso", () => {
  let w = 0;
  for (let i = 0; i < 30; i++) w = pointerStep(w, true, 1 / 60, "hover");
  assert.equal(w, 1);
  const fx = restFx();
  applyMotion(fx, { hover: { scale: 1.1, offsetY: 0, rotationDeg: 0, opacity: 1 } }, 1, w, 0);
  assert.ok(Math.abs(fx.scale - 0.1) < 1e-9);
  for (let i = 0; i < 30; i++) w = pointerStep(w, false, 1 / 60, "hover");
  assert.equal(w, 0);
});

test("balanço usa 4° por padrão no quarto do período", () => {
  const fx = restFx();
  applyMotion(fx, { loop: { preset: "SWING", periodMs: 1000, amount: 0 } }, 0.25, 0, 0);
  assert.ok(Math.abs(fx.rotation - 4) < 1e-6);
});

test("reação segue a mola do motor e usa a força padrão", () => {
  let w = 0;
  for (let i = 0; i < 120; i++) w = springStep(w, 1, 0, 1 / 60);
  assert.equal(w, 1);
  const fx = restFx();
  applyReaction(fx, { id: "r", source: "AUDIO_BASS", target: "ROTATE", strength: 0, smoothing: 0 }, w);
  assert.equal(fx.rotation, 12);
});
