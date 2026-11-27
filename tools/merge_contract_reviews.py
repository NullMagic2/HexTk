# Module: hex_toolkit.tools.merge_contract_reviews
# Purpose: Apply explicitly reviewed existing catalog rows without widening the scope.
# Created: 2026-10-27
# Architecture: Review manifests supply decisions; source hashes bind current files.
# This script grants no testing evidence and never executes toolkit code.

import argparse
import hashlib
import json
from datetime import datetime
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write_json(path, data):
    path.write_text(json.dumps(data, indent=2) + '\n')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('manifests', nargs='+', type=Path)
    options = parser.parse_args()
    catalog_path = ROOT / 'reports/behavior_catalog.json'
    review_path = ROOT / 'reports/contract-source-reviews.json'
    catalog = json.loads(catalog_path.read_text())
    review = json.loads(review_path.read_text())
    entries = {entry['id']: entry for entry in catalog['entries']}
    decisions = {row['id']: row for row in review['contracts']}
    additions = 0
    accepted_hashes = {}
    for path in options.manifests:
        manifest = json.loads(path.read_text())
        declared = manifest.get('source_sha256', {})
        for source, expected in declared.items():
            if digest(ROOT / source) != expected:
                raise ValueError(f'{path}: reviewed source changed: {source}')
        proposed_rows = manifest.get('contracts', manifest.get('entries'))
        if proposed_rows is None:
            primary = next(iter(manifest['source_sha256']))
            proposed_rows = [dict(
                id=id, implementation='implemented',
                implementation_source=entries[id].get('implementation_source') or primary,
                behavior=' '.join(manifest.get('repairs_verified', manifest.get('positive_review', manifest.get('review_notes', [])))) or manifest.get('review', ''),
                implementation_limits=manifest.get('scope', manifest.get('review', 'Independent source review of these exact existing contracts.')) + ' Other partial rows remain outside this decision.',
                references=manifest.get('references', []),
            ) for id in manifest.get('accepted_full_candidates', manifest.get('accepted_contracts', manifest.get('accepted_ids', manifest.get('accepted_contract_ids', []))))]
        for proposed in proposed_rows:
            row = dict(proposed)
            entry = entries[row['id']]
            row['implementation_source'] = row.get('implementation_source') or '; '.join(manifest.get('source_sha256', {}))
            if not row.get('implementation_limits'):
                limits = row.get('material_gaps', [])
                shared = manifest.get('limits', [])
                row['implementation_limits'] = ' '.join(
                    value if isinstance(value, str) else ' '.join(value)
                    for value in (limits, shared)
                ).strip() or manifest.get('scope', 'Finite source review; no testing credit.')
            proposed_dependencies = row.get('source_dependencies', {})
            paths = list(dict.fromkeys([p.strip() for p in row['implementation_source'].split(';')] + list(declared) + list(proposed_dependencies)))
            row['implementation_source'] = paths[0]
            missing = [source for source in paths if source not in declared]
            if missing:
                raise ValueError(f'{path}: dependencies lack review fingerprints: {missing}')
            contradictory = [source for source, expected in proposed_dependencies.items()
                             if declared[source] != expected]
            if contradictory:
                raise ValueError(f'{path}: contradictory row review fingerprints: {contradictory}')
            row['source_dependencies'] = {source: declared[source] for source in paths}
            accepted_hashes.update(row['source_dependencies'])
            row['source_sha256'] = row['source_dependencies'][paths[0]]
            additions += entry['implementation'] != 'implemented' and row['implementation'] == 'implemented'
            entry.update(
                implementation=row['implementation'],
                implementation_source=row['implementation_source'],
                implementation_limits=row['implementation_limits'],
                execution_status='untested_and_uncompiled_user_pause',
                evidence={},
            )
            decisions[row['id']] = row
    review['contracts'] = list(decisions.values())
    review['reviewed'] = datetime.now().astimezone().date().isoformat()
    review['scope'] = 'Current source contract decisions; source review grants no testing credit.'
    # An unrelated source edit is not a review of earlier decisions. Preserve
    # their exact anchors; only this batch's explicitly reviewed sources advance.
    review['source_hashes'].update(accepted_hashes)
    write_json(catalog_path, catalog)
    write_json(review_path, review)
    total = sum(e['implementation'] == 'implemented' for e in entries.values())
    print(f'{additions} newly completed existing contracts; {total} complete.')


if __name__ == '__main__':
    main()
