.global ipc_benchmark_start, ipc_benchmark_end
ipc_benchmark_start:
  cmp esi, 1
  je ipc_benchmark_channel_server
  cmp esi, 3
  je ipc_benchmark_handoff_server
  cmp esi, 4
  je ipc_benchmark_ring_client
  cmp esi, 5
  je ipc_benchmark_ring_server
  cmp esi, 6
  je ipc_benchmark_ring_stalled
  mov r13d, {call}
  test esi, esi
  jz ipc_benchmark_client
  mov r13d, {handoff}

ipc_benchmark_client:
  xor r12d, r12d
  mov r14d, {warmup}
  call ipc_benchmark_exchange
  mov eax, {begin}
  int {syscall}
  mov r14d, {exchanges}
  call ipc_benchmark_exchange
  mov eax, {end}
  int {syscall}
  jmp ipc_benchmark_exit_start

ipc_benchmark_exchange:
  inc r12
  mov rdi, rbx
  mov rsi, r12
  xor edx, edx
  mov rcx, r12
  mov eax, r13d
  int {syscall}
  cmp eax, {ok}
  jne ipc_benchmark_failed
  cmp rdx, r12
  jne ipc_benchmark_failed
  dec r14d
  jnz ipc_benchmark_exchange
  ret

ipc_benchmark_channel_server:
  mov rdi, rbx
  mov eax, {receive}
  int {syscall}
ipc_benchmark_reply:
  cmp eax, {peer_exited}
  je ipc_benchmark_exit_start
  cmp eax, {ok}
  jne ipc_benchmark_failed
  mov rdi, rbx
  mov rcx, rsi
  mov rsi, rdx
  mov eax, {reply_and_receive}
  int {syscall}
  jmp ipc_benchmark_reply

ipc_benchmark_handoff_server:
  mov eax, {ready}
  int {syscall}
ipc_benchmark_return:
  cmp eax, {peer_exited}
  je ipc_benchmark_exit_start
  cmp eax, {ok}
  jne ipc_benchmark_failed
  mov rcx, rsi
  mov rsi, rdx
  mov eax, {handoff}
  int {syscall}
  jmp ipc_benchmark_return

# The client owns submissions, the server owns completions, and the same
# kernel handoff makes a batch visible. Each uses a private address space.
ipc_benchmark_ring_client:
  mov r15, r13
  movabs r10, {ring}
  xor r8d, r8d
  xor r12d, r12d
  mov r14d, {warmup}
  call ipc_benchmark_ring_batch
  mov eax, {begin}
  int {syscall}
  mov r14d, {exchanges}
  call ipc_benchmark_ring_batch
  mov eax, {end}
  int {syscall}
  jmp ipc_benchmark_exit_start

ipc_benchmark_ring_batch:
  inc r12
  xor r11d, r11d
.Lsubmit:
  lea r9, [r8 + r11]
  mov rdx, r9
  and edx, {ring_mask}
  inc r9
  mov [r10 + rdx*8], r9
  inc r11
  cmp r11, r15
  jb .Lsubmit
  mov rsi, r12
  mov rcx, r12
  mov eax, {handoff}
  int {syscall}
  cmp eax, {ok}
  jne ipc_benchmark_failed
  cmp rdx, r12
  jne ipc_benchmark_failed
  xor r11d, r11d
.Lcheck_completion:
  lea r9, [r8 + r11]
  mov rdx, r9
  and edx, {ring_mask}
  inc r9
  cmp [r10 + rdx*8 + {completion_offset}], r9
  jne ipc_benchmark_failed
  inc r11
  cmp r11, r15
  jb .Lcheck_completion
  add r8, r15
  sub r14, r15
  jnz ipc_benchmark_ring_batch
  ret

ipc_benchmark_ring_server:
  xor ebp, ebp
  jmp .Lstart_ring_server

ipc_benchmark_ring_stalled:
  mov ebp, 1
.Lstart_ring_server:
  mov r15, r13
  movabs r10, {ring}
  xor r8d, r8d
  mov eax, {ready}
  int {syscall}
.Ltake_batch:
  cmp eax, {peer_exited}
  je ipc_benchmark_exit_start
  cmp eax, {ok}
  jne ipc_benchmark_failed
  mov r12, rdx
  test ebp, ebp
  jz .Ltake_entries
  xor ebp, ebp
  # Hold the first published batch through several timer preemptions.
  rdtsc
  shl rdx, 32
  or rax, rdx
  lea rcx, [rax + 40000000]
.Lstall:
  pause
  rdtsc
  shl rdx, 32
  or rax, rdx
  cmp rax, rcx
  jb .Lstall
.Ltake_entries:
  xor r11d, r11d
.Lcomplete:
  lea r9, [r8 + r11]
  mov rdx, r9
  and edx, {ring_mask}
  inc r9
  cmp [r10 + rdx*8], r9
  jne ipc_benchmark_failed
  mov [r10 + rdx*8 + {completion_offset}], r9
  inc r11
  cmp r11, r15
  jb .Lcomplete
  add r8, r15
  mov rsi, r12
  mov rcx, r12
  mov eax, {handoff}
  int {syscall}
  jmp .Ltake_batch

ipc_benchmark_failed:
  mov edi, 1
  mov eax, {exit}
  int {syscall}

.global ipc_benchmark_exit_start, ipc_benchmark_exit_end
ipc_benchmark_exit_start:
  xor edi, edi
  mov eax, {exit}
  int {syscall}
ipc_benchmark_exit_end:
ipc_benchmark_end:
