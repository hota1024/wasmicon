// Hello, world on the board's console (wit/console.wit), in AssemblyScript.
// Makes the same single host call as hello-rs and hello-c.

// asc cannot resolve the scoped npm package (@wasmicon/hal) as ~lib, so the
// bindings are imported by relative path (as in blink-as).
import { console } from "../../../bindings/assemblyscript/assembly/index";

/// Entry point. The host calls it once, right after instantiation
/// (docs/abi-spec.md §3.3).
export function run(): void {
  console.writeString("hello, world\r\n");
}
