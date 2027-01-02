# Application permissions

See [Privacy and observable activity](privacy.md) for what each provider
can establish and how to interpret apparent tracking patterns.

## Open a disposable app on Linux

Choose **Settings → Security → Open a Disposable App**, select a windowed
program and review the command. **Open offline** isolates the network.
**Request network** uses a saved approval or records a request and stops.
Review the program in **Security → Disposable Apps** and repeat the launch
after approving it. You can also use an absolute executable path directly.

```sh
console-security disposable offline /usr/bin/sh -i
console-security disposable offline --wayland /usr/bin/foot
console-security disposable online /usr/bin/curl --version
console-security permissions application
```

Each launch gets a fresh home, temporary storage and an empty writable
`/work`. They disappear when the sandbox exits. The program can read the
system runtimes. No personal folder is mounted. Arguments and standard
streams can still carry data. The menu and `--wayland` share the selected
Wayland socket, which can expose clipboard data and other services offered
by the compositor. Omit the flag for a command without display access.
Programs that need a session bus, GPU devices, host configuration or
additional namespaces may fail to start. The sandbox omits the host account
database, so Foot falls back to `sh` unless you specify a command.

An online grant shares the host network, including local services, and
provides resolver and certificate files. It covers the executable with
**any arguments and all its children**. A grant to a shell, interpreter or
wrapper can therefore cover many different programs. Prefer **Next launch**
when the scope is broad. Offline launches leave one-time network grants
untouched. **Forget All Network Permissions** and **Forget All Folder
Permissions** are independent. Changes apply to future launches.
Ordinary desktop launches keep their existing access.

The [Task Manager network view](network-activity.md) covers observation
of ordinary apps and services, including what a privacy snapshot can miss.

Run `just privacy-check` to test native program admission, document activity,
the Linux launcher, permissions, browser and process snapshots locally.
The launcher checks use private test settings,
two successive disposable homes, a local TCP listener and a stand-in display
socket. The tests require Bash, Bubblewrap, Chromium, user namespaces,
procfs and loopback. Look for the `CONSOLE_PRIVACY_REPORT` lines for the
Chromium measurements and the disposable app checks that passed. A failed
assertion fails the command. These reports go to standard output.

## Running a restricted command on Linux

In Files, open a folder's menu and choose **Restricted Terminal** for an offline,
read-only shell. To start a particular program, use absolute paths for both the
folder and the executable.

```sh
console-security run read "$HOME/Documents/example" /usr/bin/sh -i
console-security run edit "$HOME/Documents/example" /usr/bin/sh -i
console-security permissions application
console-security permissions folder
```

The first attempt records a request and stops before running the program.
On Wayland it opens Settings. In **Security → Restricted Commands**, find
the application or the folder, check both paths and the access mode, then
choose a decision. Repeat the command to use the decision.

- **Ask** requires another decision.
- **Deny** blocks that access mode. Denying read also blocks editing. A denied
  subfolder stays excluded when its parent is shared with the same program.
- **Next launch** is spent before preparing the mounts, even if startup fails.
- **This session** lasts while the session marker in the user's XDG runtime
  directory survives. Concurrent logins can share that directory.
- **Always allow** remembers the decision for that executable and folder.
  Replacing the executable or directory can trigger a new request.

Both lists edit the same records. **Forget All Folder Permissions** clears
requests and decisions. Changes affect future launches. Close a running
command to withdraw its existing mounts.

## What the program receives

The command starts in `/work`. It sees the eligible files present at launch,
a private home and temporary storage, and read-only system runtimes. It has no
host network, desktop session bus, display, or inherited environment secrets.
Its subprocesses share that access. Standard input, output and error remain
connected to the caller. Only pass input and arguments you want it to have.

Read and edit permits in-place changes to existing shared files. Creating,
deleting, renaming or atomically replacing files in the host folder is
unsupported. Editors that save by renaming a temporary file can fail. Editing
a script or configuration can affect later commands outside the sandbox.

The launcher skips hidden entries, common credential names such as
`.env.local`, `app.env`, `credentials.json` and private keys, symbolic links,
multiply linked files, special files, nested mounts and generated directories
such as `target`, `_build` and `node_modules`. Name checks cannot detect a
secret saved under an ordinary name. Share the smallest useful folder.
Large trees can exceed descriptor, mount or command-line limits. A failed
launch never falls back to running the command unrestricted.

The Rust launcher pins files with Linux descriptors. Bubblewrap creates the
namespaces and mounts. The machine needs user namespaces, Linux `openat2`
and a Bubblewrap release supporting descriptor mounts and `--disable-userns`.

## Browser on Linux

Console Browser runs Chromium and the dedicated WebKit and Servo renderers
inside network-enabled namespaces. The browser UI and Chromium controller
remain trusted. Explicit local opens and uploads give a renderer a private
read-only copy. Tabs sharing a Chromium pool share a sandbox. Local file URLs
are omitted from saved sessions. Chromium downloads use a separate writable
staging area. The controller copies completed files into fresh private files
with no execute bits. Selecting a download reveals it in Files.

