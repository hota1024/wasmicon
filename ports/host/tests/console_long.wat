;; Guest for tests/console.rs: one 300-byte write of `a`, one 64-byte write of
;; the bytes 0x80..0xbf (each escaped as four characters), and one write that
;; escapes to exactly 120 characters (24 times `\r\nx`, 5 characters each), then
;; 31 bytes 0x80..0x9e, which escape to 124 characters with fewer bytes than the
;; traced head.
(module
  (import "wasmicon:hal/console@0.1.0" "write" (func $write (param i32 i32)))
  (memory (export "memory") 1)
  (func (export "run") (local $i i32)
    (memory.fill (i32.const 0) (i32.const 97) (i32.const 300))
    (call $write (i32.const 0) (i32.const 300))
    (loop $l
      (i32.store8 (i32.add (i32.const 512) (local.get $i))
        (i32.add (i32.const 0x80) (local.get $i)))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $l (i32.lt_u (local.get $i) (i32.const 64))))
    (call $write (i32.const 512) (i32.const 64))
    (local.set $i (i32.const 0))
    (loop $m
      (i32.store8 (i32.add (i32.const 1024) (i32.mul (local.get $i) (i32.const 3)))
        (i32.const 13))
      (i32.store8 (i32.add (i32.const 1025) (i32.mul (local.get $i) (i32.const 3)))
        (i32.const 10))
      (i32.store8 (i32.add (i32.const 1026) (i32.mul (local.get $i) (i32.const 3)))
        (i32.const 120))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $m (i32.lt_u (local.get $i) (i32.const 24))))
    (call $write (i32.const 1024) (i32.const 72))
    (call $write (i32.const 512) (i32.const 31))
  )
)
