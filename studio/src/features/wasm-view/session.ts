// WAT text of the mounted viewers, by path, so commands can reach it without loading the viewer chunk.

const shown = new Map<string, string>();

export function setShownWat(path: string, wat: string | null): void {
  if (wat === null) shown.delete(path);
  else shown.set(path, wat);
}

export function getShownWat(path: string): string | undefined {
  return shown.get(path);
}
