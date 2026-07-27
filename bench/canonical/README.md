# Canonical command fixtures

Raw, ground-truth captures of 5 canonical noisy commands, as Claude Code's Bash tool would
actually see them: spawned via redirection with no TTY/PTY attached, stdout and stderr captured
separately. These feed Manifold's shaping/compression benchmarks (task 0.6). Nothing here is
truncated or cleaned up -- `raw.stdout.txt` / `raw.stderr.txt` / `exit-code.txt` are exactly what
the process wrote.

See `manifest.json` for exact commands, environment versions, byte sizes, and sha256 checksums
of every raw file.

## Capture method

Every command was run as:

```bash
<cmd> > raw.stdout.txt 2> raw.stderr.txt
echo $? > exit-code.txt
```

No pty, no script(1), no color-forcing flags -- just plain shell redirection, matching how the
Bash tool invokes subprocesses.

## Fixtures

### npm-install

Scratch npm project (`package.json`: express, lodash, axios, moment, chalk + devDependency
jest). `npm install` was run once to generate `package-lock.json` (354 packages), then
`node_modules` was deleted and `npm install --no-audit --no-fund` was re-run and captured.
Output is short (2 stdout lines, 2 stderr deprecation warnings) -- npm drops its progress-bar
noise once stdout isn't a TTY, so this thinness is realistic, not a truncation bug.

Re-capture:
```bash
cd <scratch>/npm-project
rm -rf node_modules
npm install --no-audit --no-fund > raw.stdout.txt 2> raw.stderr.txt
echo $? > exit-code.txt
```

### pytest-verbose

Scratch Python project, two test files (`tests/test_math_ops.py`, `tests/test_strings.py`),
15 tests total: 13 passing, 2 deliberately-wrong assertions that fail with real tracebacks.
pytest 9.1.1 in a local venv.

Re-capture:
```bash
cd <scratch>/pytest-project
./.venv/Scripts/python.exe -m pytest -v > raw.stdout.txt 2> raw.stderr.txt
echo $? > exit-code.txt
```

### docker-build -- BLOCKED

Dockerfile (`fixtures/docker-build/Dockerfile`): `FROM python:3.12-slim` + 4 `RUN` layers (apt
install curl, pip install requests/flask, pip install numpy/pandas, generate+list 20 app files).
The Docker daemon was reachable, but pulling `python:3.12-slim` failed three times (1 build + 2
pulls) with transient CDN blob-copy errors from `production.cloudfront.docker.com` -- a
different layer failed each time, pointing at network flakiness rather than anything in the
Dockerfile. See `fixtures/docker-build/BLOCKED.md` for the full error text.

Re-capture once the registry is stable:
```bash
cd bench/canonical/fixtures/docker-build
docker build --no-cache --progress=plain -t canonical-fixture:latest . > raw.stdout.txt 2> raw.stderr.txt
echo $? > exit-code.txt
```

### git-log-stat

Pinned public fixture: a shallow clone of `chalk/chalk` at HEAD `678e5505458d0cf40134e205aed4454e0eeac45c`
(`git clone --depth 50 https://github.com/chalk/chalk`), then `git log --stat -n 30` at that
commit.

Re-capture (reproducible as long as GitHub keeps this SHA reachable):
```bash
git clone --depth 50 https://github.com/chalk/chalk chalk-repo
cd chalk-repo
git checkout 678e5505458d0cf40134e205aed4454e0eeac45c   # if the shallow HEAD has since moved
git log --stat -n 30 > raw.stdout.txt 2> raw.stderr.txt
echo $? > exit-code.txt
```

### tsc-build-verbose

Small 3-project TS solution with project references: `pkg-core` (base types/helpers) <-
`pkg-utils` (depends on core) <- `pkg-app` (entrypoint, depends on both). Root `tsconfig.json`
only lists `references`. TypeScript 5.9.3 installed locally, run via `npx`.

The roadmap's primary command, `npx tsc --build --verbose --force`, produced thin output (18
lines -- just "is being forcibly rebuilt" / "Building project" per sub-project, no per-file
diagnostics). Per the fallback instruction, `npx tsc --build --force --extendedDiagnostics` was
also captured (119 lines, much richer) and is used as **the fixture** (`raw.*`). The thinner
`--verbose --force` run is kept alongside as `verbose-fallback.*` for reference.

Re-capture:
```bash
cd <scratch>/ts-project
npm install   # installs local typescript devDependency
rm -f pkg-core/tsconfig.tsbuildinfo pkg-utils/tsconfig.tsbuildinfo pkg-app/tsconfig.tsbuildinfo
npx tsc --build --force --extendedDiagnostics > raw.stdout.txt 2> raw.stderr.txt
echo $? > exit-code.txt
# optional fallback comparison:
npx tsc --build --verbose --force > verbose-fallback.stdout.txt 2> verbose-fallback.stderr.txt
echo $? > verbose-fallback.exit-code.txt
```
