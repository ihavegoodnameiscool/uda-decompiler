"""Verify the locked manifest and audit old UDA, current UDA and IDA together."""
from pathlib import Path
import csv
import json
import sys

base = Path(__file__).resolve().parent
sys.path.insert(0, str(base.parent))
from fourth.report import read, tally

data = read(base/'blind.csv')
manifest = json.loads((base/'manifest.json').read_text())
expected = {(b, n, a) for b, obj in manifest.items() for n, a in obj['cases'].items()}
assert len(data) == len(expected)
assert {('_'.join((r['arch'], r['compiler'], r['opt'][1:], r['project'])),
         r['name'], int(r['address'], 16)) for r in data} == expected
groups = ['all', 'both_graphs', 'libschrift', 'utf8proc', 'arm64', 'x64',
          'multiple_branches', 'shared_multiple_branches']
columns = ['cases', 'old', 'uda', 'ida', 'syntax', 'gain', 'loss', 'uda_closer', 'ida_closer']
with (base/'summary.csv').open('w', newline='') as f:
    writer = csv.writer(f, lineterminator='\n')
    writer.writerow(['group', *columns])
    for group in groups:
        subset = [r for r in data if group == 'all'
                  or group == 'both_graphs' and r['uda_ged'] and r['ida_ged']
                  or group == 'multiple_branches' and r['branch'] == '2'
                  or group == 'shared_multiple_branches' and r['branch'] == '2'
                  and r['uda_ged'] and r['ida_ged']
                  or group in (r['arch'], r['project'])]
        counts = tally(subset)
        writer.writerow([group, *(counts[k] for k in columns)])
print((base/'summary.csv').read_text())
