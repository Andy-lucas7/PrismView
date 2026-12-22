import React, { useEffect, useState } from "react";
import { invokeCmd, isTauriRuntime } from "../../types/prism";

/** Clima de `$wi(...)$`: desligado até o usuário informar uma cidade. */
export const WeatherSettings: React.FC = () => {
  const [city, setCity] = useState("");
  const [saved, setSaved] = useState<string | null>(null);
  const [error, setError] = useState("");

  useEffect(() => {
    if (!isTauriRuntime()) return;
    void invokeCmd<string | null>("get_weather_city").then((c) => {
      setSaved(c);
      setCity(c ?? "");
    });
  }, []);

  const save = (value: string) => {
    setError("");
    void invokeCmd("set_weather_city", { city: value })
      .then(() => {
        setSaved(value.trim() || null);
        setCity(value.trim());
        if (value.trim()) void invokeCmd("refresh_weather");
      })
      .catch((e) => setError(String(e)));
  };

  return (
    <div className="space-y-2 pb-3 border-b border-white/10">
      <span className="block text-[11px] font-medium uppercase tracking-wider text-[#A1A1AA]">
        Clima ($wi) · {saved ? "ligado" : "desligado"}
      </span>
      <div className="flex gap-1.5">
        <input
          aria-label="Cidade do clima"
          value={city}
          placeholder="Sua cidade"
          onChange={(e) => setCity(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && save(city)}
          className="min-w-0 flex-1 bg-black border border-white/15 rounded-xl px-2.5 py-1.5 text-xs text-white outline-none"
        />
        <button type="button" className="prism-pill-idle rounded-xl px-3 text-[11px]" onClick={() => save(city)}>
          Ligar
        </button>
        {saved && (
          <button type="button" className="prism-pill-idle rounded-xl px-3 text-[11px]" onClick={() => save("")}>
            Desligar
          </button>
        )}
      </div>
      <p className="text-[10px] text-[#71717A]">
        Ligado, o nome da cidade é enviado à Open-Meteo (sem conta) para buscar o tempo, no máximo a cada 30 minutos e só
        quando algo na tela mostra o clima.
      </p>
      {error && <p className="text-[10px] text-[#FF8A8A]">{error}</p>}
    </div>
  );
};
