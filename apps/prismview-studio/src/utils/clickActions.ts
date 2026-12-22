import type { GlobalVar } from "../types/prismBase.ts";

/** Comando de `media_control`; `null` = a ação não é de mídia. */
export function mediaCommandFor(action: string): "play_pause" | "next" | "prev" | null {
  if (action === "MEDIA_PLAY_PAUSE") return "play_pause";
  if (action === "MEDIA_NEXT") return "next";
  if (action === "MEDIA_PREV") return "prev";
  return null;
}

/**
 * Novo valor de uma variável após o toque; mesma regra do motor
 * (`apply_touch_action`, crates/prismview-engine/src/widgets.rs). `null` = nada muda.
 */
export function globalAfterClick(
  action: string,
  name: string,
  setValue: string,
  globals: GlobalVar[]
): { key: string; value: string } | null {
  const key = name.trim().toLowerCase();
  if (!key) return null;
  const current = globals.find((g) => g.name.toLowerCase() === key);
  if (action === "TOGGLE_GLOBAL") {
    const v = (current?.value ?? "").trim().toLowerCase();
    return { key, value: v !== "" && v !== "0" && v !== "false" ? "0" : "1" };
  }
  if (action === "SET_GLOBAL") return { key, value: setValue };
  if (action === "NEXT_GLOBAL_LIST") {
    const options = current?.options ?? [];
    if (options.length === 0) return null;
    const at = options.indexOf(current?.value ?? "");
    return { key, value: options[at < 0 ? 0 : (at + 1) % options.length] };
  }
  return null;
}
