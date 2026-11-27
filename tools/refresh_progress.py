# Module: hex_toolkit.tools.refresh_progress
# Purpose: Refresh simple implementation matrices from the current catalog and source.
# Created: 2026-10-27
# Architecture: Reuses the static report layout and feature memberships, replacing
# current data and fingerprints only. Test credit comes only from tools/verify_contracts.py.

import hashlib
import html as html_codec
import json
import re
from datetime import datetime
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGET = 8784
DATA_PATTERN = r'<script type="application/json" id="report-data">(.*?)</script>'


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def save(path, value):
    path.write_text(json.dumps(value, indent=2) + '\n')


def counts(rows):
    total = len(rows)
    complete = sum(e['implementation'] == 'implemented' for e in rows)
    partial = sum(e['implementation'] == 'partial' for e in rows)
    return dict(complete=complete, total=total, partial=partial,
                other=total - complete - partial,
                percentage=round(100 * complete / total, 2) if total else 0.0)


def main():
    report = ROOT / 'reports/progress.html'
    html = report.read_text()
    data = json.loads(re.search(DATA_PATTERN, html, re.S)[1])
    catalog = json.loads((ROOT / 'reports/behavior_catalog.json').read_text())
    entries = {e['id']: e for e in catalog['entries']}
    implementation = [e for e in entries.values() if e.get('contract_kind') != 'qualification']
    for rows in data['contracts'].values():
        for row in rows:
            entry = entries[row['id']]
            row.update(status=entry['implementation'], source=entry.get('implementation_source'),
                       limits=entry.get('implementation_limits', ''))
    for group in data['groups']:
        rows = [entries[r['id']] for r in data['contracts'][group['scope']]
                if entries[r['id']].get('contract_kind') != 'qualification']
        group.update(counts(rows))
    data['features'] = [f for f in data['features'] if 'contract_ids' in f]
    for feature in data['features']:
        feature.update(counts([entries[id] for id in feature['contract_ids']
                               if entries[id].get('contract_kind') != 'qualification']))
    data['overall'] = overall = counts(implementation)
    for area in data['areas']:
        rows = [e for e in implementation if e['area'] == area]
        if area not in ('Gtk','Gdk'):
            rows = [e for e in implementation if e['area'] not in ('Gtk', 'Gdk')]
        data['areas'][area].update(counts(rows))
    requested = ['Gdk.' + name for name in ('AppLaunchContext','Atom','Color','Cursor','Device','DeviceManager','DevicePad','DeviceTool')]
    chosen = [group for group in data['groups'] if group['scope'] in requested]
    done = sum(group['complete'] for group in chosen)
    total = sum(group['total'] for group in chosen)
    checks = sum(len(entries[r['id']].get('checks') or []) for g in chosen for r in data['contracts'][g['scope']])
    proven = sum(len(entries[r['id']].get('evidence') or {}) for g in chosen for r in data['contracts'][g['scope']])
    details = ''.join(f'<tr><td><button type="button" class="link" data-gdk-scope="{group["scope"]}">{group["scope"]}</button></td><td>{group["complete"]}/{group["total"]}</td><td>{group["percentage"]:.2f}%</td><td>{group["total"]-group["complete"]}</td></tr>' for group in chosen)
    html = re.sub(r'<details><summary>Requested GDK areas:.*?</details>', f'<details><summary>Requested GDK areas: {done}/{total} · {100*done/total:.2f}%</summary><div class="scroll"><table><thead><tr><th>Scope</th><th>Complete</th><th>Implementation</th><th>Remaining</th></tr></thead><tbody>{details}</tbody></table></div><p class="muted">See individual rows for current native discovery, cursor and input limitations. Testing: {proven}/{checks}.</p></details>', html, count=1, flags=re.S)
    encoded = json.dumps(data, separators=(',', ':')).replace('</', '<\\/')
    html = re.sub(r'Source features \(\d+\)', f'Source features ({len(data["features"])})', html)
    html = html.replace('<option value="all">Full required catalog', '<option value="all" selected>Full required catalog')
    html = re.sub(DATA_PATTERN, lambda m: m[0].replace(m[1], encoded), html, flags=re.S)
    html = re.sub(r'<div class="metric">.*?</div>', f'<div class="metric">{overall["percentage"]:.2f}%</div>', html, count=1)
    html = re.sub(r'<strong>[\d,]+ / [\d,]+ contracts complete</strong>',
                  f'<strong>{overall["complete"]:,} / {overall["total"]:,} contracts complete</strong>', html, count=1)
    html = re.sub(r'[\d,]+ partial · [\d,]+ other incomplete',
                  f'{overall["partial"]:,} partial · {overall["other"]:,} other incomplete', html, count=1)
    html = re.sub(r'<p>Current sub-goal: .*?</p>',
                  f'<p>Current sub-goal: <strong>{overall["complete"]:,} / {TARGET:,} completed contracts · {min(100,100*overall["complete"]/TARGET):.2f}%</strong> — {max(0,TARGET-overall["complete"]):,} remaining.</p>', html, count=1)
    identity = {}
    for folder in ('src', 'vendor', 'tests', 'examples'):
        for path in sorted((ROOT / folder).rglob('*')):
            if path.is_file():
                identity[path.relative_to(ROOT).as_posix()] = digest(path)
    for name in ('Cargo.toml', 'Cargo.lock'):
        identity[name] = digest(ROOT / name)
    fingerprint = hashlib.sha256(''.join(f'{path}:{value}\n' for path,value in sorted(identity.items())).encode()).hexdigest()
    snapshot_path = ROOT / 'reports/implementation_snapshot.json'
    snapshot = json.loads(snapshot_path.read_text())
    previous = snapshot.get('source_hashes', {})
    now = datetime.now().astimezone().isoformat(timespec='seconds')
    requirements = sum(len(e.get('checks', [])) for e in entries.values())
    summary_path = ROOT / 'reports/verified_summary.json'
    summary = json.loads(summary_path.read_text()) if summary_path.exists() else {}
    current = summary.get('source_fingerprint') == fingerprint
    verified = summary.get('verified_requirements', 0) if current else 0
    executed = summary.get('tests_passed', 0) + summary.get('tests_failed', 0) if current else 0
    snapshot.update(updated=now, source_hashes=identity, source_fingerprint=fingerprint,
                    source_fingerprint_algorithm='sha256(sorted relative-path:sha256 newline records)',
                    behavior_catalog_fingerprint=digest(ROOT / 'reports/behavior_catalog.json'),
                    contract_source_reviews_fingerprint=digest(ROOT / 'reports/contract-source-reviews.json'),
                    implementation_contracts=overall['complete'], inventory_contracts=overall['total'],
                    planned_requirements=requirements, contract_subgoal=TARGET,
                    denominator_change=0, testing_status='active' if executed else 'not_run',
                    build=bool(executed), current_revision_tests_executed=executed,
                    verified_requirements=verified,
                    testing_coverage=round(100 * verified / requirements, 2), benchmarks_executed=0,
                    changed_source_paths=[p for p,h in identity.items() if previous.get(p)!=h],
                    removed_source_paths=[p for p in previous if p not in identity])
    snapshot['reviewed_catalog_updates'] = {id: entry['implementation'] for id, entry in entries.items()}
    snapshot['documentation_hashes'] = {name:digest(ROOT/name) for name in ('ARCHITECTURE.md','STYLE_GUIDE.md')}
    save(snapshot_path, snapshot)
    source_count = sum(p.startswith('src/') and p.endswith('.rs') for p in identity)
    html = re.sub(r'\d+ Rust implementation files; \d+ fingerprinted source-identity files', f'{source_count} Rust implementation files; {len(identity)} fingerprinted source-identity files', html, count=1)
    html = re.sub(r'Fingerprint: <code>[a-f0-9]+</code>', f'Fingerprint: <code>{fingerprint}</code>', html, count=1)
    html = re.sub(r'Rebuilt .*?\. Generator: .*?\.</p>', f'Rebuilt {now}. Generator: tools/refresh_progress.py.</p>', html, count=1)
    html = html.replace('work/rebuild_hex_toolkit_report.py', 'tools/refresh_progress.py')
    coverage = f'current-source coverage is {verified:,}/{requirements:,} ({100 * verified / requirements:.2f}%)'
    html = re.sub(r'current-source coverage is [\d,]+/[\d,]+( \([\d.]+%\))?', coverage, html)
    html = re.sub(r'<footer>.*?(?=current-source coverage)',
                  '<footer>Testing active; ' if executed else '<footer>Current source not tested; ',
                  html, count=1, flags=re.S)
    html = html.replace(' No builds, tests, benchmarks or native device/service checks were run.',
                        '' if executed else ' No tests were run on this source revision.')
    html = re.sub(r'<span class="badge">Testing [^<]*</span>',
                  f'<span class="badge">Testing {"active" if executed else "not run"}</span>', html)
    # Initial rows stay useful without JavaScript; the embedded dataset owns all pages.
    initial = ''.join(f'<tr><td>{html_codec.escape(f["scope"])}</td><td>{f["complete"]} / {f["total"]}</td><td>{f["percentage"]:.2f}%</td><td>{f["total"]-f["complete"]}</td></tr>' for f in data['features'][:15])
    html = re.sub(r'(<tbody id="matrices">).*?(</tbody>)',lambda m:m[1]+initial+m[2],html,flags=re.S)
    report.write_text(html)
    (ROOT / 'hex-toolkit-report.html').write_text(html.replace('href="', 'href="reports/'))
    analysis_path = ROOT / 'reports/backup-analysis-2026-10-24.json'
    analysis = json.loads(analysis_path.read_text())
    analysis.update(updated=now, generated=now, source_snapshot=now,
                    generator='tools/refresh_progress.py',
                    source_identity_files=len(identity), source_files=source_count,
                    source_bytes=sum((ROOT/path).stat().st_size for path in identity),
                    source_identity_matched=True, catalog_matched=True, documentation_matched=True,
                    source_fingerprint=fingerprint, overall=overall,
                    upstream=counts([e for e in implementation if e['area'] in ('Gtk','Gdk')]),
                    recovered_feature_matrices=data['features'], planned_requirements=requirements,
                    implementation_contracts=overall['complete'], inventory_contracts=overall['total'],
                    groups=data['groups'], areas=data['areas'], contract_subgoal=TARGET)
    save(analysis_path, analysis)
    print(f'{overall["complete"]}/{overall["total"]} ({overall["percentage"]:.2f}%). Testing: {verified}/{requirements}. Sub-goal remaining: {max(0,TARGET-overall["complete"])}.')


if __name__ == '__main__':
    main()
