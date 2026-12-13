.global console_resume_user
console_resume_user:
  push rbp
  push rbx
  push r12
  push r13
  push r14
  push r15
  pushfq
  cli
  sub rsp, {scheduled_kernel_save_bytes}
  fxsave64 [rsp]
  mov [rsi], rsp
  mov rax, cr3
  mov [rsi + 8], rax
  mov [rsi + 16], rdx

  mov cr3, rdi
  fxrstor64 [rdx + 144]
  push {user_data}
  push qword ptr [rdx + 136]
  push qword ptr [rdx + 128]
  push {user_code}
  push qword ptr [rdx + 120]
  mov ax, {user_data}
  mov ds, ax
  mov es, ax
  xor eax, eax
  mov fs, ax
  mov gs, ax
  mov rax, [rdx]
  mov rbx, [rdx + 8]
  mov rcx, [rdx + 16]
  mov rsi, [rdx + 32]
  mov rdi, [rdx + 40]
  mov rbp, [rdx + 48]
  mov r8, [rdx + 56]
  mov r9, [rdx + 64]
  mov r10, [rdx + 72]
  mov r11, [rdx + 80]
  mov r12, [rdx + 88]
  mov r13, [rdx + 96]
  mov r14, [rdx + 104]
  mov r15, [rdx + 112]
  mov rdx, [rdx + 24]
  iretq

.global CONSOLE_USER_SCHEDULED
CONSOLE_USER_SCHEDULED:
  push r15
  push r14
  push r13
  push r12
  push r11
  push r10
  push r9
  push r8
  push rbp
  push rdi
  push rsi
  push rdx
  push rcx
  push rbx
  push rax

  cld
  mov rsi, rsp
  mov rdi, [rsp + {general_register_bytes} + {user_context_offset}]
  mov ecx, {general_register_words}
  rep movsq
  add rsp, {general_register_bytes}
  mov rax, [rsp + {instruction_offset}]
  mov [rdi], rax
  mov rax, [rsp + {flags_offset}]
  mov [rdi + 8], rax
  mov rax, [rsp + {stack_offset}]
  mov [rdi + 16], rax
  fxsave64 [rdi + 24]

  mov ax, {kernel_data}
  mov fs, ax
  mov gs, ax
  mov rax, [rsp]
  mov rdx, [rsp + 8]
  jmp CONSOLE_RESTORE_SCHEDULED_KERNEL
