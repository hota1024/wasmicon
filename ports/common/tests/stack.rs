//! `stack::paint` and `stack::used` (`ports/common/src/stack.rs`).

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

#[test]
fn used_counts_from_the_lowest_word_that_changed() {
    let p = stack::PAINT;
    // A 32-byte stack at 0x1000: the top three words were written.
    let words = [p, p, p, p, p, 7, p, 9];
    assert_eq!(stack::used(0x1000, 0x1020, &words), Some(12));
    assert_eq!(stack::used(0x1000, 0x1020, &[p; 8]), None);
}
