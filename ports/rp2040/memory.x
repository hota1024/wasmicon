/* Raspberry Pi Pico / Pico W(H): 2 MB of flash and 264 KB of SRAM. */
MEMORY {
    BOOT2 : ORIGIN = 0x10000000, LENGTH = 0x100
    FLASH : ORIGIN = 0x10000100, LENGTH = 2048K - 0x100
    RAM   : ORIGIN = 0x20000000, LENGTH = 256K
}

EXTERN(BOOT2_FIRMWARE)

SECTIONS {
    /* Second-stage bootloader. Must occupy the first 256 bytes. */
    .boot2 ORIGIN(BOOT2) :
    {
        KEEP(*(.boot2));
    } > BOOT2
} INSERT BEFORE .text;

/* Picotool binary info (rp-binary-info, through rp2040-hal's `binary-info`
 * feature): picotool looks for the header in the 256 bytes after boot2, so
 * it goes right after the vector table; the entries it points at follow
 * .text. They carry the build name and ID (docs/firmware-manager.md §6). */
SECTIONS {
    .boot_info : ALIGN(4)
    {
        KEEP(*(.boot_info));
    } > FLASH
} INSERT AFTER .vector_table;

/* Rounded up to 8, the alignment of .text (as in the rp2350 memory.x). */
_stext = ALIGN(ADDR(.boot_info) + SIZEOF(.boot_info), 8);

SECTIONS {
    .bi_entries : ALIGN(4)
    {
        __bi_entries_start = .;
        KEEP(*(.bi_entries));
        . = ALIGN(4);
        __bi_entries_end = .;
    } > FLASH
} INSERT AFTER .text;

SECTIONS {
    /* End of the firmware image. Needed at boot to check that the app slot
     * (profile::RP2040.slot in ports/common) does not overlap the firmware.
     * Same symbol name as the one the rp2350 memory.x places inside
     * .end_block. */
    .wasmicon_fw_end : ALIGN(4)
    {
        __flash_binary_end = .;
    } > FLASH
} INSERT AFTER .uninit;

/* The app slot starts at 1 MiB of flash (profile::PICO_SLOT in ports/common;
 * ports/common/tests/fw_end.rs ties the two). A firmware that reaches it
 * would be overwritten by the first deploy, and flashing it would erase the
 * app, so the link fails instead (docs/firmware-manager.md §10). The boot
 * check (`slot::SlotError::Overlap`) only says so after the fact. */
WASMICON_APP_SLOT = 0x10100000;
ASSERT(__flash_binary_end <= WASMICON_APP_SLOT,
       "the firmware reaches the app slot at 1 MiB of flash");
