import { test } from "node:test";
import assert from "node:assert/strict";
import { globalAfterClick, mediaCommandFor } from "../src/utils/clickActions.ts";

test("só ações de mídia viram comando de mídia", () => {
  assert.equal(mediaCommandFor("MEDIA_PREV"), "prev");
  for (const a of ["OPEN_URL", "OPEN_APP", "TOGGLE_GLOBAL", "SET_GLOBAL", "NEXT_GLOBAL_LIST", "NONE"]) {
    assert.equal(mediaCommandFor(a), null, a);
  }
});

test("variáveis seguem a regra do motor", () => {
  const g = [{ name: "Modo", value: "b", options: ["a", "b"] }] as never;
  assert.deepEqual(globalAfterClick("NEXT_GLOBAL_LIST", "modo", "", g), { key: "modo", value: "a" });
  assert.deepEqual(globalAfterClick("TOGGLE_GLOBAL", "modo", "", g), { key: "modo", value: "0" });
  assert.deepEqual(globalAfterClick("TOGGLE_GLOBAL", "x", "", g), { key: "x", value: "1" });
  assert.deepEqual(globalAfterClick("SET_GLOBAL", "Modo", "z", g), { key: "modo", value: "z" });
  assert.equal(globalAfterClick("SET_GLOBAL", " ", "z", g), null);
});
