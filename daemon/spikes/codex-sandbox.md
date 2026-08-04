---
title: "Spike 2.1 — Codex sandbox vs. a manifoldd-owned session"
type: spike-finding
phase: 2
task: 2.1
date: 2026-08-03
status: answered-with-caveats
---

# Spike 2.1 — Can a sandboxed Codex talk to a `manifoldd`-owned PTY session?

**Bottom line:** Yes — but only via one spawn shape. **Codex spawns `manifoldd` as a stdio MCP
server**, which — on the evidence of the spawn code, SOURCE-DERIVED and *not* yet observed at
runtime — is not sandboxed on any platform. Every "Codex connects OUT to a pre-existing daemon
socket" shape is blocked by default on all three platforms, for three different reasons. This is a
fortunate result: the shape task 2.12/2.14 already assumes (`rmcp` stdio transport) is the one that
works, and it works *because* MCP servers are treated as trusted config, not as agent output.

> [!warning] This bottom line rests on one unrun test
> The whole recommendation stands or falls on **checklist row V4** (§6): confirming that a
> Codex-spawned MCP child really can connect out at runtime. **If V4 fails, this finding's
> recommendation collapses and Wave 1 should halt.** V4 needs a session start, which needs auth, so
> it could not be run here.

## Evidence labels

Every claim below is tagged:

- **MEASURED** — a command actually run on this Windows 11 machine, output reproduced verbatim.
- **SOURCE-DERIVED** — read from pinned Codex source. **This is a prediction about runtime
  behavior, not an observation of it.** The validation checklist (§6) is what converts these.
- **INFERRED** — reasoned from the above. Kept to a minimum and flagged inline.

## Pins

| What | Value |
|---|---|
| Codex repo | `github.com/openai/codex` |
| Source read at | `7431f10d0d4b4ecf5df08a853b41859013b17e45` (default branch tip, 2026-08-03) |
| **Claims re-verified at** | **`e363b08c9175ac1cbe5893615dd2cb9ddf95043b`** = tag `rust-v0.146.0` |
| Binary measured | `codex-cli 0.146.0`, `@openai/codex-win32-x64`, installed to scratchpad |
| Platform measured | Windows 11 Pro 10.0.26200 |

Every load-bearing source claim in §1–§3 was re-checked at `e363b08c` — the *exact* tag the
measured binary was built from — so the source-derived and measured legs describe the same code.
Permalink form: `https://github.com/openai/codex/blob/e363b08c9175ac1cbe5893615dd2cb9ddf95043b/<path>#L<n>`

> [!warning] Platform honesty
> This machine is Windows. **Seatbelt and Landlock/seccomp were never executed.** The macOS and
> Linux verdicts below are read off the profile/filter construction code and are unvalidated
> predictions. The Windows verdicts are measured.

---

## 1. The finding that decides everything: MCP servers are not sandboxed

**SOURCE-DERIVED.** Codex launches local stdio MCP servers through a bare `tokio::process::Command`
with no sandbox wrapper of any kind — no `sandbox-exec`, no `codex-linux-sandbox` helper, no
bubblewrap, no Windows restricted token:

`codex-rs/rmcp-client/src/stdio_server_launcher.rs#L263` (at `e363b08c`)

```rust
let mut command = Command::new(resolved_program);
command
    .kill_on_drop(true)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .current_dir(cwd)
    .env_clear()
    .envs(envs)
    .args(args);
```

The remote/executor variant of the same launcher is even more explicit — it passes `sandbox: None`
in its `ExecParams`:

`codex-rs/rmcp-client/src/stdio_server_launcher.rs#L517`

```rust
sandbox: None,
enforce_managed_network: false,
```

Contrast this with how *shell tool-call* commands are launched: those go through
`codex-rs/sandboxing/src/spawn.rs::spawn_process`, which dispatches on a `SandboxType`
(`MacosSeatbelt` / `LinuxSeccomp` / `WindowsRestrictedToken`) selected by
`get_platform_sandbox()` in `codex-rs/sandboxing/src/manager.rs#L60`.

**So Codex's sandbox operates on the model's shell output, not on its configured tooling.** An MCP
server is part of the user's trusted configuration and is spawned with the full ambient authority
of the Codex process itself.

