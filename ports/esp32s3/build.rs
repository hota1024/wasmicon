//! Embeds `git describe` for the identity line the firmware prints at boot
//! (docs/app-workflow.md §3.8).

include!("../common/build/git.rs");
include!("../common/build/trace.rs");

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    emit_git_describe();
    emit_trace_cfg();
}
