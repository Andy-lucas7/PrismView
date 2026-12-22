// Modelos extras da galeria (sem mídia externa: só formas, texto e dados do sistema).
import type { ClickAction, PrismProject, SceneLayer, ShapeStyle } from "./prismBase";
import { createLayer } from "./prismFactory";

const INK = "#F5F5F7";
const MUTED = "#A1A1AA";

/** Posição e tamanho em px lógicos do quadro (`W`×`H`), como se lê num protótipo. */
type Box = [x: number, y: number, w: number, h: number];

function frame(W: number, H: number) {
  const place = (layer: SceneLayer, [x, y, w, h]: Box): SceneLayer => {
    layer.x = (x + w / 2) / W;
    layer.y = (y + h / 2) / H;
    layer.width = w;
    layer.height = h;
    return layer;
  };
  return {
    text(box: Box, content: string, size: number, weight = 500, color = INK, extra: Partial<NonNullable<SceneLayer["text"]>> = {}) {
      const layer = createLayer("TEXT", content.slice(0, 24));
      layer.text = { ...layer.text!, content, fontSize: size, fontWeight: weight, color, letterSpacing: 0, shadowBlur: 0, ...extra };
      // Alinhar à esquerda/direita só vale numa caixa com largura definida.
      if (extra.align && extra.align !== "center") layer.text.maxWidth = box[2];
      return place(layer, box);
    },
    shape(box: Box, style: Partial<ShapeStyle>, name = "Forma") {
      const layer = createLayer("SHAPE", name);
      layer.shape = { ...layer.shape!, ...style };
      return place(layer, box);
    },
    /** Fundo do widget. */
    card(color = "#0E0F14", alpha = 0.82, radius = 28) {
      return this.shape([0, 0, W, H], { color, colorAlpha: alpha, radius, strokeWidth: 1, strokeColor: "#2A2B33" }, "Fundo");
    },
    meter(box: Box, source: NonNullable<SceneLayer["progress"]>["source"], color: string, ring = false, thickness = 10) {
      const layer = createLayer("PROGRESS", ring ? "Anel" : "Barra");
      layer.progress = { ...layer.progress!, source, fillColor: color, style: ring ? "RING" : "BAR", thickness };
      return place(layer, box);
    },
    icon(box: Box, iconName: string, action: ClickAction): SceneLayer[] {
      const plate = this.shape(box, { color: "#FFFFFF", colorAlpha: 0.1, radius: 14 }, `Botão ${iconName}`);
      plate.clickAction = action;
      const layer = createLayer("SVG", iconName);
      layer.svg = { iconName, customSvg: "", color: INK, colorAlpha: 1, strokeWidth: 1.6 };
      layer.clickAction = action;
      const [x, y, w, h] = box;
      return [plate, place(layer, [x + w / 2 - 11, y + h / 2 - 11, 22, 22])];
    },
    button(box: Box, label: string, action: ClickAction, extra: Partial<SceneLayer> = {}): SceneLayer[] {
      const plate = this.shape(box, { color: "#FFFFFF", colorAlpha: 0.1, radius: 14 }, `Botão ${label}`);
      Object.assign(plate, extra, { clickAction: action });
      return [plate, this.text(box, label, 16, 600)];
    },
  };
}

type Frame = ReturnType<typeof frame>;

function project(id: string, title: string, packageType: PrismProject["packageType"], W: number, H: number, build: (f: Frame) => SceneLayer[], background = "transparent"): PrismProject {
  return {
    id,
    title,
    packageType,
    dim: 0,
    backgroundColor: background,
    widget: { width: packageType === "WIDGET" ? W : 480, height: packageType === "WIDGET" ? H : 220, posX: 96, posY: 96, locked: false },
    globals: [],
    layers: build(frame(W, H)),
  };
}

const widget = (id: string, title: string, W: number, H: number, build: (f: Frame) => SceneLayer[]) =>
  project(`gallery-w-${id}`, title, "WIDGET", W, H, build);
const view = (id: string, title: string, background: string, build: (f: Frame) => SceneLayer[]) =>
  project(`gallery-v-${id}`, title, "WALLPAPER", 1920, 1080, build, background);

/** Anel com valor no centro e legenda embaixo. */
const gauge = (f: Frame, x: number, source: "CPU" | "RAM" | "GPU" | "DISK" | "BATTERY", formula: string, label: string, color: string) => [
  f.meter([x, 26, 104, 104], source, color, true, 10),
  f.text([x, 62, 104, 32], formula, 22, 600),
  f.text([x, 138, 104, 22], label, 13, 500, MUTED),
];

