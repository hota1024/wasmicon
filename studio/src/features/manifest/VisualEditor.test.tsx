// Mounts the visual wasmicon.toml view once to check the pin grid, the parse-error banner and recovery.
// @vitest-environment jsdom

import { act } from "react";
import { createRoot } from "react-dom/client";
import { parse } from "smol-toml";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import blink from "../../../../apps/blink-rs/wasmicon.toml?raw";
import "../../i18n";
import { boardLabel, profileByName } from "../../core/boards";
import { useProject } from "../../state/project";
import { useWorkbench } from "../../state/workbench";
import { analyze, readManifest } from "./model";
import { useManifest } from "./useManifest";
import { VisualEditor } from "./VisualEditor";

const PATH = "wasmicon.toml";

function Harness() {
  const doc = useManifest(PATH);
  return <VisualEditor doc={doc} onOpenText={() => {}} />;
}

let container: HTMLDivElement;
let unmount: () => void = () => {};

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
});

afterEach(() => {
  act(() => unmount());
  container.remove();
});

function mount(text: string) {
  useProject.setState({ buffers: { [PATH]: { text, saved: text } } });
  useWorkbench.setState({ board: "esp32s3" });
  container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  act(() => root.render(<Harness />));
  unmount = () => root.unmount();
}

describe("VisualEditor", () => {
  it("draws a card per board, each with one cell per GPIO colored as the analysis says", () => {
    mount(blink);
    const model = readManifest(parse(blink));
    const cards = [...container.querySelectorAll("article")];
    expect(cards.map((c) => c.getAttribute("aria-label"))).toEqual(Object.keys(model.boards).map(boardLabel));
    const want = analyze(model, profileByName("esp32s3")!).pins;
    const card = cards.find((c) => c.getAttribute("aria-label") === boardLabel("esp32s3"))!;
    // Every GPIO is drawn once (on a header pin or in the grid), in the state the analysis gives it.
    const cells = [...card.querySelectorAll<HTMLElement>("[data-state][data-drop]")];
    const drawn = new Map(cells.map((c) => [Number(/^GPIO (\d+),/.exec(c.getAttribute("aria-label") ?? "")?.[1]), c.dataset.state]));
    expect(cells).toHaveLength(want.length);
    expect(want.map((p) => drawn.get(p.gpio))).toEqual(want.map((p) => p.state));
    expect(drawn.get(2)).toBe("assigned");
  });

  it("draws a board with a layout as its headers, each GPIO pad on the pin the layout names", () => {
    mount(blink);
    const layout = profileByName("rp2350")!.layout!;
    const card = [...container.querySelectorAll("article")].find((c) => c.getAttribute("aria-label") === boardLabel("rp2350"))!;
    const picture = card.querySelector('[role="group"]')!;
    for (const header of layout.headers) {
      const drawn = [...picture.querySelectorAll(`[aria-label="${header.name}"] > *`)];
      expect(drawn.map((el) => el.querySelector("[class*=padLabel]")?.textContent)).toEqual(header.pins.map((p) => p.label));
      header.pins.forEach((p, i) => {
        const label = drawn[i]!.getAttribute("aria-label");
        if (p.gpio === null) expect(label).toBeNull();
        else expect(label).toMatch(new RegExp(`^GPIO ${p.gpio},`));
      });
    }
    // GPIOs on no header are still offered, as a grid under the picture.
    const onHeaders = new Set(layout.headers.flatMap((h) => h.pins.map((p) => p.gpio)));
    const rest = [...card.querySelectorAll<HTMLElement>("[data-state][data-drop]")].filter((el) => !el.closest('[role="group"]'));
    expect(rest).toHaveLength(profileByName("rp2350")!.gpioCount - onHeaders.size + (onHeaders.has(null) ? 1 : 0));
  });

  it("shows a banner for text that does not parse, and recovers when it does", () => {
    mount("version = 1\n[requirements\n");
    expect(container.querySelector('[role="alert"]')).not.toBeNull();
    expect(container.querySelectorAll("section")).toHaveLength(0);
    act(() => useProject.getState().setText(PATH, blink));
    expect(container.querySelector('[role="alert"]')).toBeNull();
    expect(container.querySelectorAll("section").length).toBeGreaterThan(5);
  });
});
