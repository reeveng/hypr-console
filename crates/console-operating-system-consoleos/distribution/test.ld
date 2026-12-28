ENTRY(_start)
PHDRS { code PT_LOAD FLAGS(5); }
SECTIONS {
  . = 0x400000000000;
  .text : {
    KEEP(*(.text.entry))
    *(.text .text.* .ltext .ltext.*)
    *(.rodata .rodata.* .lrodata .lrodata.*)
  } :code
  .data : {
    *(.data .data.* .ldata .ldata.* .tdata .tdata.*)
    *(.bss .bss.* .lbss .lbss.* .tbss .tbss.*)
    *(COMMON)
  }
  ASSERT(SIZEOF(.data) == 0, "test must keep writable data on the stack")
  ASSERT(SIZEOF(.text) <= 4096, "test code and constants must fit in one page")
  /DISCARD/ : { *(.eh_frame*) *(.comment) *(.note*) }
}