export function createGalleryTemplates(): PrismProject[] {
  return [
    widget("clock", "Relógio Grande", 420, 200, (f) => [
      f.card(),
      f.text([0, 26, 420, 120], "$df(HH:mm)$", 112, 300, INK, { color2: "#9DB8FF", gradientAngle: 180 }),
      f.text([0, 148, 420, 28], "$df(EEEE, d 'de' MMMM)$", 17, 500, MUTED),
    ]),
    widget("date", "Data em Destaque", 220, 240, (f) => [
      f.card(),
      f.shape([0, 0, 220, 62], { color: "#FF5A5F", colorAlpha: 0.95, radius: 28 }, "Faixa"),
      f.text([0, 16, 220, 32], "$tc(upper, df(MMMM))$", 20, 700),
      f.text([0, 72, 220, 110], "$df(d)$", 104, 700),
      f.text([0, 190, 220, 26], "$df(EEEE)$", 17, 500, MUTED),
    ]),
    widget("system", "Monitor do Sistema", 400, 180, (f) => [
      f.card(),
      ...gauge(f, 24, "CPU", "$sys(cpu)$%", "CPU", "#7DD3FC"),
      ...gauge(f, 148, "RAM", "$sys(ram)$%", "Memória", "#C4B5FD"),
      ...gauge(f, 272, "GPU", "$sys(gpu)$%", "GPU", "#86EFAC"),
    ]),
    widget("gpu", "GPU e Memória de Vídeo", 320, 150, (f) => [
      f.card(),
      f.text([24, 20, 272, 24], "GPU", 14, 600, MUTED, { align: "left" }),
      f.text([24, 48, 272, 48], "$sys(gpu)$%", 40, 300, INK, { align: "left" }),
      f.text([24, 64, 272, 24], "$sys(vram_gb)$ GB de vídeo", 14, 500, MUTED, { align: "right" }),
      f.meter([24, 112, 272, 10], "GPU", "#86EFAC"),
    ]),
    widget("network", "Rede", 300, 160, (f) => [
      f.card(),
      f.text([24, 20, 252, 24], "REDE", 14, 600, MUTED, { align: "left" }),
      f.text([24, 56, 252, 40], "↓ $sys(net_down)$ MB/s", 30, 400, "#7DD3FC", { align: "left" }),
      f.text([24, 104, 252, 32], "↑ $sys(net_up)$ MB/s", 22, 400, "#FDBA74", { align: "left" }),
    ]),
    widget("disk", "Disco", 200, 200, (f) => [
      f.card(),
      f.meter([30, 20, 140, 140], "DISK", "#FDBA74", true, 14),
      f.text([30, 68, 140, 44], "$sys(disk)$%", 30, 600),
      f.text([0, 168, 200, 22], "$sys(disk_free_gb)$ GB livres", 13, 500, MUTED),
    ]),
    widget("battery", "Bateria", 200, 200, (f) => [
      f.card(),
      f.meter([30, 20, 140, 140], "BATTERY", "#86EFAC", true, 14),
      f.text([30, 68, 140, 44], "$bi(level)$%", 30, 600),
      f.text([0, 168, 200, 22], "$bi(status)$", 13, 500, MUTED),
    ]),
    widget("volume", "Volume", 340, 130, (f) => {
      const bar = f.meter([24, 62, 216, 22], "VOLUME", "#7DD3FC");
      bar.clickAction = "SET_VOLUME";
      return [
        f.card(),
        f.text([24, 22, 216, 24], "Volume $sys(vol)$%", 16, 600, INK, { align: "left" }),
        bar,
        f.text([24, 94, 216, 20], "Toque na barra para ajustar", 11, 400, MUTED, { align: "left" }),
        ...f.button([256, 40, 60, 52], "Mudo", "TOGGLE_MUTE"),
      ];
    }),
    widget("brightness", "Brilho da Tela", 340, 130, (f) => {
      const bar = f.meter([24, 62, 292, 22], "BRIGHTNESS", "#FDE68A");
      bar.clickAction = "SET_BRIGHTNESS";
      return [
        f.card(),
        f.text([24, 22, 292, 24], "Brilho $sys(bright)$%", 16, 600, INK, { align: "left" }),
        bar,
        f.text([24, 94, 292, 20], "$if(sys(bright_ok), 'Toque na barra para ajustar', 'Este monitor não aceita controle de brilho')$", 11, 400, MUTED, { align: "left" }),
      ];
    }),
    widget("weather", "Clima", 300, 180, (f) => [
      f.card(),
      f.text([24, 22, 252, 24], "$wi(city)$", 15, 600, MUTED, { align: "left" }),
      f.text([24, 52, 252, 70], "$wi(temp)$°", 60, 300, INK, { align: "left" }),
      f.text([24, 128, 252, 24], "$if(wi(temp) = '--', 'Clima desligado', wi(cond))$", 15, 500, MUTED, { align: "left" }),
      f.text([24, 154, 252, 16], "$if(wi(temp) = '--', 'Ative a cidade no Studio, aba Globais', '')$", 9, 400, MUTED, { align: "left" }),
    ]),
    widget("spectrum", "Visualizador de Áudio", 460, 170, (f) => [
      f.card("#0B0B12", 0.7),
      f.shape([24, 24, 412, 122], { type: "SPECTRUM", color: "#7DD3FC", color2: "#C4B5FD", gradientAngle: 0, colorAlpha: 1, radius: 4 }, "Visualizador"),
    ]),
    widget("player", "Player com Visualizador", 420, 200, (f) => [
      f.card(),
      f.text([24, 20, 372, 30], "$if(mi(title), mi(title), 'Nada tocando')$", 20, 600, INK, { maxWidth: 372 }),
      f.text([24, 54, 372, 22], "$mi(artist)$", 14, 400, MUTED),
      f.shape([24, 84, 372, 46], { type: "SPECTRUM", color: "#FFFFFF", colorAlpha: 0.55, radius: 2 }, "Visualizador"),
      f.meter([24, 138, 372, 4], "MEDIA", "#FFFFFF"),
      ...f.icon([112, 150, 56, 38], "skip_prev", "MEDIA_PREV"),
      ...f.icon([182, 150, 56, 38], "play", "MEDIA_PLAY_PAUSE"),
      ...f.icon([252, 150, 56, 38], "skip_next", "MEDIA_NEXT"),
    ]),
    widget("launcher", "Atalhos da Web", 360, 110, (f) => [
      f.card(),
      ...f.button([20, 30, 96, 50], "Busca", "OPEN_URL", { clickUrl: "https://duckduckgo.com" }),
      ...f.button([132, 30, 96, 50], "E-mail", "OPEN_URL", { clickUrl: "https://mail.google.com" }),
      ...f.button([244, 30, 96, 50], "Vídeos", "OPEN_URL", { clickUrl: "https://www.youtube.com" }),
    ]),
    widget("greeting", "Saudação", 440, 140, (f) => [
      f.card("#111318", 0.78),
      f.text([28, 30, 384, 44], "$if(df(H) < 12, 'Bom dia', df(H) < 18, 'Boa tarde', 'Boa noite')$", 38, 600, INK, { align: "left" }),
      f.text([28, 86, 384, 24], "Agora são $df(HH:mm)$", 16, 400, MUTED, { align: "left" }),
    ]),
    view("aurora", "Aurora", "linear-gradient(160deg, #0B1026 0%, #123B4A 55%, #06070D 100%)", (f) => [
      f.shape([1180, -260, 820, 820], { type: "CIRCLE", color: "#4ADE80", colorAlpha: 0.1 }, "Brilho"),
      f.shape([-240, 560, 900, 900], { type: "CIRCLE", color: "#818CF8", colorAlpha: 0.12 }, "Brilho"),
      f.text([460, 370, 1000, 240], "$df(HH:mm)$", 220, 200, INK, { color2: "#A5F3FC", gradientAngle: 180 }),
      f.text([460, 640, 1000, 48], "$df(EEEE, d 'de' MMMM)$", 32, 400, "#C7D2FE"),
    ]),
    view("pulse", "Pulso Sonoro", "radial-gradient(circle at 50% 65%, #1B1030 0%, #07060C 70%)", (f) => [
      f.text([460, 180, 1000, 200], "$df(HH:mm)$", 168, 200),
      f.shape([260, 520, 1400, 380], { type: "SPECTRUM", color: "#F472B6", color2: "#818CF8", gradientAngle: 0, colorAlpha: 0.95, radius: 8 }, "Visualizador"),
    ]),
    view("dashboard", "Painel Noturno", "linear-gradient(145deg, #14151B 0%, #08090D 100%)", (f) => [
      f.text([160, 160, 900, 190], "$df(HH:mm)$", 170, 200, INK, { align: "left" }),
      f.text([160, 370, 900, 44], "$df(EEEE, d 'de' MMMM)$", 30, 400, MUTED, { align: "left" }),
      ...(
        [
          ["CPU", "$sys(cpu)$%", "#7DD3FC"],
          ["RAM", "$sys(ram)$%", "#C4B5FD"],
          ["GPU", "$sys(gpu)$%", "#86EFAC"],
          ["DISK", "$sys(disk)$%", "#FDBA74"],
        ] as const
      ).flatMap(([source, formula, color], i) => [
        f.meter([160 + i * 260, 640, 200, 200], source, color, true, 14),
        f.text([160 + i * 260, 712, 200, 56], formula, 40, 500),
        f.text([160 + i * 260, 862, 200, 34], source === "DISK" ? "Disco" : source, 22, 500, MUTED),
      ]),
    ]),
    view("sunset", "Entardecer", "linear-gradient(180deg, #2B1B4B 0%, #B4546A 62%, #F2A65A 100%)", (f) => [
      f.shape([760, 560, 400, 400], { type: "CIRCLE", color: "#FFE3B0", colorAlpha: 0.95 }, "Sol"),
      f.shape([0, 780, 1920, 300], { color: "#1A0F24", colorAlpha: 1, radius: 0 }, "Horizonte"),
      f.text([460, 190, 1000, 220], "$df(HH:mm)$", 200, 300),
    ]),
  ];
}

/** Projeto novo sem nada dentro. */
export function createBlankProject(packageType: "WALLPAPER" | "WIDGET", title: string): PrismProject {
  return {
    ...project(`proj-${Date.now().toString(36)}`, title, packageType, 480, 220, () => []),
    backgroundColor: packageType === "WIDGET" ? "transparent" : "#0B0C10",
  };
}