## Native kernel and user space

Run `just kernel-session interactive` with QEMU and OVMF. The guest boots
twice on a fresh scratch disk. Its ring-3 editor requests a write to
`Documents/report.txt`. If the save completes, the next boot requests a
read before retrying the save. The host removes the scratch disk afterward.

Press one key at the kernel prompt without pressing Enter.

At a read or write decision, press **?** once to review the last 16 editor
permission events and repeat the prompt. A second **?** or a timeout denies
the request. The list identifies file or folder scope and lifetime. It
reports authorization separately from the storage channel's delivery and
commit messages. A serial console operator can retain what they see.

| Scope | Read prompt | Write prompt |
| --- | --- | --- |
| Allow this request once | `r` | `w` |
| Allow this file until the editor exits | `R` | `W` |
| Allow visible files under `Documents` until the editor exits | `D` | `E` |
| Deny and exit the editor | `n` | `n` |

After approving a read, press `c` to let the queued request reach the service
or `x` to revoke it. Revocation removes the exact queued packet, cancels
the request and returns its credit. The guest checks that the result cannot
be collected twice. Unexpected input or a timeout denies access. Read and
write are independent.
The demonstration deliberately crashes and restarts the storage service.
A retry needs another decision after a one-time approval. An approval until
exit survives service restarts and ends when the editor exits. Denying a
retry leaves any previously committed write intact.

The supervisor identifies the running program and checks the requested
file and action. Even a folder grant excludes hidden paths and sensitive
names such as `.env` and `app.env`. The kernel binds approval to one exact
request on the storage channel. The service must receive that request before
it can use the approval, and can use it only once.

This [native session](../../os_design.md#a-native-session-with-an-installed-rust-service)
has an editor, a separate reader without document access and one eight-byte document. It trusts the host serial console
and pauses the guest scheduler while waiting for input. Anyone controlling
that console can answer. Native decisions are independent of Linux settings.
Run `just kernel-session` for the automated permission and recovery tests.

### Installed ConsoleOS disk

On the [installed image](../../crates/console-operating-system-consoleos/README.md),
F4 requests one editor write. F3 in Reader requests one read while the
editor has no pending result. Answer Y or N. Enter consumes the queued
read, X revokes it and F8 discards old authority on reopen. Reader cannot
write the draft. The tests check exact visible bytes and stale requests.
The editor, reader and storage process have separate ring-3 code and stack
mappings. The [supervisor](../../crates/console-operating-system-unified-extensible-firmware-interface/src/userspace/scheduled/desktop.rs)
checks each command and copies bounded data. It retains text for repainting
and owns the disk queue. F8 faults the storage process and reaps it before
replacement. The supervisor, driver and built-in process images are trusted.

The optional two-account disk maps each key to separate records. Lock
refuses home access until the same user returns. Signing out clears live
views, child tasks, captures and clipboard state. The host can inspect
the unencrypted disk, serial output and guest RAM. The local test keys
grant access only within this demonstration.

### Comparing native permissions with Bubblewrap

Run the [Rust cases](../../crates/console-operating-system-consoleos-programs/tests/bubblewrap/mod.rs)
without installing Bubblewrap or fetching upstream sources.

```sh
cargo test --locked -p console-operating-system-consoleos-programs --test the_programs bubblewrap::
```

The reference is [Bubblewrap 0.13.1](https://github.com/containers/bubblewrap/tree/362936aea0d5c6e70f7af75d2d44b5a914cb4ba2/tests).
Eight cases keep the names and file contents from
[test-sandbox.py](https://github.com/containers/bubblewrap/blob/362936aea0d5c6e70f7af75d2d44b5a914cb4ba2/tests/test-sandbox.py).
Compare those names when updating the reference. On Linux the tests inspect
mount flags. The native tests try actual reads and saves, then verify the
resulting bytes and version. A writable bind requires separate read and
write grants. Revoking the write grant models a read-only remount. The
recursive case starts at the fixture folder `src`.

The [empty path regression](https://github.com/containers/bubblewrap/blob/362936aea0d5c6e70f7af75d2d44b5a914cb4ba2/tests/test-run.sh#L175-L201)
and [path prefix cases](https://github.com/containers/bubblewrap/blob/362936aea0d5c6e70f7af75d2d44b5a914cb4ba2/tests/test-utils.c#L164-L184)
also exercise native scope validation. Native grants require a strict
descendant, distinguish absolute and relative paths, and reject empty paths,
repeated separators and trailing slashes. The tests cover document access only.
Linux namespaces, device flags, symlinks and seccomp remain outside this
comparison.

## Scope of Linux enforcement

Ordinary terminals and applications launched outside these integrations
keep their existing Linux permissions. An unrestricted process running as the
owner can also change the owner's settings. A shell command, pasted input,
or a process sharing the owner's user ID cannot establish who typed it.
Run agents through the restricted launcher from the start. Approval attaches
to the executable, including any interpreter, and covers its arguments and
children. The shell can execute software inside the namespace. This feature
does not authenticate keystrokes or enforce an OS-wide execution policy.
