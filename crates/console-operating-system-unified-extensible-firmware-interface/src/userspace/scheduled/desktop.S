# Two separate instances. Each owns its 64-byte text and length (r12).
# The supervisor supplies only an operation and a bounded input fragment.
.global field_start, field_end
field_start:
  lea rbx, [rsp - 4096]
  xor r12d, r12d
field_dispatch:
  cmp eax, 1
  je field_append
  cmp eax, 2
  je field_backspace
  cmp eax, 3
  je field_save
  test eax, eax
  jne field_fault
field_render:
  mov rcx, r12
  xor eax, eax
  int {syscall}
  jmp field_dispatch
field_append:
  mov edx, 64
  sub rdx, r12
  cmp rcx, rdx
  ja field_full
  lea rdi, [rbx + r12]
  lea rsi, [rbx + 64]
  add r12, rcx
  cld
  rep movsb
  jmp field_render
field_full:
  mov eax, 1
  int {syscall}
  jmp field_dispatch
field_backspace:
  test r12, r12
  jz field_render
  dec r12
  mov byte ptr [rbx + r12], 0
  jmp field_render
field_save:
  # Park until the supervisor settles this exact operation.
  mov r13, rcx
  mov eax, 3
  int {syscall}
  cmp eax, 4
  jne field_fault
  cmp rcx, r13
  je field_render
field_fault:
  ud2
field_end:

# Serve ONE operation at a time. The kernel checks the requested operation,
# number and exact data against its grant before performing any disk I/O.
.global draft_start, draft_end
draft_start:
  lea rbx, [rsp - 4096]
draft_request:
  cmp eax, 1
  je draft_write
  cmp eax, 2
  je draft_read
  ud2
draft_write:
  test rcx, rcx
  jz draft_fault
  mov r13, rcx
  lea rsi, [rbx + 64]
  mov rdi, rbx
  mov ecx, 64
  cld
  rep movsb
  mov rcx, r13
  mov eax, 1
  int {syscall}
  cmp rcx, r13
  jne draft_fault
  jmp draft_reply
draft_read:
  mov eax, 2
  int {syscall}
  lea rsi, [rbx + 64]
  mov rdi, rbx
  mov ecx, 64
  cld
  rep movsb
draft_reply:
  cmp eax, 4
  jne draft_fault
  mov eax, 5
  int {syscall}
  jmp draft_request
draft_fault:
  ud2
draft_end:
