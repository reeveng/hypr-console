# Recovering a user after a disk replacement

The acceptance criterion is a cold start on a fresh installation with the
original disk gone. A successful backup includes an independent readback.
A successful recovery also requires opening the documents and checking the
settings and application state.

## Linux

Build with `cargo build --locked -p console-operating-system-linux --bin console-backup`.
Use `target/debug/console-backup` from the checkout or `console-backup` after
desktop deployment. Run as the owner. Use private, trusted storage. **Archives
are unencrypted.** SHA-256 detects damage. Someone who can rewrite the archive
can also replace its checksum.

### Back up and recover

Close programs that update related files before a full backup. Choose a new
archive name on an already mounted drive. Keep the printed receipt separately.

```sh
archive=/media/backup/console-day-one.backup
console-backup backup "$HOME" "$archive"
console-backup verify "$archive"
```

On the replacement installation, run recovery before first use. Supply an
absent or empty destination whose parent is writable by the recovering user.
For example, recover into a new directory on the replacement disk.

```sh
console-backup restore "$HOME/Recovered" "$archive"
```

To recover **one missing file** into an existing home, use its original
relative path. An occupied name is refused. To inspect an older copy beside
a live one, restore into a separate directory.

```sh
console-backup restore-file "$HOME" "$archive" 'Documents/Travel/plan.md'
```

The Linux profile covers Documents, Notes, Desktop, Downloads, Music,
Pictures, Videos, `.config/console`, `.local/share/console`,
`.local/state/console` and the home Trash at `.local/share/Trash`. It includes
saved drafts, history, offline copies and empty directories. It assumes
default XDG locations. Other applications' private trees, custom locations,
system packages and device enrollment fall outside this profile. Directories
and regular files are recreated privately under the restoring user. Original
permissions, ownership, timestamps and extended attributes are not archived.

Backup skips the Software Store's Nix symlinks named `profile` and
`profile-<number>-link` in `.local/state/console/software-store`. Any other
link, nested mount, special file, inaccessible entry or change detected
during copying stops the run. Each entry is checked individually. Writers
outside the service do not participate in its home lock, so the scan cannot
guarantee an application-consistent snapshot of active databases. Limits are
one million entries, 64 components, 4,096 name bytes per path and 1 TiB per
archive. Keep the destination outside the captured folders.

### Schedule backups

The desktop manifest installs an hourly user timer. It runs only for an
enrolled home. Choose an existing absolute directory on a separate filesystem.

```sh
console-backup enroll "$HOME" /media/backup
console-backup scheduled "$HOME"
systemctl --user status console-backup.timer
cat "$HOME/.local/state/console-backup/last-verified"
```

Each hourly run versions Documents and Notes and checks one generation per
UTC day. The drive marker must match the enrollment. Missing and substituted
drives cause failure without creating a fallback directory. The next hour
retries. The service has a 50-minute budget. `console-backup disable "$HOME"`
stops scheduled work. Existing archives and history remain. There is no
automatic pruning. Leave space for a full generation and remove obsolete
copies only after verifying another usable recovery point.

### Document operations

Use a direct HTTPS origin and request path. The HTTP provider also permits
plain HTTP on localhost. A truncated transfer, non-200 response or occupied
name fails. Managed operations accept documents up to 64 MiB. Larger regular
files still participate in full backups.

```sh
doc=Documents/plan.md
base=$(console-backup download "$HOME" "$doc" "$origin" /plan.md)
console-backup checkpoint "$HOME" "$doc" "$base" < edited.md
# Exit the editor here, then resume in another process.
console-backup resume "$HOME" "$doc"
console-backup pin "$HOME" "$doc"
console-backup offline "$HOME" "$doc"
console-backup versions "$HOME" "$doc"
console-backup revert "$HOME" "$doc" "$base"
id=$(console-backup trash "$HOME" "$doc")
console-backup untrash "$HOME" "$id"
```

Use `save` with the same arguments as `checkpoint` for a normal edit.
`version HOME FILE` records and prints the current content ID. A stale base
leaves the live file alone. A pending edit prevents another checkpoint.
Managed replacement requires filesystem support for atomic rename exchange.
The save checks the displaced file and restores a racing editor’s change
when the draft is still live. The draft can be briefly visible during this
check. After an interruption, `resume` checks both sides of the exchange.
If it reports an unexpected file in document history, move that `exchange`
file to a new name, compare it with the live document and preserve both
versions before resuming. `scan HOME` records edits from
other applications at scan boundaries. History is keyed by relative path
and content digest. An external rename starts a separate history. A pin
identifies the exact verified revision available locally. Pin again to
advance it. Unpinning retains version history.

For an item moved by Files, use the basename under `.local/share/Trash/files`
as the Trash ID. Recovery checks the matching trashinfo record and refuses
paths outside the personal folders. Console-created records include a
relative path for recovery when the home directory changes.

## Native ConsoleOS

The Linux host operates on a **stopped** APPS0005 installation. The guest
continues to own the filesystem journal. The archive carries user sectors,
including Calculator preferences, drafts, display settings, window state,
application selections, directory history and the journal namespace. The
registry, boot code, key material and sign-in records stay on the installation.
The replacement must be the same kind of installation with the same ordered
account identities. Retire the source disk before using the recovered
journal to avoid two writers allocating identities in the same namespace.

```sh
just consoleos-backup target/consoleos /media/backup/guest.backup
# On the new disk, from a fresh checkout with no session disk
just consoleos-image
just consoleos-install
just consoleos-restore target/consoleos /media/backup/guest.backup
just consoleos-boot
```

For two accounts use `target/consoleos/accounts` as the installation
directory. Securely retain the original two keys separately. Before
`just consoleos-install accounts` on a fresh installation, place the
original keys file in the private accounts directory as `initial-keys`
(owner only, mode 0600). Run the restore before booting with
`just consoleos-accounts`. Another seat or any populated user region is
refused. Linux and native payload layouts differ. Both use the same
[verification and publication contract](../crates/console-program-contract/src/services/backup.rs).

## Evidence

- `just document-lifecycle` exercises the Linux provider over connected pipes
  and with curl against a loopback HTTP server. The server serves this
  repository's service contracts. The writer exits after staging an edit.
  The test drops the server and original home, verifies exact restored bytes
  and reopens earlier revisions. For sandboxes without TCP, run
  `cargo test -p console-operating-system-linux --test the_document_lifecycle`.
- `just consoleos-recovery-check` runs P0-09 on disposable QEMU disks. It
  opens both accounts before backup, removes the entire original installation,
  provisions a fresh registered disk, checks every restored user region and
  boots it to reopen both drafts. This also runs in `just consoleos-acceptance`.
- The native guest still needs its own removable-media scheduler, per-file
  restore, Trash and offline controls before the entire Linux document trace
  can run inside it. The QEMU check covers host-assisted disk replacement.
  Physical drive removal and power-cut tests remain separate.
