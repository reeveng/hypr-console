.macro invoke number
  mov rdi, rbx
  mov eax, \number
  int {syscall}
.endm

.global scheduled_client_start, scheduled_client_end
scheduled_client_start:
  mov eax, -1
  int {syscall}
  cmp eax, {rejected}
  jne client_failed
  xor edi, edi
  mov eax, {call}
  mov esi, 1
  xor edx, edx
  mov ecx, 17
  int {syscall}
  cmp eax, {rejected}
  jne client_failed
  invoke {call}
  cmp eax, {ok}
  jne client_failed
  cmp rdx, 17
  jne client_failed

  mov esi, 2
  xor edx, edx
  mov ecx, 23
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

  mov esi, 6
  xor edx, edx
  mov ecx, 29
  invoke {submit}
  cmp eax, {ok}
  jne client_failed
  xor edi, edi
  mov eax, {exit}
  int {syscall}
client_failed:
  mov edi, 1
  mov eax, {exit}
  int {syscall}
scheduled_client_end:

.global scheduled_server_start, scheduled_server_end
.global scheduled_server_stall_start, scheduled_server_stall_end
scheduled_server_start:
  movq rax, xmm15
  test rax, rax
  jnz server_failed
  mov r15, rsi
  xor edi, edi
  mov eax, {reply_and_receive}
  int {syscall}
  cmp eax, {rejected}
  jne server_failed
server_receive:
  invoke {receive}
server_check_request:
  cmp eax, {peer_exited}
  je server_done
  cmp eax, {ok}
  jne server_failed
  mov r12, rdx
  test rcx, rcx
  jnz save_document
  cmp r12, 1
  jne another_echo
  movabs r14, 0x13579bdf2468ace0
  movq xmm15, r14
  push rsi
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
  pop rcx
  mov rsi, r12
  invoke {reply_and_receive}
  jmp server_check_request
another_echo:
  cmp r12, 2
  jne abandoned_request
wait_for_cancellation:
  mov rsi, r12
  invoke {request_live}
  cmp eax, {ok}
  je wait_for_cancellation
  mov rsi, r12
  mov ecx, 23
  invoke {reply_and_receive}
  cmp eax, {rejected}
  jne server_failed
  jmp server_receive
abandoned_request:
  cmp r12, 6
  jne server_failed
wait_for_abandonment:
  mov rsi, r12
  invoke {request_live}
  cmp eax, {ok}
  je wait_for_abandonment
  mov rsi, r12
  mov ecx, 29
  invoke {reply}
  cmp eax, {rejected}
  jne server_failed
  jmp server_receive
save_document:
  test r15, r15
  jz service_crash
  mov rdi, r13
  mov rsi, r12
  mov eax, {commit}
  int {syscall}
  cmp eax, {ok}
  jne server_failed
  cmp r15, 1
  je service_crash
  mov rcx, rdx
  mov rsi, r12
  invoke {reply_and_receive}
  jmp server_check_request
service_crash:
  ud2

server_done:
  xor edi, edi
  mov eax, {exit}
  int {syscall}
server_failed:
  mov edi, 2
  mov eax, {exit}
  int {syscall}
scheduled_server_end:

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
