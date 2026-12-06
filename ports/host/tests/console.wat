;; Guest for tests/console.rs: writes a prompt with no line end, reads two
;; bytes, reads two more (a timeout once the replay has none), and makes one
;; read of 0 bytes (invalid). Each read's status goes to the console as one
;; byte, so the test sees what the guest saw.
(module
  (import "wasmicon:hal/console@0.1.0" "write" (func $write (param i32 i32)))
  (import "wasmicon:hal/console@0.1.0" "read"
    (func $read (param i32 i32 i32 i32 i32) (result i32)))
  (memory (export "memory") 1)
  (data (i32.const 0) "> ")
  (func $status (param $s i32)
    (i32.store8 (i32.const 64) (i32.add (local.get $s) (i32.const 48)))
    (call $write (i32.const 64) (i32.const 1)))
  (func (export "run")
    (call $write (i32.const 0) (i32.const 2))
    (call $status (call $read (i32.const 2) (i32.const 50) (i32.const 32) (i32.const 32) (i32.const 96)))
    (call $write (i32.const 32) (i32.const 2))
    (call $status (call $read (i32.const 2) (i32.const 50) (i32.const 32) (i32.const 32) (i32.const 96)))
    (call $status (call $read (i32.const 0) (i32.const 50) (i32.const 32) (i32.const 32) (i32.const 96)))
  )
)
