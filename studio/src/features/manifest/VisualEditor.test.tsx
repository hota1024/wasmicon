// Mounts the visual wasmicon.toml view once to check the pin grid, the parse-error banner and recovery.
// @vitest-environment jsdom

import { act } from "react";
import { createRoot } from "react-dom/client";
import { parse } from "smol-toml";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import blink from "../../../../apps/blink-rs/wasmicon.toml?raw";
import "../../i18n";
import { profileByName } from "../../core/boards";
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
  it("draws one cell per GPIO, colored as the analysis says", () => {
    mount(blink);
    const want = analyze(readManifest(parse(blink)), profileByName("esp32s3")!).pins;
    const cells = [...container.querySelectorAll<HTMLElement>("[data-state][data-drop]")];
    expect(cells).toHaveLength(want.length);
    expect(cells.map((c) => c.dataset.state)).toEqual(want.map((p) => p.state));
    expect(cells[2]?.dataset.state).toBe("assigned");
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
