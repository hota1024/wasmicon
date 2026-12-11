// The parts of the File System Access API the project feature uses, typed locally.
//
// The DOM library in this TypeScript has no declarations for the folder
// picker or handle permissions (Chromium only), and declaring them globally
// would leak into every other feature, so they are narrow local interfaces.

type Mode = { mode: "readwrite" };

interface PermissionedHandle {
  queryPermission(d: Mode): Promise<PermissionState>;
  requestPermission(d: Mode): Promise<PermissionState>;
}

interface PickerWindow {
  showDirectoryPicker(o: Mode): Promise<FileSystemDirectoryHandle>;
}

/** Whether this browser can open local folders (Chrome and Edge). */
export function hasFsa(): boolean {
  return typeof window !== "undefined" && "showDirectoryPicker" in window;
}

/** Asks the user for a folder. Null when they cancel. */
export async function pickDirectory(): Promise<FileSystemDirectoryHandle | null> {
  try {
    return await (window as unknown as PickerWindow).showDirectoryPicker({ mode: "readwrite" });
  } catch (e) {
    if (e instanceof DOMException && e.name === "AbortError") return null;
    throw e;
  }
}

export async function queryPermission(h: FileSystemDirectoryHandle): Promise<PermissionState> {
  const p = h as unknown as Partial<PermissionedHandle>;
  return p.queryPermission ? p.queryPermission({ mode: "readwrite" }) : "granted";
}

/** Needs a user gesture when the state is "prompt". */
export async function requestPermission(h: FileSystemDirectoryHandle): Promise<PermissionState> {
  const p = h as unknown as Partial<PermissionedHandle>;
  return p.requestPermission ? p.requestPermission({ mode: "readwrite" }) : "granted";
}

/** Whether a directory has an entry of this name. */
export async function hasEntry(dir: FileSystemDirectoryHandle, name: string): Promise<boolean> {
  for await (const n of dir.keys()) if (n === name) return true;
  return false;
}

/** A folder is a project when it has a manifest or an AssemblyScript config. */
export async function isProjectFolder(dir: FileSystemDirectoryHandle): Promise<boolean> {
  return (await hasEntry(dir, "wasmicon.toml")) || (await hasEntry(dir, "asconfig.json"));
}
