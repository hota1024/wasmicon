// React hook: the open project's `[firmware]` pin, following unsaved edits of `wasmicon.toml`.

import { useEffect, useState } from "react";
import { useProject } from "../../state/project";
import { type FirmwarePin, readFirmwarePin } from "../project/manifest";

const MANIFEST = "wasmicon.toml";

export function useFirmwarePin(): FirmwarePin | null {
  const fs = useProject((st) => st.fs);
  const version = useProject((st) => st.treeVersion);
  const buffered = useProject((st) => st.buffers[MANIFEST]?.text);
  const [fromDisk, setFromDisk] = useState<FirmwarePin | null>(null);

  useEffect(() => {
    if (!fs || buffered !== undefined) return;
    let live = true;
    void fs
      .readText(MANIFEST)
      .then((text) => live && setFromDisk(readFirmwarePin(text)))
      .catch(() => live && setFromDisk(null));
    return () => {
      live = false;
    };
  }, [fs, version, buffered]);

  if (!fs) return null;
  return buffered !== undefined ? readFirmwarePin(buffered) : fromDisk;
}
