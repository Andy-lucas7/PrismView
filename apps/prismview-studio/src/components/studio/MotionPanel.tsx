// Aba "Animar": entrada, loop, mouse por cima, pressionar e reações a sinais. Os valores valem para
// o motor nativo (`LayerNode::motion` + `scene.bindings`) e para a prévia (`useLayerMotionPreview`).
import React from "react";
import { Play, Plus, Trash2 } from "lucide-react";
import { Select } from "../ui/Controls";
import { InspectorSlider } from "../InspectorControls";
import { REACTION_DEFAULT_STRENGTH } from "../../engine/layerMotion";
import type {
  EnterPreset,
  LayerMotion,
  LayerReaction,
  LayerReactionSource,
  LayerReactionTarget,
  LoopPreset,
  PointerMotion,
  SceneLayer,
} from "../../types/prism";

const ENTER: [EnterPreset, string][] = [
  ["FADE", "Aparecer"],
  ["RISE", "Subir"],
  ["DROP", "Descer"],
  ["SCALE", "Crescer"],
  ["SLIDE_LEFT", "Vir da direita"],
  ["SLIDE_RIGHT", "Vir da esquerda"],
];
const LOOP: [LoopPreset, string, number, string][] = [
  ["FLOAT", "Flutuar", 8, "px"],
  ["BREATHE", "Respirar", 0.04, ""],
  ["PULSE", "Pulsar", 0.35, ""],
  ["SWING", "Balançar", 4, "°"],
  ["SPIN", "Girar", 0, ""],
];
const SOURCES: [LayerReactionSource, string][] = [
  ["AUDIO_BASS", "Graves"],
  ["AUDIO_MID", "Médios"],
  ["AUDIO_TREBLE", "Agudos"],
  ["KEY_PULSE", "Teclado"],
  ["MEDIA_PLAYING", "Música tocando"],
  ["CPU_USAGE", "Uso de CPU"],
  ["CURSOR_X", "Mouse (horizontal)"],
  ["CURSOR_Y", "Mouse (vertical)"],
];
const TARGETS: [LayerReactionTarget, string][] = [
  ["SCALE_PULSE", "Tamanho"],
  ["OFFSET_X", "Posição X"],
  ["OFFSET_Y", "Posição Y"],
  ["ROTATE", "Rotação"],
  ["OPACITY", "Opacidade"],
  ["GLASS_BLUR", "Vidro: desfoque"],
  ["GLASS_REFRACTION", "Vidro: refração"],
  ["GLASS_DISPERSION", "Vidro: dispersão"],
  ["GLASS_SPECULAR", "Vidro: reflexo"],
  ["GLASS_RIM", "Vidro: borda"],
  ["GLASS_FROST", "Vidro: fosco"],
];
const HOVER_DEFAULT: PointerMotion = { scale: 1.03, offsetY: -4, rotationDeg: 0, opacity: 1 };
const PRESS_DEFAULT: PointerMotion = { scale: 0.96, offsetY: 0, rotationDeg: 0, opacity: 1 };

interface Props {
  layers: SceneLayer[];
  onPatch: (fn: (l: SceneLayer) => SceneLayer, commit?: "raw" | "discrete" | "coalesced") => void;
  onReplay: () => void;
  onBeginTx: () => void;
  onCommitTx: () => void;
  onRecordStep: () => void;
  onFlushSave?: () => void;
}

/** Remove chaves vazias: camada sem animação não carrega `motion`. */
function withMotion(l: SceneLayer, patch: Partial<LayerMotion>): SceneLayer {
  const next: LayerMotion = { ...l.motion, ...patch };
  (Object.keys(next) as (keyof LayerMotion)[]).forEach((k) => next[k] === undefined && delete next[k]);
  return { ...l, motion: Object.keys(next).length ? next : undefined };
}

