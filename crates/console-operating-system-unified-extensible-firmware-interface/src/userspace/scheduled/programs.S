.macro invoke number
  mov rdi, rbx
  mov eax, \number
  int {syscall}
.endm

.global scheduled_client_start, scheduled_client_end
scheduled_client_start:
  # On a warm boot RSI holds the revision to reopen, never its contents.
  mov r12, rsi
  mov eax, -1
  int {syscall}
  cmp eax, {rejected}
  jne client_failed
  xor edi, edi
  mov eax, {call}
  mov esi, 1
  xor edx, edx
  mov ecx, 17
  test r12, r12
  jz first_request
  mov ecx, {open_document}
first_request:
  int {syscall}
  cmp eax, {rejected}
  jne client_failed
  invoke {call}
  cmp eax, {document_denied}
  je client_denied
  cmp eax, {ok}
  jne client_failed
  test r12, r12
  jz check_echo
  cmp r12, {revision}
  jne client_failed
  movabs rax, {contents}
  cmp rdx, rax
  jne client_failed
  jmp checked_first
check_echo:
  cmp rdx, 17
  jne client_failed
checked_first:

  mov esi, 2
  xor edx, edx
  mov ecx, {wait_for_withdrawal}
  invoke {submit}
  cmp eax, {ok}
  jne client_failed
  mov esi, 3
  xor edx, edx
  mov ecx, 24
  invoke {submit}
  cmp eax, {rejected}
  jne client_failed
  mov esi, 2
  invoke {cancel}
  cmp eax, {ok}
  jne client_failed
  mov esi, 2
  invoke {take}
  cmp eax, {cancelled}
  jne client_failed
  mov esi, 2
  invoke {cancel}
  cmp eax, {rejected}
  jne client_failed

  mov r12d, 3
write_document:
  mov rsi, r12
  mov edx, {operation}
  movabs rcx, {contents}
  invoke {call}
  cmp eax, {document_denied}
  je client_denied
  cmp eax, {peer_exited}
  jne check_save
  inc r12d
  cmp r12d, 5
  jbe write_document
  jmp client_failed
check_save:
  cmp eax, {ok}
  jne client_failed
  cmp rdx, {revision}
  jne client_failed
  cmp r12d, 5
  jne client_failed
  mov rsi, r12
  invoke {take}
  cmp eax, {rejected}
  jne client_failed

  # The data channel cannot authorize a restart.
  invoke {restart}
  cmp eax, {rejected}
  jne client_failed

  # Replace a parked server, then try the retired process grant.
  mov r14, r13
  mov r15, rbx
  mov rdi, r13
  mov eax, {restart}
  int {syscall}
  cmp eax, {ok}
  jne client_failed
  mov rdi, r14
  mov eax, {restart}
  int {syscall}
  cmp eax, {rejected}
  jne client_failed

  # Neither the old endpoint nor an old request number can be reused.
  mov rdi, r15
  mov esi, 6
  xor edx, edx
  mov eax, {submit}
  int {syscall}
  cmp eax, {rejected}
  jne client_failed
  mov esi, 5
  invoke {submit}
  cmp eax, {rejected}
  jne client_failed

  # Interrupt a live request. Only one peer-exit receipt may be claimed.
  mov esi, 6
  xor edx, edx
  mov ecx, {wait_for_withdrawal}
  invoke {submit}
  cmp eax, {ok}
  jne client_failed
  mov rdi, r13
  mov eax, {restart}
  int {syscall}
  cmp eax, {ok}
  jne client_failed
  # A further replacement must leave the unclaimed outcome intact.
  mov rdi, r13
  mov eax, {restart}
  int {syscall}
  cmp eax, {ok}
  jne client_failed
  mov esi, 6
  invoke {take}
  cmp eax, {peer_exited}
  jne client_failed
  invoke {take}
  cmp eax, {rejected}
  jne client_failed

  # The same operation must name the same revision after all replacements.
  mov esi, 7
  mov edx, {operation}
  movabs rcx, {contents}
  invoke {call}
  cmp eax, {document_denied}
  je client_denied
  cmp eax, {ok}
  jne client_failed
  cmp rdx, {revision}
  jne client_failed

  mov esi, 8
  xor edx, edx
  mov ecx, {wait_for_withdrawal}
  invoke {submit}
  cmp eax, {ok}
  jne client_failed
  xor edi, edi
  mov eax, {exit}
  int {syscall}
