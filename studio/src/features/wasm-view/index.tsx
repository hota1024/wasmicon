// WAT viewer feature: shows a .wasm file as WebAssembly text, disassembled by wabt in a worker.
//
// This entry imports neither Monaco nor wabt at runtime: the viewer is a lazy
// chunk and wabt loads inside the worker, so neither is downloaded until a
// .wasm tab opens.

import { LoaderCircle } from "lucide-react";
import { Suspense, lazy } from "react";
import type { Command } from "../../core/commands";
import { useProject } from "../../state/project";
import { getShownWat } from "./session";
import s from "./wasmView.module.css";

const LazyViewer = lazy(() => import("./WasmViewer"));

/** Shows the module at `path` (project-relative) as WAT, refreshed when the file changes. */
export function WasmViewer({ path }: { path: string }) {
  return (
    <Suspense
      fallback={
        <div className={s.fallback}>
          <LoaderCircle size={20} className={s.spin} />
        </div>
      }
    >
      {/* Keyed by path: a renamed file gets a fresh view instead of the old file's text. */}
      <LazyViewer key={path} path={path} />
    </Suspense>
  );
}

/** The WAT of the active tab, when it is a .wasm file whose viewer has finished. */
function activeWat(): string | undefined {
  const active = useProject.getState().active;
  return active && /\.wasm$/i.test(active) ? getShownWat(active) : undefined;
}

export function commands(): Command[] {
  return [
    {
      id: "wasmView.copyWat",
      title: "wasmView:command.copyWat",
      category: "editor",
      when: () => activeWat() !== undefined,
      run: async () => {
        const wat = activeWat();
        // The palette has no error surface; a denied clipboard just leaves it unchanged.
        if (wat !== undefined) await navigator.clipboard.writeText(wat).catch(() => undefined);
      },
    },
  ];
}