**INFERRED (unproven negative — flagged):** I found no config knob that opts an MCP server *into*
the sandbox. This is absence of evidence across two searches, not proof of absence:

1. `git grep -n 'sandbox\|Sandbox' e363b08c -- codex-rs/rmcp-client/src/` → **10 hits at the pinned
   tag**, verified 2026-08-03. Nine are in the test-fixture binary `bin/test_stdio_server.rs`, all
   from its `codex/sandbox-state-meta` capability and `sandbox_meta` tool — that is an MCP server
   *reporting* sandbox state **to** the model, the opposite direction from being sandboxed. The
   tenth and only production hit is `sandbox: None` at `stdio_server_launcher.rs#L517`.
2. The `McpServerConfig` struct (`config/src/mcp_types.rs`) has **16 fields at the pinned tag
   `e363b08c`, none sandbox-related** — verified 2026-08-03 via
   `git show e363b08c:codex-rs/config/src/mcp_types.rs`: `transport`, `auth`, `environment_id`,
   `enabled`, `required`, `supports_parallel_tool_calls`, `disabled_reason`, `startup_timeout_sec`,
   `tool_timeout_sec`, `default_tools_approval_mode`, `enabled_tools`, `disabled_tools`, `scopes`,
   `oauth`, `oauth_resource`, `tools`.

   The nearest-miss field is `default_tools_approval_mode` — worth naming explicitly so it is on the
   record as considered rather than overlooked. Its doc comment is *"Approval mode for tools in this
   server unless a tool override exists"*: it governs **user approval prompts** for tool calls, not
   OS-level sandboxing of the server process. Different mechanism, different layer.

A knob living somewhere I did not search — a managed/enterprise config layer, or a feature flag —
would not have been caught by either search.

> [!note] Correction (2026-08-03)
> An earlier revision of this passage listed 9 fields including `omit_tools_from`, and gave item 1's
> hit count as 11. Both numbers were wrong, and the root cause is worth recording because this
> passage's whole job is proving the search was real: **both searches were run against the working
> checkout at HEAD `7431f10d` rather than the pinned tag** — precisely the version skew §Pins claims
> to control for. `omit_tools_from` is a HEAD-only field that does not exist at `e363b08c`, and the
> rmcp-client hit count is 10 at the pin, not 11. The field list had a second, independent defect:
> the `grep -A 40` used to read it **truncated the struct**, silently dropping seven fields.
>
> Both searches have been re-run at the pin with `git grep <commit>` / `git show <commit>:<path>`,
> which reads from the object database and cannot drift to the working tree. Both conclusions — no
> sandbox-related field, no MCP-sandbox config knob — survived re-verification unchanged; only the
> evidence offered for them was defective. The line-numbered source citations elsewhere in this
> document were independently confirmed against the pin by review and were not affected.

If this holds at runtime (V4), it makes questions 1 and 3 largely moot for our actual integration —
but they still matter for the *other* spawn shapes, for the recovery path if V4 fails, and for
understanding what happens if a future Codex release changes this. So they are answered in full
below.

---

## 2. Question 1 — Can a sandboxed Codex connect to a daemon-owned local IPC socket?

Answered per platform. Short version: **no, on all three, by default.**

### 2a. Linux — blocked by seccomp, and the reason is sharper than expected

