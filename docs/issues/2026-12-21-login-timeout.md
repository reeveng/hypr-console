# Desktop session ends after 30 minutes awake

Fixed in source · Pending release and device verification · Risk of losing unsaved work

The Legion Go was updated from Console 0.1.18 (`6125f3eb`) to 0.1.39
(`6907eb24`) on December 19, 2026. A user who stays signed in for 30
minutes of awake time is returned to the login screen. Time in suspend
explains the longer intervals on the wall clock.

## Evidence

The two reported failures and a third observed during diagnosis happened
in the same Linux boot. Times are CET. The journal
timestamps below are seconds on the monotonic clock, measured at PAM
session open and the login manager error.

| Session end | Open | Error | Elapsed |
| --- | ---: | ---: | ---: |
| Dec 19, 23:21:37 | 9.564587 | 1809.560391 | 1799.996 s |
| Dec 20, 09:24:01 | 1822.903289 | 3622.902013 | 1799.999 s |
| Dec 21, 00:17:38 | 3631.016195 | 5431.004954 | 1799.989 s |

All three times, `login-window` reported `the child exceeded its deadline`.
The session scope received SIGTERM, including Hyprland and the browser.
The display manager failed and restarted. Both Hyprland portal dumps
show `wl_proxy_marshal_array_flags` during `exit` after teardown began.
The third logout occurred without a portal dump. The display manager
restarted at 00:17:39 and a new user session opened at 00:17:48.
There was no corresponding OOM kill, GPU reset or kernel restart.

## Cause and repair

In 0.1.18, `BoundToParent::wait` called `Child::wait`. Release 0.1.25
(`0ef63651`) applied the 30-minute command deadline to that wait.
In 0.1.39 both `desktop` and the worker supervising the session use it in
[`login-window.rs`](../../crates/console-login-window/src/bin/login-window.rs).
[`BoundToParent::wait`](../../crates/console-operating-system-process-supervision-linux/src/lib.rs)
uses [`COMMAND_TIMEOUT`](../../crates/console-operating-system-processes/src/commands.rs).
On timeout the error unwinds supervision and the owning handle cleans up
its child. A healthy desktop can therefore be terminated on schedule.

The login manager now watches the child’s Linux process descriptor with
no deadline and collects the exit status when it becomes ready. Both
desktop supervision levels and the greeter share this code. Parent-death
cleanup, ordinary command budgets and shutdown deadlines remain in place.

## Verification

The automated regression test requires a deadline-free wait, injects an
interruption and a timeout, then checks real clean and failed child exits.
An architecture test checks all three long-lived callers.

On a test login, cross the 1,800 awake second boundary with a
suspend and resume, checking that the session and application PIDs survive.
