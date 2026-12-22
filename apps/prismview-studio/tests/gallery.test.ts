import { test } from "node:test";
import assert from "node:assert/strict";
import { build } from "esbuild";

// Os tipos se importam sem extensão: empacota antes de rodar no Node.
const bundle = await build({ entryPoints: ["src/types/prismGallery.ts"], bundle: true, format: "esm", platform: "node", write: false });
const { createGalleryTemplates } = (await import(
  `data:text/javascript;base64,${Buffer.from(bundle.outputFiles[0].text).toString("base64")}`
)) as typeof import("../src/types/prismGallery");

test("galeria: 12+ widgets, views sem mídia, ids únicos e camadas dentro do widget", () => {
  const all = createGalleryTemplates();
  const widgets = all.filter((p) => p.packageType === "WIDGET");
  assert.ok(widgets.length >= 12);
  assert.ok(all.length - widgets.length >= 4);
  assert.equal(new Set(all.map((p) => p.id)).size, all.length);
  for (const p of all) {
    assert.ok(p.layers.every((l) => l.kind === "TEXT" || l.kind === "SHAPE" || l.kind === "PROGRESS" || l.kind === "SVG"), p.title);
  }
  for (const p of widgets) {
    for (const l of p.layers) {
      const left = l.x * p.widget.width - l.width / 2;
      const top = l.y * p.widget.height - l.height / 2;
      assert.ok(left >= -0.5 && left + l.width <= p.widget.width + 0.5, `${p.title}: ${l.name}`);
      assert.ok(top >= -0.5 && top + l.height <= p.widget.height + 0.5, `${p.title}: ${l.name}`);
    }
  }
});