export const MotionPanel: React.FC<Props> = ({ layers, onPatch, onReplay, ...tx }) => {
  const first = layers[0];
  if (!first) {
    return <p className="p-6 text-center text-xs text-[#A1A1AA]">Selecione uma camada para animar.</p>;
  }
  const motion = first.motion ?? {};
  const set = (patch: Partial<LayerMotion>) => onPatch((l) => withMotion(l, patch), "discrete");
  const tune = <K extends keyof LayerMotion>(key: K, patch: Partial<NonNullable<LayerMotion[K]>>) =>
    onPatch((l) => {
      const cur = l.motion?.[key] ?? motion[key];
      return cur ? withMotion(l, { [key]: { ...cur, ...patch } }) : l;
    });
  const slider = (label: string, value: number, min: number, max: number, step: number, onChange: (v: number) => void, unit = "") => (
    <InspectorSlider label={label} value={value} min={min} max={max} step={step} unit={unit} onChange={onChange} {...tx} />
  );
  const heading = (title: string) => (
    <span className="block text-[11px] font-medium uppercase tracking-wider text-[#A1A1AA]">{title}</span>
  );
  const pointer = (key: "hover" | "press", title: string, fallback: PointerMotion) => {
    const m = motion[key];
    return (
      <section className="space-y-2 pt-3 border-t border-white/10">
        <label className="flex items-center justify-between gap-2">
          {heading(title)}
          <input type="checkbox" checked={Boolean(m)} onChange={(e) => set({ [key]: e.target.checked ? fallback : undefined })} />
        </label>
        {m && (
          <>
            {slider("Escala", m.scale, 0.5, 1.5, 0.01, (v) => tune(key, { scale: v }))}
            {slider("Deslocar para baixo", m.offsetY, -40, 40, 1, (v) => tune(key, { offsetY: v }), "px")}
            {slider("Girar", m.rotationDeg, -30, 30, 1, (v) => tune(key, { rotationDeg: v }), "°")}
            {slider("Opacidade", m.opacity, 0, 1, 0.05, (v) => tune(key, { opacity: v }))}
          </>
        )}
      </section>
    );
  };
  const reactions = first.reactions ?? [];
  const setReactions = (fn: (list: LayerReaction[]) => LayerReaction[], commit: "raw" | "discrete" = "discrete") => {
    const next = fn(reactions);
    onPatch((l) => ({ ...l, reactions: next.length ? next : undefined }), commit);
  };
  const tuneReaction = (i: number, patch: Partial<LayerReaction>, commit: "raw" | "discrete" = "raw") =>
    setReactions((list) => list.map((r, j) => (j === i ? { ...r, ...patch } : r)), commit);
  const loop = motion.loop;
  const loopInfo = LOOP.find(([p]) => p === loop?.preset) ?? LOOP[0];

  return (
    <div className="flex-1 overflow-y-auto p-4 space-y-3">
      <button type="button" onClick={onReplay} className="prism-pill-idle w-full py-1.5 rounded-xl text-[11px] flex items-center justify-center gap-1.5">
        <Play className="w-3 h-3" /> Repetir entrada
      </button>

      <section className="space-y-2">
        {heading("Entrada")}
        <Select
          aria-label="Animação de entrada"
          value={motion.enter?.preset ?? ""}
          onChange={(e) => {
            const preset = e.target.value as EnterPreset | "";
            set({ enter: preset ? { durationMs: 420, delayMs: 0, ...motion.enter, preset } : undefined });
            onReplay();
          }}
        >
          <option value="">Nenhuma</option>
          {ENTER.map(([v, label]) => (
            <option key={v} value={v}>{label}</option>
          ))}
        </Select>
        {motion.enter && (
          <>
            {slider("Duração", motion.enter.durationMs, 90, 2000, 10, (v) => tune("enter", { durationMs: v }), "ms")}
            {slider("Atraso", motion.enter.delayMs, 0, 3000, 30, (v) => tune("enter", { delayMs: v }), "ms")}
          </>
        )}
      </section>

      <section className="space-y-2 pt-3 border-t border-white/10">
        {heading("Contínua")}
        <Select
          aria-label="Animação contínua"
          value={loop?.preset ?? ""}
          onChange={(e) => {
            const preset = e.target.value as LoopPreset | "";
            set({ loop: preset ? { periodMs: loop?.periodMs ?? 4000, preset, amount: 0 } : undefined });
          }}
        >
          <option value="">Nenhuma</option>
          {LOOP.map(([v, label]) => (
            <option key={v} value={v}>{label}</option>
          ))}
        </Select>
        {loop && (
          <>
            {slider("Período", loop.periodMs, 500, 20000, 100, (v) => tune("loop", { periodMs: v }), "ms")}
            {loopInfo[2] > 0 &&
              slider("Intensidade", loop.amount || loopInfo[2], 0, loopInfo[2] * 5, loopInfo[2] / 4, (v) => tune("loop", { amount: v }), loopInfo[3])}
            <p className="text-[10px] text-[#A1A1AA]">Enquanto roda, o desktop redesenha na taxa do monitor.</p>
          </>
        )}
      </section>

      {pointer("hover", "Mouse por cima", HOVER_DEFAULT)}
      {pointer("press", "Ao pressionar", PRESS_DEFAULT)}

      <section className="space-y-2 pt-3 border-t border-white/10">
        <div className="flex items-center justify-between">
          {heading("Reações")}
          <button
            type="button"
            aria-label="Adicionar reação"
            title="Adicionar reação"
            onClick={() =>
              setReactions((list) => [
                ...list,
                { id: `r${Date.now().toString(36)}`, source: "AUDIO_BASS", target: "SCALE_PULSE", strength: 0.12, smoothing: 0.18 },
              ])
            }
            className="p-1 rounded-lg bg-white/5 text-[#A1A1AA] hover:text-white"
          >
            <Plus className="w-3.5 h-3.5" />
          </button>
        </div>
        {reactions.map((r, i) => {
          const def = REACTION_DEFAULT_STRENGTH[r.target];
          const span = Math.abs(def) * 5;
          return (
            <div key={r.id} className="space-y-2 rounded-xl bg-black/40 border border-white/10 p-2">
              <div className="grid grid-cols-[1fr_1fr_auto] gap-1.5 items-center">
                <Select aria-label="Sinal" value={r.source} onChange={(e) => tuneReaction(i, { source: e.target.value as LayerReactionSource }, "discrete")}>
                  {SOURCES.map(([v, label]) => (
                    <option key={v} value={v}>{label}</option>
                  ))}
                </Select>
                <Select
                  aria-label="Efeito"
                  value={r.target}
                  onChange={(e) => {
                    const target = e.target.value as LayerReactionTarget;
                    tuneReaction(i, { target, strength: REACTION_DEFAULT_STRENGTH[target] }, "discrete");
                  }}
                >
                  {TARGETS.map(([v, label]) => (
                    <option key={v} value={v}>{label}</option>
                  ))}
                </Select>
                <button
                  type="button"
                  aria-label="Remover reação"
                  title="Remover reação"
                  onClick={() => setReactions((list) => list.filter((_, j) => j !== i))}
                  className="p-1 rounded-lg text-[#A1A1AA] hover:text-white"
                >
                  <Trash2 className="w-3.5 h-3.5" />
                </button>
              </div>
              {slider("Força", r.strength || def, -span, span, Math.abs(def) / 10, (v) => tuneReaction(i, { strength: v }))}
              {slider("Suavização", r.smoothing || 0.18, 0.02, 0.45, 0.01, (v) => tuneReaction(i, { smoothing: v }))}
              {(r.target.startsWith("GLASS_") || (r.target === "OPACITY" && (r.strength || def) > 0)) && (
                <p className="text-[10px] text-[#A1A1AA]">Este efeito aparece só no desktop, não na prévia.</p>
              )}
            </div>
          );
        })}
      </section>
    </div>
  );
};
