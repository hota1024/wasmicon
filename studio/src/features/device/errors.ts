// A flash failure with an i18n key in the device namespace, so the flashers stay free of UI strings.

export class DeviceError extends Error {
  /** Key under `device:error.`, for example "portBusy". */
  readonly key: string;
  readonly params: Record<string, string>;

  constructor(key: string, params: Record<string, string> = {}) {
    super(params.detail ? `${key}: ${params.detail}` : key);
    this.name = "DeviceError";
    this.key = key;
    this.params = params;
  }
}

/** The DOMException a cancelled flash rejects with, as `SimulatedFlasher` does. */
export function abortError(): DOMException {
  return new DOMException("aborted", "AbortError");
}

export function isAbortError(err: unknown): boolean {
  return err instanceof DOMException && err.name === "AbortError";
}

export function messageOf(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}