**SOURCE-DERIVED.** Linux filesystem isolation is bubblewrap (Landlock is now explicitly legacy —
`codex-rs/linux-sandbox/src/landlock.rs` header: *"Filesystem restrictions are enforced by
bubblewrap in `linux_run_main`. Landlock helpers remain available here as legacy/backup
utilities."*). Network isolation is a **seccomp filter**, and it is the seccomp filter — not
Landlock, not bwrap — that decides the UDS question.

`codex-rs/linux-sandbox/src/landlock.rs#L186-L216`, `NetworkSeccompMode::Restricted`:

```rust
NetworkSeccompMode::Restricted => {
    deny_syscall(&mut rules, libc::SYS_connect);
    deny_syscall(&mut rules, libc::SYS_accept);
    deny_syscall(&mut rules, libc::SYS_bind);
    deny_syscall(&mut rules, libc::SYS_listen);
    ...
    // For `socket` we allow AF_UNIX (arg0 == AF_UNIX) and deny
    // everything else.
    let unix_only_rule = SeccompRule::new(vec![SeccompCondition::new(
        0, SeccompCmpArgLen::Dword, SeccompCmpOp::Ne, libc::AF_UNIX as u64,
    )?])?;
    rules.insert(libc::SYS_socket, vec![unix_only_rule.clone()]);
    rules.insert(libc::SYS_socketpair, vec![unix_only_rule]);
}
```

`deny_syscall` inserts an **empty rule vector, which the comment in the source states is an
unconditional match**, and the filter's match action is `SeccompAction::Errno(libc::EPERM)`.

Read that carefully, because it is easy to get backwards: `socket(AF_UNIX, ...)` **succeeds**, but
`connect()` is denied **unconditionally — for every address family, AF_UNIX included**. So a
sandboxed process can *create* a unix socket and can `socketpair()` with its own children, but it
can never `connect()` to a socket someone else is listening on.

The proxy-routed mode blocks it one step earlier — `socket()` itself fails for anything that is not
AF_INET/AF_INET6, so AF_UNIX never even gets a file descriptor
(`codex-rs/linux-sandbox/src/landlock.rs#L218-L246`, with the source comment: *"deny socket() for
all other families, including AF_UNIX. Only AF_UNIX socketpair() remains available for
process-local IPC because it cannot connect to a socket outside the sandbox"* — the exclusion of
outside-the-sandbox UDS connection is a stated design goal, not an accident).

**The escape hatch is that the filter is not always installed.**
`should_install_network_seccomp()` (`#L96-L103`) returns
`!network_sandbox_policy.is_enabled() || allow_network_for_proxy`. So when the sandbox policy has
**network enabled and no managed proxy**, no seccomp filter is applied at all and `connect()` to a
UDS works normally.

| Linux sandbox posture | `socket(AF_UNIX)` | `connect()` to daemon UDS |
|---|---|---|
| Network enabled, no managed proxy | allowed (no filter installed) | **works** |
| Network disabled (`Restricted`) | allowed | **EPERM** |
| Managed proxy (`ProxyRouted`) | **EPERM** | never reached |

**INFERRED (flagged):** `--unshare-net` is *not* the blocker here. It is only added for
`Isolated`/`ProxyOnly` modes (`codex-rs/linux-sandbox/src/bwrap.rs#L101,L279`), and filesystem-path
AF_UNIX sockets are scoped by the *mount* namespace rather than the network namespace, so they
would survive it. A secondary Linux risk that the checklist must cover is **mount visibility**: the
restricted-read path builds the filesystem from `--tmpfs /` plus scoped `--ro-bind` mounts
(`bwrap.rs#L361` comment block), so a socket at e.g. `/run/user/1000/manifoldd.sock` may simply be
absent from the sandbox's filesystem view — which would surface as `ENOENT`, not `EPERM`. Abstract-
namespace (`@`-prefixed) sockets *are* network-namespace scoped and would additionally break under
`--unshare-net`; **`manifoldd` should therefore use a filesystem-path UDS, never an abstract one.**

### 2b. macOS — blocked by a closed-by-default Seatbelt profile, with a real allowlist

**SOURCE-DERIVED.** The base profile is closed by default —
`codex-rs/sandboxing/src/seatbelt_base_policy.sbpl#L8`:

```lisp
(deny default)
```

Neither the base profile nor the network profile
(`codex-rs/sandboxing/src/seatbelt_network_policy.sbpl`) grants any AF_UNIX access. The network
profile allows only `AF_SYSTEM` sockets plus a mach-lookup list. So AF_UNIX connect falls through to
`(deny default)`.

Unlike Linux, macOS has a **first-class, documented allowlist** for exactly our use case. In
`codex-rs/sandboxing/src/seatbelt.rs`, `unix_socket_policy()` emits:

```lisp
(allow system-socket (socket-domain AF_UNIX))
(allow network-bind (local unix-socket (subpath (param "UNIX_SOCKET_PATH_0"))))
(allow network-outbound (remote unix-socket (subpath (param "UNIX_SOCKET_PATH_0"))))
```

…driven by config `network.allow_unix_sockets = ["/path/to/dir"]` (or the blunt
`dangerously_allow_all_unix_sockets`). The default is
`UnixDomainSocketPolicy::Restricted { allowed: vec![] }` — i.e. **empty allowlist, nothing
permitted**. Note the rule uses `subpath`, so allowlisting the *directory* covers sockets created
beneath it, which suits a daemon that mints per-session socket paths.

That the Codex authors emit *both* `system-socket (socket-domain AF_UNIX)` **and**
`network-outbound (remote unix-socket ...)` is itself evidence that both are required for a
successful connect under Seatbelt; we did not independently verify that both are load-bearing.

**A second macOS finding worth carrying into 2.4:** the base profile explicitly supports PTYs, and
explicitly anticipates a PTY created *outside* the sandbox being used inside it —
`seatbelt_base_policy.sbpl#L105-L114`:

```lisp
; allow openpty()
(allow pseudo-tty)
(allow file-read* file-write* file-ioctl (literal "/dev/ptmx"))
...
; PTYs created before entering seatbelt may lack the extension; allow ioctl
; on those slave ttys so interactive shells detect a TTY and remain functional.
(allow file-ioctl (regex #"^/dev/ttys[0-9]+"))
```

That comment describes precisely the daemon-spawns-Codex shape: `manifoldd` opens the PTY, then the
sandboxed process inherits the slave fd and can still `ioctl` it. **INFERRED (flagged):** this
suggests inherited-fd shapes fare much better under Seatbelt than connect-out shapes, because an
already-open descriptor bypasses the connect-time check entirely.

### 2c. Windows — MEASURED, and both transports are blocked

**SOURCE-DERIVED first:** on Windows the sandbox is **off unless explicitly enabled**.
`get_platform_sandbox()` (`codex-rs/sandboxing/src/manager.rs#L60-L74`) returns `None` on Windows
unless `windows_sandbox_enabled`, and `WindowsSandboxLevel` is
`#[default] Disabled` (`codex-rs/protocol/src/config_types.rs#L279-L284`). So in a stock Windows
Codex session, shell commands are not sandboxed at all.

**MEASURED** — when the sandbox *is* engaged via `codex sandbox`, a connect-out to a named pipe
owned by an unsandboxed Node "daemon" is denied:

```
=== TEST: client UNDER codex sandbox ===
CLIENT_RESULT=DENIED code=EPERM errno=-4048 syscall=connect msg=connect EPERM \\.\pipe\manifoldd-spike
```

**MEASURED control (proves the instrument is live, not a dead test):** the same sandbox invocation
denies a filesystem write outside the workspace, so the sandbox was genuinely engaged —

```
=== SANDBOX LIVENESS CONTROL: write outside workspace ===
Error: EPERM: operation not permitted, open 'C:\Windows\System32\manifold_probe.txt'
```

**MEASURED control (proves the pipe itself works):** the identical client run *without* the sandbox
succeeds against the same server —

```
=== CONTROL: client UNSANDBOXED ===
CLIENT_RESULT=CONNECTED reply=PONG:PING
```

**MEASURED — loopback TCP is blocked too, by a different mechanism:**

```
=== CONTROL unsandboxed ===   TCP_RESULT=CONNECTED PONG
=== UNDER codex sandbox ===   TCP_RESULT=DENIED code=ECONNREFUSED syscall=connect
```

Note the different errno: named pipe → `EPERM` (restricted-token ACL), loopback TCP →
`ECONNREFUSED`. **SOURCE-DERIVED** attribution for the TCP case: Codex installs explicit Windows
Firewall outbound block rules, including one named
`codex_sandbox_offline_block_loopback_tcp` — `codex-rs/windows-sandbox-rs/src/bin/setup_main/win/firewall.rs#L33-L41`.
That file also contains `blocked_loopback_tcp_remote_ports(proxy_ports)` (`#L422`) and an
`codex_sandbox_offline_allow_loopback_proxy` rule, i.e. **the blocked set is the complement of the
allowed proxy ports** — so a specific loopback TCP port *can* be allowed through, via proxy config.

**INFERRED (unproven negative — flagged):** I found no equivalent named-pipe allowlist. Two searches
over `windows-sandbox-rs/src/`: `allow_pipe|pipe_allow|allowed_pipe|npfs|\\.\pipe` returned **zero**
hits, and every non-test `pipe`/`Pipe` mention is the sandbox's own stdio plumbing (`open_pipe`,
`PipeSpawnHandles`, `spawn_process_with_pipes`, the elevated runner's parent↔child IPC) rather than
a policy table for third-party pipes. This is consistent with the mechanism: the named-pipe denial
is a **restricted-token ACL check**, not a rule table like the firewall, so there is no natural
place for an allowlist to live. But absence across two greps of one crate is weaker evidence than
the positive firewall citation above, and it does not rule out a pipe being reachable by other
means (e.g. an explicit ACL grant to the sandbox SID by the daemon itself).

**Surprise worth flagging:** the brief anticipated that Codex might not sandbox on Windows at all.
The truth is more interesting — Codex ships a genuinely capable Windows sandbox
(`windows-sandbox-rs`: restricted tokens, per-user ACLs, private desktops, firewall rules, and its
own `conpty/` module), it is simply **off by default**. Treating "Windows = no sandbox" as durable
would be a mistake; it is a default, not an architecture.

---

## 3. Question 2 — Does the sandbox distinguish MCP-spawned children from connect-out?

**Yes, categorically — SOURCE-DERIVED.** They are not two settings of one mechanism; they are two
different code paths that never meet:

| Path | Launcher | Sandboxed? |
|---|---|---|
| Model's shell tool-call | `codex-rs/sandboxing/src/spawn.rs::spawn_process` → `SandboxType` dispatch | **Yes** |
| Local stdio MCP server | `rmcp-client/src/stdio_server_launcher.rs#L263` bare `Command::new` | **No** |
| Executor/remote MCP server | same file `#L517`, `sandbox: None` | **No** |

The distinction is a trust boundary, not a transport detail: **the sandbox constrains what the
*model* asks to run, not what the *user configured* Codex to launch.** An MCP server named in
`config.toml` inherits Codex's own authority.

**MEASURED partial:** `codex mcp add` / `codex mcp list` work without authentication and register
the server correctly, but **neither spawns it** — the child is only launched when a session starts,
which does require auth. So the "MCP child is unsandboxed" claim is source-derived only; §6-V4
converts it.

---

## 4. Question 3 — Actual denial messages

| Platform | Shape | Denial | Label |
|---|---|---|---|
| Windows | named-pipe connect, sandbox on | `connect EPERM \\.\pipe\...` (`errno=-4048`) | **MEASURED** |
| Windows | loopback TCP connect, sandbox on | `ECONNREFUSED` on `connect` | **MEASURED** |
| Windows | file write outside workspace | `EPERM: operation not permitted` | **MEASURED** |
| Linux | UDS connect, network disabled | `EPERM` on `connect` (filter action `Errno(EPERM)`) | SOURCE-DERIVED |
| Linux | UDS socket, proxy-routed | `EPERM` on `socket` | SOURCE-DERIVED |
| Linux | UDS path masked by bwrap mounts | `ENOENT` on `connect` | **INFERRED** |
| macOS | UDS connect, no allowlist | Seatbelt `(deny default)`; `deny network-outbound` in `log stream` | SOURCE-DERIVED |

macOS denial text was **not** captured — it needs a Mac. Codex ships the tool to capture it:
`codex sandbox --log-denials` (`codex-rs/cli/src/lib.rs#L89-L91`: *"capture macOS sandbox denials
via `log stream` and print them after exit"*).

---

## 5. Question 4 — Which spawn shape survives? → **Recommendation for 2.3**

**Recommended: Codex spawns `manifoldd` as a stdio MCP server. Adopt it — it does not need the
Linux/macOS run to proceed, but it is contingent on checklist row V4, and if V4 fails this
recommendation collapses and Wave 1 should halt.**

| Shape | Verdict | Basis |
|---|---|---|
| **Codex spawns `manifoldd` as stdio MCP server** | ⚠️ **predicted to work on all 3 platforms — pending V4** | SOURCE-DERIVED (§1); spawn path has no sandbox wrapper |
| Codex connects OUT to a daemon socket | ❌ blocked by default everywhere | MEASURED (Win), SOURCE-DERIVED (Linux/macOS) |
| `manifoldd` spawns Codex | ⚠️ plausible, unvalidated | INFERRED from Seatbelt PTY rules (§2b) |

This is a **recommendation I can make now**, and it is deliberately the *weakest* claim that still
decides 2.3. It rests on a spawn path I read rather than on reasoning about policy semantics, which
is the more direct kind of source evidence — but it is still SOURCE-DERIVED, still unobserved at
runtime, and V4 is exactly the test that could falsify it. It is a prediction, not a fact.

**Consequences 2.3 must design to:**

1. **The stdio MCP transport is the contract.** Task 2.12 already specifies `rmcp` with
   `transport-io` (stdio). Keep it. Do not introduce a "Codex dials the daemon's socket" path — it
   is the one shape the sandbox actively forbids.
2. **Reconcile a real tension with 2.3's own acceptance criteria.** Task 2.3 specifies local IPC via
   `interprocess` local sockets, and task 2.14 has Codex as a client. Those are only compatible if
   **Codex is not an IPC-socket client.** The resolution: `manifoldd` keeps its `interprocess`
   socket for *its own* CLI/UI clients (`manifold status`, `stop`, `kill` — all unsandboxed), and
   Codex reaches the same daemon through a **thin stdio MCP shim that Codex spawns**, which then
   connects to the daemon socket on Codex's behalf. The shim is unsandboxed, so its connect
   succeeds. **This keeps one daemon and one session registry while giving Codex a sandbox-proof
   door.** Design 2.3's protocol so an out-of-process shim is a first-class client, not an
   afterthought.
3. **Use a filesystem-path UDS, never an abstract socket** (§2a) — abstract sockets are
   network-namespace scoped and lose to `--unshare-net`.
4. **Do not rely on loopback TCP as the fallback.** MEASURED: it is blocked on Windows when the
   sandbox is on, and it is the transport most likely to be firewalled in managed environments.
5. **Treat "Windows has no sandbox" as a default, not a guarantee** (§2c).

**Where I still need the Linux/macOS run:** the shape recommendation is safe without it, but the
*fallback* shapes are not. If a future Codex release sandboxes MCP servers, item 2's shim dies, and
the recovery path (allowlisting the socket via `network.allow_unix_sockets` on macOS, enabling
network policy on Linux) is entirely source-derived and unproven. §6 is the insurance.

---

## 6. Validation checklist

Exact commands for a macOS or Linux machine. `codex sandbox` needs **no account, no API key, and no
payment** — it only runs a local command under the sandbox — so this checklist is runnable by
anyone with the CLI installed. Run every case with its control; a case without its control proves
nothing.

Setup (both platforms), using a trivial UDS echo server:

```bash
npm install -g @openai/codex        # or use an existing install
mkdir -p /tmp/manifold-spike && cd /tmp/manifold-spike
cat > uds-server.js <<'EOF'
const net=require('net'),fs=require('fs');
try{fs.unlinkSync('/tmp/manifold-spike/d.sock')}catch{}
net.createServer(s=>s.on('data',()=>s.write('PONG\n')))
   .listen('/tmp/manifold-spike/d.sock',()=>console.log('LISTENING'));
EOF
cat > uds-client.js <<'EOF'
const net=require('net');
const s=net.connect('/tmp/manifold-spike/d.sock',()=>s.write('PING\n'));
s.on('data',b=>{console.log('RESULT=CONNECTED');process.exit(0)});
s.on('error',e=>{console.log('RESULT=DENIED code='+e.code+' syscall='+e.syscall);process.exit(1)});
setTimeout(()=>{console.log('RESULT=TIMEOUT');process.exit(2)},8000);
EOF
node uds-server.js &   # leave running for all cases
```

| # | Case | Command | Expected if source-derived claim holds |
|---|---|---|---|
| **V0** | **Control: unsandboxed connect** | `node uds-client.js` | `RESULT=CONNECTED` — *if this fails, every other row is meaningless* |
| **V1** | **Control: sandbox is live** (macOS) | `codex sandbox -- touch /etc/manifold_probe` | denied — proves the sandbox engaged |
| **V2** | macOS: UDS denied by default | `codex sandbox --log-denials -- node uds-client.js` | `RESULT=DENIED`; `log stream` shows a `network-outbound` / `system-socket` deny naming the socket. **Capture the verbatim text — §4 has a gap here.** |
| **V3** | macOS: allowlist re-opens it | `codex sandbox --allow-unix-socket /tmp/manifold-spike -- node uds-client.js` | `RESULT=CONNECTED` — confirms `unix_socket_policy()` works and gives 2.3 a real recovery path |
| **V4** | **MCP children are unsandboxed** (both OS) | `codex mcp add probe -- node /tmp/manifold-spike/uds-client.js`, then start any session so the server spawns; inspect its output | connect **succeeds** → §1 and the whole recommendation confirmed. **This is the single most load-bearing row.** Needs auth (session start); V0–V3 do not. |
| **V5** | Linux: network-disabled → EPERM | `codex sandbox --sandbox-state-disable-network -- node uds-client.js` | `RESULT=DENIED code=EPERM syscall=connect` — confirms the unconditional `SYS_connect` deny |
| **V6** | Linux: network-enabled → no filter | `codex sandbox -- node uds-client.js` (network left on) | `RESULT=CONNECTED` — confirms `should_install_network_seccomp()` gating |
| **V7** | Linux: abstract socket dies, path socket lives | repeat V6 with the server on `@manifold-spike` | abstract **fails** where path socket succeeded → justifies the "never abstract" rule |
| **V8** | Linux: mount visibility | put the socket under a path excluded from the sandbox's read roots | `ENOENT` not `EPERM` → confirms the INFERRED mount-masking risk in §2a |
| **V9** | macOS: inherited PTY fd survives | open a PTY outside the sandbox, pass the slave fd into `codex sandbox`, `ioctl(TIOCGWINSZ)` | succeeds → confirms the §2b inference and unlocks daemon-spawns-Codex as a real fallback |

**If V4 fails** (MCP children *are* sandboxed), the recommendation in §5 collapses and 2.3 must not
start until V3/V6 establish the allowlist recovery path. That is the one outcome that should halt
Wave 1.

---

## 7. Surprises

1. **The sandbox never applied to our integration in the first place.** The question the brief
   framed as the phase's central risk turns out to be scoped away by a trust boundary: Codex
   sandboxes model output, not user configuration. The risk was real but aimed one layer off.
2. **`connect()` is denied unconditionally on Linux, not per-family.** The adjacent code carefully
   allows `socket(AF_UNIX)`, which reads at a glance like UDS is permitted. It is not — the
   allowance only enables `socketpair()` for process-local IPC. This is exactly the kind of thing
   that would have produced a confident wrong answer from documentation alone.
3. **Codex has a serious Windows sandbox that is off by default** — restricted tokens, ACLs, private
   desktops, firewall rules, and its own ConPTY module. The brief's expectation that Windows tools
   skip sandboxing is out of date.
4. **`windows-sandbox-rs/src/conpty/` exists** and is worth a look for **spike 2.2** — an
   independent production ConPTY implementation to compare against `portable-pty`. Flagging for the
   2.2 owner; out of scope here.
5. **macOS Seatbelt explicitly anticipates externally-created PTYs** (§2b) — a strong hint that
   daemon-owned-PTY shapes were designed for, which is more encouraging for Phase 2's architecture
   than anything else in the profile.
6. **Named pipe and loopback TCP fail with different errnos** (`EPERM` vs `ECONNREFUSED`) because
   two different mechanisms enforce them. Anything in 2.3 that diagnoses transport failures should
   not assume one error shape.

## 8. Reproduction notes

- Source: `git clone --depth 1 https://github.com/openai/codex`; the full checkout fails on Windows
  (invalid filenames), so `git sparse-checkout set codex-rs` is required.
- The measured runs used `CODEX_HOME` pointed at a scratchpad directory, so the machine's real
  `~/.codex` was never read or written. The temporary `probe` MCP entry was removed and both test
  servers were stopped.
- No account was created, no credential was supplied, and nothing was spent. `codex sandbox`,
  `codex mcp add/list/remove`, and `--help` all ran unauthenticated; only session start would have
  required auth, which is why V4 is deferred to the checklist.
