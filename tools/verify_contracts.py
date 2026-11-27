# Module: hex_toolkit.tools.verify_contracts
# Purpose: Run the test suite and record which contract checks passing tests verify.
# Created: 2026-11-13
# Architecture: Runs one memory-capped cargo test on a private Xvfb display, session bus and
# scratch HOME, then maps per-test outcomes through reports/test_contracts.json. A check is verified
# when every test mapped to it passed at the current source fingerprint; results go to
# reports/test_results.json, reports/verified_summary.json and the catalog evidence fields.

import argparse
import importlib.util
import json
import os
import re
import subprocess
import tempfile
from datetime import datetime
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# Library output written straight to stderr can land between "..." and the status, pushing the
# status to the start of a later line (never past the next "test " line).
TEST_LINE = re.compile(r'^test (\S+) \.\.\. (?:(?!test )[^\n]*\n)*?(ok|FAILED|ignored)\b', re.M)
KEPT_RUNS = 10
# One from-scratch test build peaks near 12 GB and links per test binary; a capped scope makes
# the kernel stop this build instead of the desktop when memory runs out.
MEMORY_LIMIT = '24G'
LAVAPIPE_ICD = '/usr/share/vulkan/icd.d/lvp_icd.json'
MESA_EGL_VENDOR = '/usr/share/glvnd/egl_vendor.d/50_mesa.json'
BUILD_JOBS = '6'
VERIFY_DIR = Path.home() / '.cache/hextk-verify'
TARGET_DIR = VERIFY_DIR / 'target'


def load_refresh():
    spec = importlib.util.spec_from_file_location('refresh_progress', ROOT / 'tools/refresh_progress.py')
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def source_identity(refresh):
    identity = {}
    for folder in ('src', 'vendor', 'tests', 'examples'):
        for path in sorted((ROOT / folder).rglob('*')):
            if path.is_file():
                identity[path.relative_to(ROOT).as_posix()] = refresh.digest(path)
    for name in ('Cargo.toml', 'Cargo.lock'):
        identity[name] = refresh.digest(ROOT / name)
    records = ''.join(f'{path}:{value}\n' for path, value in sorted(identity.items()))
    return identity, refresh.hashlib.sha256(records.encode()).hexdigest()


