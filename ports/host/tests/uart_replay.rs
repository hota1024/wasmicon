//! Locks in how the host mock replays a board's UART reads
//! (`wasmicon run --uart-replay`, docs/app-workflow.md §4.2): one line per
//! read that reaches it, whatever the line gives.

use wasmicon_core::generated::ErrorCode;
use wasmicon_host::hal::{HostBoard, UartReply};
use wasmicon_port::{Board, UartTake};

/// One read of `len` bytes: the bytes, `None` for `timeout`, or `Err(())`
/// for `io` (`ErrorCode` has no `Debug`).
fn take(b: &mut HostBoard, len: usize) -> Result<Option<Vec<u8>>, ()> {
    let mut buf = vec![0u8; len];
    match b.uart_take(1, &mut buf) {
        Ok(UartTake::Taken) => Ok(Some(buf)),
        Ok(UartTake::Never) => Ok(None),
        Ok(UartTake::Waiting(_)) => panic!("the mock never waits"),
        Err(ErrorCode::Io) => Err(()),
        Err(_) => panic!("only io is expected"),
    }
}

#[test]
fn a_line_of_another_length_is_io_once_and_consumed() {
    let mut b = HostBoard::new().with_uart_replay(Some(vec![
        UartReply::Bytes(b"ab".to_vec()),
        UartReply::Bytes(b"cd".to_vec()),
        UartReply::Timeout,
        UartReply::Io,
    ]));
    // Read 1 asks for 3 bytes: `io`, and the line is gone.
    assert_eq!(take(&mut b, 3), Err(()));
    // So read 2 gets line 2 instead of failing again.
    assert_eq!(take(&mut b, 2), Ok(Some(b"cd".to_vec())));
    assert_eq!(take(&mut b, 1), Ok(None), "line 3: timeout");
    assert_eq!(take(&mut b, 1), Err(()), "line 4: io");
    // Past the end every read is `timeout` (and a warning on stderr once).
    for _ in 0..3 {
        assert_eq!(take(&mut b, 1), Ok(None));
    }
}