client_denied:
  xor edi, edi
  mov eax, {exit}
  int {syscall}
client_failed:
  mov edi, 1
  mov eax, {exit}
  int {syscall}
scheduled_client_end:

.global scheduled_child_start, scheduled_child_end
scheduled_child_start:
  mov r12, rsi
  cmp rsi, 3
  jb child_stream
  # The interactive child emits its unique start marker and blocks on
  # the keyboard reply. Both stack and registers must survive parking.
  push r12
  xor edx, edx
  mov rcx, rsi
  invoke {submit}
  cmp eax, {ok}
  jne child_failed
  mov rsi, r12
  invoke {take}
  cmp eax, {ok}
  jne child_failed
  pop rdi
  cmp rdi, r12
  jne child_failed
  cmp rcx, rdi
  jne child_failed
  xor edi, edi
  mov eax, {exit}
  int {syscall}
child_stream:
  xor esi, esi
child_write:
  inc rsi
  xor edx, edx
  mov rcx, rsi
  invoke {submit}
  cmp eax, {ok}
  jne child_failed
  test r12, r12
  jz child_write
  cmp r12, 1
  je child_fault
  xor edi, edi
  mov eax, {exit}
  int {syscall}
child_fault:
  ud2
child_failed:
  mov edi, 7
  mov eax, {exit}
  int {syscall}
scheduled_child_end:

.global scheduled_reader_start, scheduled_reader_end
scheduled_reader_start:
  mov esi, 1
  xor edx, edx
  movabs rcx, {marker}
  invoke {call}
  cmp eax, {ok}
  jne reader_failed
  movabs r12, {marker}
  cmp rdx, r12
  jne reader_failed
  mov esi, 1
  invoke {take}
  cmp eax, {rejected}
  jne reader_failed
  mov esi, 2
  xor edx, edx
  mov ecx, {open_document}
  invoke {call}
  cmp eax, {document_denied}
  jne reader_failed
  test rdx, rdx
  jnz reader_failed
  xor edi, edi
  mov eax, {exit}
  int {syscall}
reader_failed:
  mov edi, 3
  mov eax, {exit}
  int {syscall}
scheduled_reader_end:

.global scheduled_worker_start, scheduled_worker_end
scheduled_worker_start:
  pcmpeqb xmm15, xmm15
worker_heartbeat:
  mov eax, {heartbeat}
  int {syscall}
  cmp eax, {stop}
  jne worker_heartbeat
  xor edi, edi
  mov eax, {exit}
  int {syscall}
scheduled_worker_end:

.global scheduled_server_start, scheduled_server_end
.global scheduled_server_stall_start, scheduled_server_stall_end
scheduled_server_start:
  movq rax, xmm15
  test rax, rax
  jnz server_failed
  mov rdi, rbx
  mov rdx, r13
  lea rcx, [rip + preemption_probe]
  jmp storage_entry

preemption_probe:
  push r14
  movabs r14, 0x13579bdf2468ace0
  movq xmm15, r14
  mov edi, 4000000
scheduled_server_stall_start:
  pause
  dec edi
  jnz scheduled_server_stall_start
scheduled_server_stall_end:
  movq rax, xmm15
  movabs rdx, 0x13579bdf2468ace0
  cmp rax, rdx
  jne server_failed
  cmp r14, rdx
  jne server_failed
  pop r14
  ret
server_failed:
  mov edi, 2
  mov eax, {exit}
  int {syscall}

.p2align 4
storage_entry:
