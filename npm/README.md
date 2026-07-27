# manifold-mfd

Manifold is a headless shaping layer for Claude Code's Bash tool output. It stores every command's
raw output locally, hands the model a smaller version, and gives it a way to fetch back whatever
was elided.

```bash
npm install -g manifold-mfd
mfd init        # registers the hooks (user scope) and prints the one `claude mcp add` line
mfd uninstall   # removes them again; never touches your stored output
```

## Two binaries, and you need both

| Binary | What it is |
|---|---|
| `mfd` | the PostToolUse hook, spawned once per Bash tool call |
| `mfd-mcp` | the MCP server that recovers what shaping elided |

An install with only the first shapes output down and cannot give any of it back. This package
installs both, by two routes: `optionalDependencies` per platform, and a `postinstall` fallback for
when npm silently skips them (see below).

## ⚠️ Before you install a hook layer: what hooks can do

**A project-local `.claude/settings.json` executes its hooks without waiting for the trust
dialog.** Live-verified on Claude Code 2.1.220: opening an untrusted workspace makes Claude Code
ignore that file's `permissions.allow` — and run its hooks anyway. The permission half of the file
is gated on trust; the code-execution half is not.

So cloning a repository and opening it is enough for a hook it ships to run on your machine. This
is a property of the platform, not of Manifold, and it is true whether or not Manifold is
installed. You are being told because this package is asking you to install a hook layer.

**What Manifold does about it:** `mfd init` registers at **user scope only**. It never writes a
project-local settings file, and never adds a `.mcp.json` to a repository you are working in.
Manifold should not add another such file to the world, and a terminal *layer* has no business
editing the projects it observes or turning up in your diffs.

**What you should do about it:** treat a `.claude/settings.json` in a cloned repository the way you
would treat a `Makefile` you are about to run — read it before you open the project.

## What Manifold keeps on your machine

The hook writes the **raw, unredacted** output of every Bash command it shapes to
`~/.manifold/buf/<tool_use_id>/`, before it removes anything. That store is what makes shaping
safe: nothing leaves the model's view that has not first been made recoverable.

- **Raw on purpose.** Redaction is applied on the way *out* — to the replacement the model reads,
  and to every recovery response — never on the way in. Redaction protects LLM context, not local
  forensics.
- **Not a new exposure class.** Claude Code already persists full, unredacted tool output to disk
  in the same trust domain — `transcript_path` is in every hook payload. Manifold duplicates an
  existing local record rather than creating the first one. That is a reason to be unsurprised,
  not a reason to be careless, so it is stated rather than implied.
- **Bounded.** 8 MiB per buffer; oldest-first eviction above 500 buffers or 512 MiB, behind a floor
  of the 100 most recent, never evicting a buffer from the session doing the pruning.
- **Uninstall does not delete it.** `mfd uninstall` prints the path and the command to remove it.

Controls: `MANIFOLD_DISABLE=1` turns the hook into a no-op that writes nothing.
`MANIFOLD_NO_REDACT=1` disables redaction of the model-facing text. `MANIFOLD_HOME` relocates the
store.

## If the binaries did not install

`optionalDependencies` is the primary route. npm can silently skip optional dependencies when the
lockfile was generated on a different platform ([npm/cli#4828]) — the ordinary shape of a team
repo, not an exotic case — so a `postinstall` script fetches the release archive as a fallback. It
verifies a SHA-256 from the release's checksum manifest before writing anything, over HTTPS with
certificate verification on, and refuses an archive missing either binary.

If both routes fail, the `mfd` command tells you so and names the fix:

```bash
npm install manifold-mfd-<platform>-<arch> --no-save
```

The postinstall never fails your install: aborting an entire `npm install` because an optional
accelerator could not be fetched is disproportionate, so it reports and exits 0.

[npm/cli#4828]: https://github.com/npm/cli/issues/4828

## License

MIT
