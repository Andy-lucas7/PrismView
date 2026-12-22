import { useEffect, useRef, type MutableRefObject, type RefObject } from "react";
import { applyMotion, applyReaction, pointerStep, restFx, springStep } from "../engine/layerMotion.ts";
import type { LiveTelemetry, ReactiveSignal, SceneLayer } from "../types/prismBase.ts";

const VARS = ["--mx", "--my", "--mr", "--ms", "--mo"] as const;

interface Options {
  /** Aba "Animar" ou modo de teste: fora disso as camadas ficam em repouso. */
  active: boolean;
  /** Muda para repetir a entrada. */
  replayKey: number;
  layers: SceneLayer[];
  elements: MutableRefObject<Map<string, HTMLDivElement>>;
  rootRef: RefObject<HTMLElement | null>;
  containerScale: number;
  reactiveSignalRef?: RefObject<ReactiveSignal>;
  telemetry: LiveTelemetry;
}

function animated(layers: SceneLayer[], out: SceneLayer[] = []): SceneLayer[] {
  for (const l of layers) {
    if (l.motion || l.reactions?.length) out.push(l);
    if (l.children) animated(l.children, out);
  }
  return out;
}

/** Aplica as animações por variáveis CSS (sem re-render por quadro). */
export function useLayerMotionPreview({
  active,
  replayKey,
  layers,
  elements,
  rootRef,
  containerScale,
  reactiveSignalRef,
  telemetry,
}: Options) {
  // Telemetria muda a cada ~1,5 s: por ref, para não reiniciar a entrada.
  const telemetryRef = useRef(telemetry);
  telemetryRef.current = telemetry;
  // Início da entrada: só muda ao ligar a prévia ou pedir de novo (editar uma camada não repete).
  const startRef = useRef(0);
  useEffect(() => {
    startRef.current = performance.now();
  }, [active, replayKey]);
  useEffect(() => {
    const list = active ? animated(layers) : [];
    if (!list.length) return;
    const state = list.map((l) => ({ hover: 0, press: 0, weights: (l.reactions ?? []).map(() => 0) }));
    const cursor = { x: 0, y: 0 };
    const onMove = (e: PointerEvent) => {
      const r = rootRef.current?.getBoundingClientRect();
      if (!r?.width || !r.height) return;
      cursor.x = Math.max(-1, Math.min(1, ((e.clientX - r.left) / r.width) * 2 - 1));
      cursor.y = Math.max(-1, Math.min(1, ((e.clientY - r.top) / r.height) * 2 - 1));
    };
    window.addEventListener("pointermove", onMove);
    let raf = 0;
    let last = performance.now();
    const signal = (source: string): number => {
      const s = reactiveSignalRef?.current;
      if (source === "AUDIO_BASS") return s?.bass ?? 0;
      if (source === "AUDIO_MID") return s?.mid ?? 0;
      if (source === "AUDIO_TREBLE") return s?.treble ?? 0;
      if (source === "KEY_PULSE") return s?.key_pulse ?? 0;
      if (source === "MEDIA_PLAYING") return telemetryRef.current.media.playing ? 1 : 0;
      if (source === "CPU_USAGE") return telemetryRef.current.cpu_percent / 100;
      return source === "CURSOR_X" ? cursor.x : cursor.y;
    };
    const frame = (now: number) => {
      const dt = Math.min(0.05, Math.max(0, (now - last) / 1000));
      last = now;
      const clock = (now - startRef.current) / 1000;
      list.forEach((layer, i) => {
        const el = elements.current.get(layer.id);
        if (!el) return;
        const st = state[i];
        const fx = restFx();
        if (layer.motion) {
          st.hover = pointerStep(st.hover, el.matches(":hover"), dt, "hover");
          st.press = pointerStep(st.press, el.matches(":active"), dt, "press");
          applyMotion(fx, layer.motion, clock, st.hover, st.press);
        }
        layer.reactions?.forEach((r, j) => {
          st.weights[j] = springStep(st.weights[j], signal(r.source), r.smoothing, dt);
          applyReaction(fx, r, st.weights[j]);
        });
        el.style.setProperty("--mx", `${fx.x * containerScale}px`);
        el.style.setProperty("--my", `${fx.y * containerScale}px`);
        el.style.setProperty("--mr", `${fx.rotation}deg`);
        el.style.setProperty("--ms", `${1 + fx.scale}`);
        el.style.setProperty("--mo", `${1 - fx.fade}`);
      });
      raf = requestAnimationFrame(frame);
    };
    raf = requestAnimationFrame(frame);
    return () => {
      cancelAnimationFrame(raf);
      window.removeEventListener("pointermove", onMove);
      for (const layer of list) {
        const el = elements.current.get(layer.id);
        VARS.forEach((v) => el?.style.removeProperty(v));
      }
    };
  }, [active, replayKey, layers, elements, rootRef, containerScale, reactiveSignalRef]);
}