def run_tests(command, log_path):
    home = Path(os.environ.get('HOME', '~')).expanduser()
    environment = dict(os.environ)
    environment.setdefault('CARGO_HOME', str(home / '.cargo'))
    environment.setdefault('RUSTUP_HOME', str(home / '.rustup'))
    environment.setdefault('CARGO_TARGET_DIR', str(TARGET_DIR))
    VERIFY_DIR.mkdir(parents=True, exist_ok=True)
    # The scratch HOME lives on disk under the verification folder, which test guards require.
    with tempfile.TemporaryDirectory(prefix='home-', dir=VERIFY_DIR) as scratch:
        # Tests may read or write user files (bookmarks, mimeapps.list); keep them private.
        for key, sub in (('HOME', ''), ('XDG_CONFIG_HOME', '.config'),
                         ('XDG_DATA_HOME', '.local/share'), ('XDG_CACHE_HOME', '.cache')):
            path = Path(scratch, sub)
            path.mkdir(parents=True, exist_ok=True)
            environment[key] = str(path)
        environment.pop('WAYLAND_DISPLAY', None)
        # A private session bus keeps D-Bus registrations off the user's desktop session.
        environment.pop('DBUS_SESSION_BUS_ADDRESS', None)
        environment.pop('PULSE_SERVER', None)
        # Hide the user's sound server and keep Vulkan and GL on the software drivers. The runtime
        # folder is set inside the scope, because systemd-run itself needs the real one.
        runtime = Path(scratch, 'run')
        runtime.mkdir(mode=0o700)
        # The private bus has no service directories, so no test can D-Bus-activate a desktop
        # service (notification daemon, portal); names are owned only by processes on the bus.
        bus_config = Path(scratch, 'session-bus.conf')
        bus_config.write_text(
            '<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"\n'
            ' "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">\n'
            f'<busconfig><type>session</type><keep_umask/><listen>unix:tmpdir={runtime}</listen>'
            '<auth>EXTERNAL</auth><policy context="default"><allow send_destination="*" '
            'eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>\n')
        isolation = ['env', f'XDG_RUNTIME_DIR={runtime}', f'VK_DRIVER_FILES={LAVAPIPE_ICD}',
                     f'VK_ICD_FILENAMES={LAVAPIPE_ICD}', 'LIBGL_ALWAYS_SOFTWARE=1',
                     'GALLIUM_DRIVER=llvmpipe', f'__EGL_VENDOR_LIBRARY_FILENAMES={MESA_EGL_VENDOR}']
        wrapper = ['systemd-run', '--user', '--scope', '-q', '-p', f'MemoryMax={MEMORY_LIMIT}',
                   '-p', 'MemorySwapMax=0', 'nice', '-n', '10', *isolation,
                   'dbus-run-session', f'--config-file={bus_config}', '--', 'xvfb-run', '-a', '-s', '-screen 0 1280x1024x24']
        result = subprocess.run([*wrapper, *command], cwd=ROOT, env=environment,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    log_path.parent.mkdir(parents=True, exist_ok=True)
    log_path.write_text(result.stdout)
    return result.returncode, result.stdout


def outcomes(log):
    result = {}
    for name, status in TEST_LINE.findall(log):
        # A name seen in several binaries counts as passed only if every run passed.
        if result.get(name) != 'FAILED':
            result[name] = status
    return result


def check_status(mappings, tests):
    pairs = {}
    for name, targets in mappings.items():
        for contract, check in targets:
            pairs.setdefault((contract, check), []).append(name)
    verified, failed = {}, {}
    for pair, names in pairs.items():
        states = [tests.get(name) for name in names]
        if 'FAILED' in states:
            failed[pair] = names
        elif states and all(state == 'ok' for state in states):
            verified[pair] = names
    return verified, failed


def update_catalog(catalog, verified, failed):
    for entry in catalog['entries']:
        checks = entry.get('checks') or []
        evidence = {check: sorted(verified[(entry['id'], check)])
                    for check in checks if (entry['id'], check) in verified}
        entry['evidence'] = evidence
        if any((entry['id'], check) in failed for check in checks):
            entry['execution_status'] = 'failing'
        elif checks and len(evidence) == len(checks):
            entry['execution_status'] = 'verified'
        elif evidence:
            entry['execution_status'] = 'partially_verified'
        else:
            entry['execution_status'] = 'untested'


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--log', type=Path, help='parse an existing cargo test log instead of running')
    parser.add_argument('cargo_args', nargs='*', help='extra arguments after "cargo test"')
    options = parser.parse_args()
    refresh = load_refresh()
    identity, fingerprint = source_identity(refresh)
    command = ['cargo', 'test', '--offline', '--all-targets', '--no-fail-fast', '-j', BUILD_JOBS,
               *options.cargo_args, '--', '--test-threads=1']
    results_path = ROOT / 'reports/test_results.json'
    results = json.loads(results_path.read_text())
    if options.log:
        log, exit_code = options.log.read_text(), None
        log_name = options.log.as_posix()
    else:
        runs = [run for run in results.get('runs', []) if run.get('source_fingerprint') == fingerprint]
        log_path = ROOT / 'reports/runs' / fingerprint / f'execution-{len(runs)}.log'
        exit_code, log = run_tests(command, log_path)
        log_name = log_path.relative_to(ROOT).as_posix()
    tests = outcomes(log)
    mappings = json.loads((ROOT / 'reports/test_contracts.json').read_text())['mappings']
    verified, failed = check_status(mappings, tests)
    catalog_path = ROOT / 'reports/behavior_catalog.json'
    catalog = json.loads(catalog_path.read_text())
    update_catalog(catalog, verified, failed)
    refresh.save(catalog_path, catalog)
    now = datetime.now().astimezone().isoformat(timespec='seconds')
    passed = sorted(name for name, state in tests.items() if state == 'ok')
    failing = sorted(name for name, state in tests.items() if state == 'FAILED')
    results.update(
        updated=now, source_fingerprint=fingerprint, source_hashes=identity,
        runs=(results.get('runs', []) + [dict(command=command, exit_code=exit_code, log=log_name,
                                             source_fingerprint=fingerprint)])[-KEPT_RUNS:],
        passed_test_cases=passed, failed_test_cases=failing,
        unmapped_test_cases=sorted(name for name in tests if name not in mappings),
        stale_mappings=sorted(name for name in mappings if name not in tests))
    refresh.save(results_path, results)
    requirements = sum(len(e.get('checks') or []) for e in catalog['entries'])
    summary = dict(updated=now, source_fingerprint=fingerprint,
                   verified_requirements=len(verified), failed_requirements=len(failed),
                   planned_requirements=requirements, tests_passed=len(passed),
                   tests_failed=len(failing),
                   verified_contracts=sum(e['execution_status'] == 'verified' for e in catalog['entries']),
                   inventory_contracts=len(catalog['entries']))
    refresh.save(ROOT / 'reports/verified_summary.json', summary)
    print(f'Tests: {len(passed)} passed, {len(failing)} failed. Checks verified: '
          f'{len(verified)}/{requirements}; failing: {len(failed)}. '
          f'Stale mappings: {len(results["stale_mappings"])}; unmapped tests: {len(results["unmapped_test_cases"])}.')
    return 1 if failing else 0


if __name__ == '__main__':
    raise SystemExit(main())
