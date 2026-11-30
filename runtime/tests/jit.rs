//! Instruction sequences where the JIT tier once disagreed with the
//! interpreter (docs/decisions.md A-14, D-10). The spec testsuite and the app
//! traces did not reach them; a differential run over random modules did.
//!
//! Each case runs a function in both tiers and compares the result.

use wasmicon_core::{
    Arena, Config, Error, Extern, ExternType, Resolver, decode, instantiate, invoke, jit, validate,
};

/// No imports.
struct NoHost;

impl Resolver for NoHost {
    fn resolve(&mut self, _module: &str, _name: &str, _ty: &ExternType<'_>) -> Option<Extern> {
        None
    }

    fn call(&mut self, _: u32, _: &[u64], _: &mut [u64], _: &mut [u8]) -> Result<(), Error> {
        Ok(())
    }
}

/// Calls export `name` with `args` and returns its one result, or the reason
/// it failed.
fn call(wasm: &[u8], name: &str, args: &[u64], use_jit: bool) -> Result<u64, String> {
    call_with(&Config::default(), 8 << 20, wasm, name, args, use_jit)
}

/// `call` with a given `Config` and scratch size.
fn call_with(
    cfg: &Config,
    scratch_len: usize,
    wasm: &[u8],
    name: &str,
    args: &[u64],
    use_jit: bool,
) -> Result<u64, String> {
    let cfg = *cfg;
    let mut buf = vec![0u8; 16 << 20];
    let mut scratch_buf = vec![0u8; scratch_len];
    let mut arena = Arena::new(&mut buf);
    let mut scratch = Arena::new(&mut scratch_buf);
    let why = |e: Error| e.reason().to_string();
    let m = decode::decode(wasm, &mut arena).map_err(why)?;
    let v = validate::validate(&m, &cfg, &mut arena, &mut scratch).map_err(why)?;
    let mut exec = wasmicon_core::Exec::new(&cfg, &mut arena).map_err(why)?;
    let compiled = if use_jit {
        Some(jit::compile(&m, &v, &mut arena, &mut scratch).map_err(why)?)
    } else {
        None
    };
    let mut host = NoHost;
    let mut inst = instantiate(m, v, &cfg, &mut arena, &mut host).map_err(why)?;
    inst.jit = compiled;
    let f = inst.export_func(name).ok_or("no such export")?;
    let mut out = [0u64; 1];
    invoke(&mut inst, &mut exec, &mut host, f, args, &mut out).map_err(why)?;
    Ok(out[0])
}

/// Asserts that both tiers give `want`.
fn agrees(wasm: &[u8], name: &str, args: &[u64], want: u64) {
    assert_eq!(call(wasm, name, args, false), Ok(want), "interpreter");
    assert_eq!(call(wasm, name, args, true), Ok(want), "jit");
}

/// `local.get x; local.set x` once left the value on the compiler's stack.
///
/// ```wat
/// (func (export "t") (param i32) (result i32)
///   local.get 0 local.set 0
///   local.get 0 local.set 0
///   local.get 0)
/// ```
const SET_TO_ITSELF: &[u8] = &[
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x06, 0x01, 0x60, 0x01, 0x7f, 0x01, 0x7f,
    0x03, 0x02, 0x01, 0x00, 0x07, 0x05, 0x01, 0x01, 0x74, 0x00, 0x00, 0x0a, 0x0e, 0x01, 0x0c, 0x00,
    0x20, 0x00, 0x21, 0x00, 0x20, 0x00, 0x21, 0x00, 0x20, 0x00, 0x0b,
];

/// The same inside a block, where the stale height moved the branch value.
///
/// ```wat
/// (func (export "t") (param i32) (result i32)
///   (block (result i32)
///     local.get 0 local.set 0
///     i32.const 7
///     local.get 0
///     br_if 0
///     drop
///     i32.const 9))
/// ```
const SET_TO_ITSELF_IN_A_BLOCK: &[u8] = &[
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x06, 0x01, 0x60, 0x01, 0x7f, 0x01, 0x7f,
    0x03, 0x02, 0x01, 0x00, 0x07, 0x05, 0x01, 0x01, 0x74, 0x00, 0x00, 0x0a, 0x14, 0x01, 0x12, 0x00,
    0x02, 0x7f, 0x20, 0x00, 0x21, 0x00, 0x41, 0x07, 0x20, 0x00, 0x0d, 0x00, 0x1a, 0x41, 0x09, 0x0b,
    0x0b,
];

#[test]
fn a_local_set_to_itself_pops_the_value() {
    agrees(SET_TO_ITSELF, "t", &[5], 5);
    agrees(SET_TO_ITSELF_IN_A_BLOCK, "t", &[1], 7);
    agrees(SET_TO_ITSELF_IN_A_BLOCK, "t", &[0], 9);
}

/// The limits of the microcontroller profiles (`ports/common`, `MCU`), whose
/// scratch is 8 KiB.
const MCU: Config = Config {
    max_value_stack: 512,
    max_control_depth: 64,
    max_locals: 256,
    max_memory_pages: 4,
    max_table_elems: 256,
    max_call_depth: 32,
    operand_stack_slots: 1024,
};

fn leb(mut n: usize, out: &mut Vec<u8>) {
    loop {
        let b = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

/// `(func (export "t") (result i32) i32.const 1 ... (depth times) i32.add ...)`.
fn deep(depth: usize) -> Vec<u8> {
    let mut body = vec![0x00];
    for _ in 0..depth {
        body.extend_from_slice(&[0x41, 0x01]);
    }
    body.extend(std::iter::repeat_n(0x6a, depth - 1));
    body.push(0x0b);
    let mut code = vec![0x01];
    leb(body.len(), &mut code);
    code.extend_from_slice(&body);
    let mut wasm = b"\0asm\x01\0\0\0".to_vec();
    wasm.extend_from_slice(&[0x01, 0x05, 0x01, 0x60, 0x00, 0x01, 0x7f]);
    wasm.extend_from_slice(&[0x03, 0x02, 0x01, 0x00]);
    wasm.extend_from_slice(&[0x07, 0x05, 0x01, 0x01, 0x74, 0x00, 0x00]);
    wasm.push(0x0a);
    leb(code.len(), &mut wasm);
    wasm.extend_from_slice(&code);
    wasm
}

#[test]
fn a_deep_function_compiles_in_a_microcontroller_scratch() {
    // The validator's stacks and the compiler's once added up in scratch,
    // so a function within the MCU limits ran interpreted and failed to
    // compile. Each pass now gives its scratch back (`Arena::scope`).
    let wasm = deep(500);
    for use_jit in [false, true] {
        assert_eq!(
            call_with(&MCU, 8 * 1024, &wasm, "t", &[], use_jit),
            Ok(500),
            "jit={use_jit}"
        );
    }
}
