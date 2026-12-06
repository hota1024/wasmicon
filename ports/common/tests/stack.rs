//! `stack::paint` (`ports/common/src/stack.rs`).

use wasmicon_port::stack;

#[test]
fn paint_fills_whole_words_inside_the_range() {
    let mut buf = [0u32; 8];
    let base = buf.as_mut_ptr() as usize;
    // SAFETY: the range lies inside `buf`, which nothing else uses.
    unsafe { stack::paint(base + 4 + 1, base + 6 * 4 + 2) };
    assert_eq!(
        buf,
        [
            0,
            0,
            stack::PAINT,
            stack::PAINT,
            stack::PAINT,
            stack::PAINT,
            0,
            0
        ]
    );
}
