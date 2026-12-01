// Included by the build scripts of the ESP ports (`include!`), next to git.rs.

/// Sets the `trace_rtt` cfg when the trace goes to RTT: the `trace` feature
/// without `trace-uart` (docs/decisions.md A-16). The ports test the cfg
/// rather than two features at every site.
fn emit_trace_cfg() {
    println!("cargo:rustc-check-cfg=cfg(trace_rtt)");
    let trace = std::env::var_os("CARGO_FEATURE_TRACE").is_some();
    let uart = std::env::var_os("CARGO_FEATURE_TRACE_UART").is_some();
    if trace && !uart {
        println!("cargo:rustc-cfg=trace_rtt");
    }
}
