#!/bin/sh
# Run an inspected project command with external storage defaults.
export PYTHONDONTWRITEBYTECODE=1
exec /opt/homebrew/bin/python3 - "$@" 3<&0 <<'PYTHON'
import hashlib
import os
from pathlib import Path
import shutil
import sys
import tempfile

root = Path('/Volumes/External 256/Projects/Agentic Terminal')
volume = Path('/Volumes/External 256')

def refuse(message):
    raise SystemExit('external-env: ' + message)

if not volume.is_mount() or volume.resolve() != volume:
    refuse('expected external volume is not mounted at its configured path')
if not root.is_dir() or root.resolve() != root:
    refuse('project root is missing or resolves to a different location')
if root.stat().st_dev != volume.stat().st_dev:
    refuse('project root is not on the external volume')
if not Path.cwd().resolve().is_relative_to(root):
    refuse('working directory must be inside the external project root')
if shutil.disk_usage(root).free < 2 * 1024**3:
    refuse('less than 2 GiB free; check space required before continuing')
if len(sys.argv) < 2:
    refuse('supply a command, for example: ./scripts/external-env.sh cargo test --locked')

# Separate artifacts for source checkouts while sharing downloaded dependencies.
cwd = Path.cwd().resolve()
checkout = next((p for p in (cwd, *cwd.parents)
                 if p.is_relative_to(root) and (p / '.git').exists()), root)
checkout_id = hashlib.sha256(os.fsencode(checkout)).hexdigest()[:12]
target = root / '.storage/target' / checkout_id

env = os.environ.copy()
paths = {
    'TMPDIR': root / 't',
    'TMP': root / 't',
    'TEMP': root / 't',
    'CARGO_HOME': root / '.storage/cargo',
    'CARGO_TARGET_DIR': target,
    'CARGO_BUILD_TARGET_DIR': target,
    'CARGO_TARGET_TMPDIR': root / 't',
    'CARGO_INSTALL_ROOT': root / '.storage/cargo-install',
    'RUSTUP_HOME': root / '.storage/rustup',
    'XDG_CACHE_HOME': root / '.storage/xdg/cache',
    'XDG_DATA_HOME': root / '.storage/xdg/data',
    'XDG_STATE_HOME': root / '.storage/xdg/state',
    'XDG_CONFIG_HOME': root / '.storage/xdg/config',
    'XDG_RUNTIME_DIR': root / '.storage/xdg/run',
    'MANIFOLD_HOME': root / '.storage/manifold',
    'ZDOTDIR': root / '.storage/shell/zsh',
    'HISTFILE': root / '.storage/shell/zsh/.zsh_history',
    'npm_config_cache': root / '.storage/node/npm-cache',
    'npm_config_prefix': root / '.storage/node/npm-prefix',
    'npm_config_userconfig': root / '.storage/node/npmrc',
    'npm_config_store_dir': root / '.storage/node/pnpm-store',
    'PNPM_HOME': root / '.storage/node/pnpm',
    'YARN_CACHE_FOLDER': root / '.storage/node/yarn-cache',
    'YARN_GLOBAL_FOLDER': root / '.storage/node/yarn-global',
    'COREPACK_HOME': root / '.storage/node/corepack',
    'NODE_REPL_HISTORY': root / '.storage/node/repl-history',
    'PIP_CACHE_DIR': root / '.storage/python/pip-cache',
    'PIP_TARGET': root / '.storage/python/packages',
    'PYTHONUSERBASE': root / '.storage/python/user',
    'PYTHONPYCACHEPREFIX': root / '.storage/python/bytecode',
    'UV_CACHE_DIR': root / '.storage/python/uv-cache',
    'UV_PYTHON_INSTALL_DIR': root / '.storage/python/uv-python',
    'UV_TOOL_DIR': root / '.storage/python/uv-tools',
    'UV_TOOL_BIN_DIR': root / '.storage/python/uv-bin',
    'UV_PROJECT_ENVIRONMENT': root / '.storage/python/venv',
    'VIRTUALENV_OVERRIDE_APP_DATA': root / '.storage/python/virtualenv',
    'PLAYWRIGHT_BROWSERS_PATH': root / '.storage/browsers/playwright',
    'PUPPETEER_CACHE_DIR': root / '.storage/browsers/puppeteer',
    'CCACHE_DIR': root / '.storage/compiler/ccache',
    'SCCACHE_DIR': root / '.storage/compiler/sccache',
    'CLANG_MODULE_CACHE_PATH': root / '.storage/compiler/clang',
}
# Validate existing ancestors and symlinks before mkdir can follow any of them.
for path in [root / '.storage', *paths.values()]:
    if not path.resolve().is_relative_to(root):
        refuse('managed path escapes the project root: ' + str(path))
for tree in (root / '.storage', root / 't'):
    if tree.exists():
        for parent, directories, files in os.walk(tree, followlinks=False):
            for name in directories + files:
                path = Path(parent) / name
                if path.is_symlink() and not path.resolve().is_relative_to(root):
                    refuse('managed symlink escapes the project root: ' + str(path))

# Execute the installed binaries directly; never use a rustup proxy to acquire a toolchain.
toolchains = Path.home() / '.rustup/toolchains'
installed = [toolchains / '1.96-aarch64-apple-darwin', toolchains / 'stable-aarch64-apple-darwin']
toolchain = next((p for p in installed if all((p / 'bin' / n).is_file()
                 for n in ('cargo', 'rustc', 'rustdoc'))), None)
if toolchain is None:
    refuse('no supported installed Rust toolchain; arrange an external installation first')
env['PATH'] = str(toolchain / 'bin') + os.pathsep + env.get('PATH', '')
env['RUSTC'] = str(toolchain / 'bin/rustc')
env['RUSTDOC'] = str(toolchain / 'bin/rustdoc')
env['PYTHONDONTWRITEBYTECODE'] = '1'
# An inherited compiler wrapper can connect to an existing internally stored cache daemon.
env.pop('RUSTC_WRAPPER', None)
env.pop('RUSTC_WORKSPACE_WRAPPER', None)
for key in ('CARGO_BUILD_RUSTC', 'CARGO_BUILD_RUSTC_WRAPPER',
            'CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER', 'CARGO_BUILD_RUSTDOC'):
    env.pop(key, None)
for key in list(env):
    if key.lower() in {name.lower() for name in paths}:
        del env[key]
file_paths = {'npm_config_userconfig', 'NODE_REPL_HISTORY', 'HISTFILE'}
for key, path in paths.items():
    directory = path.parent if key in file_paths else path
    directory.mkdir(parents=True, exist_ok=True)
    env[key] = str(path)
with tempfile.TemporaryFile(dir=paths['TMPDIR']) as probe:
    probe.write(b'external storage write probe\n')
    probe.flush()
paths['XDG_RUNTIME_DIR'].chmod(0o700)
os.dup2(3, 0)
os.close(3)
os.execvpe(sys.argv[1], sys.argv[1:], env)
PYTHON
