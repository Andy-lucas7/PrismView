// Controles de forma, anel de progresso, gradiente e contorno (aba "Camada").
import React from "react";
import { ColorInput } from "../ui/Controls";
import { InspectorSlider } from "../InspectorControls";
import type { SceneLayer, ShapeStyle } from "../../types/prism";

interface Props {
  layer: SceneLayer;
  onPatch: (fn: (l: SceneLayer) => SceneLayer, commit?: "raw" | "discrete" | "coalesced") => void;
  onBeginTx: () => void;
  onCommitTx: () => void;
  onRecordStep: () => void;
  onFlushSave?: () => void;
}

const row = "flex items-center justify-between frosted-chrome-card px-3 py-2";
const pill = (on: boolean) => `py-1.5 rounded-xl text-[11px] ${on ? "prism-pill-active" : "prism-pill-idle"}`;

export const StyleControls: React.FC<Props> = ({ layer, onPatch, ...tx }) => {
  const color = (label: string, value: string, onChange: (v: string) => void) => (
    <div className={row}>
      <span className="text-xs text-[#A1A1AA]">{label}</span>
      <ColorInput aria-label={label} value={value} onChange={(e) => onChange(e.target.value)} />
    </div>
  );
  const slider = (label: string, value: number, min: number, max: number, step: number, onChange: (v: number) => void, unit = "px") => (
    <InspectorSlider label={label} value={value} min={min} max={max} step={step} unit={unit} onChange={onChange} {...tx} />
  );
  const check = (label: string, on: boolean, onChange: (v: boolean) => void) => (
    <label className={row}>
      <span className="text-xs text-[#A1A1AA]">{label}</span>
      <input type="checkbox" checked={on} onChange={(e) => onChange(e.target.checked)} />
    </label>
  );

  /** Gradiente e contorno: mesmos campos em texto e forma. */
  const paint = (
    v: { color2?: string; gradientAngle?: number; strokeWidth?: number; strokeColor?: string },
    set: (patch: Partial<ShapeStyle>, commit?: "raw" | "discrete" | "coalesced") => void
  ) => (
    <>
      {check("Gradiente", Boolean(v.color2), (on) => set({ color2: on ? "#7DD3FC" : undefined }, "discrete"))}
      {v.color2 && (
        <>
          {color("Segunda cor", v.color2, (c) => set({ color2: c }, "coalesced"))}
          {slider("Ângulo", v.gradientAngle ?? 90, 0, 360, 5, (n) => set({ gradientAngle: n }), "°")}
        </>
      )}
      {slider("Contorno", v.strokeWidth ?? 0, 0, 16, 0.5, (n) => set({ strokeWidth: n }))}
      {(v.strokeWidth ?? 0) > 0 && color("Cor do contorno", v.strokeColor ?? "#000000", (c) => set({ strokeColor: c }, "coalesced"))}
    </>
  );

  if (layer.kind === "SHAPE" && layer.shape) {
    const s = layer.shape;
    const set = (patch: Partial<ShapeStyle>, commit: "raw" | "discrete" | "coalesced" = "raw") =>
      onPatch((l) => (l.shape ? { ...l, shape: { ...l.shape, ...patch } } : l), commit);
    return (
      <div className="space-y-2">
        <div className="grid grid-cols-4 gap-1.5">
          {(
            [
              ["RECT", "Retângulo"],
              ["CIRCLE", "Círculo"],
              ["LINE", "Linha"],
              ["SPECTRUM", "Áudio"],
            ] as const
          ).map(([type, label]) => (
            <button
              key={type}
              type="button"
              className={pill(s.type === type)}
              onClick={() => {
                set({ type }, "discrete");
                if (type === "LINE") onPatch((l) => ({ ...l, height: 4 }), "raw");
                if (type === "SPECTRUM") onPatch((l) => ({ ...l, width: 420, height: 140 }), "raw");
              }}
            >
              {label}
            </button>
          ))}
        </div>
        {color("Cor", s.color, (c) => set({ color: c }, "coalesced"))}
        {slider("Opacidade da cor", Math.round(s.colorAlpha * 100), 0, 100, 2, (n) => set({ colorAlpha: n / 100 }), "%")}
        {(s.type === "RECT" || s.type === "SPECTRUM") && slider("Cantos", s.radius, 0, 240, 2, (n) => set({ radius: n }))}
        {paint(s, set)}
      </div>
    );
  }
  if (layer.kind === "TEXT" && layer.text) {
    return (
      <div className="space-y-2">
        {paint(layer.text, (patch, commit = "raw") =>
          onPatch((l) => (l.text ? { ...l, text: { ...l.text, ...patch } } : l), commit)
        )}
      </div>
    );
  }
  if (layer.kind === "PROGRESS" && layer.progress) {
    const ring = layer.progress.style === "RING";
    return (
      <div className="space-y-2">
        <div className="grid grid-cols-2 gap-1.5">
          {(["BAR", "RING"] as const).map((style) => (
            <button
              key={style}
              type="button"
              className={pill((layer.progress?.style ?? "BAR") === style)}
              onClick={() =>
                onPatch(
                  (l) =>
                    l.progress
                      ? {
                          ...l,
                          progress: { ...l.progress, style },
                          width: style === "RING" ? 200 : 320,
                          height: style === "RING" ? 200 : 6,
                        }
                      : l,
                  "discrete"
                )
              }
            >
              {style === "BAR" ? "Barra" : "Anel"}
            </button>
          ))}
        </div>
        {ring &&
          slider("Espessura", layer.progress.thickness ?? 12, 2, 60, 1, (n) =>
            onPatch((l) => (l.progress ? { ...l, progress: { ...l.progress, thickness: n } } : l))
          )}
      </div>
    );
  }
  return null;
};
