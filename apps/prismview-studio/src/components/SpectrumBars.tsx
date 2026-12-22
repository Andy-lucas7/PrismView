import React, { useEffect, useRef } from "react";
import type { ReactiveSignal } from "../types/prism";

export const SPECTRUM_BARS = 32;

/** Prévia da forma "Visualizador": mesmas 32 barras do motor, sem re-render do React. */
export const SpectrumBars: React.FC<{
  signalRef?: React.RefObject<ReactiveSignal>;
  width: number;
  height: number;
  background: string;
  radius: number;
}> = ({ signalRef, width, height, background, radius }) => {
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    let frame = 0;
    const tick = () => {
      const bars = root.current?.children;
      const spectrum = signalRef?.current?.spectrum;
      for (let i = 0; bars && i < bars.length; i++) {
        // Sem áudio (miniatura, navegador) mostra um perfil parado para a forma ser visível.
        const v = signalRef?.current ? (spectrum?.[i] ?? 0) : 0.25 + 0.2 * Math.sin(i * 0.55);
        (bars[i] as HTMLElement).style.transform = `scaleY(${Math.max(0.03, v).toFixed(3)})`;
      }
      frame = requestAnimationFrame(tick);
    };
    tick();
    return () => cancelAnimationFrame(frame);
  }, [signalRef]);
  return (
    <div
      ref={root}
      className="pointer-events-none flex items-end justify-between"
      style={{ width: `${width}px`, height: `${height}px` }}
    >
      {Array.from({ length: SPECTRUM_BARS }, (_, i) => (
        <div
          key={i}
          style={{ width: "2.2%", height: "100%", transformOrigin: "bottom", background, borderRadius: radius }}
        />
      ))}
    </div>
  );
};
