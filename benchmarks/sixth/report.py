"""Check that all three measurements cover the original, locked address set."""
import csv
import json
from pathlib import Path
import sys

base = Path(__file__).resolve().parent
sys.path.insert(0, str(base.parent))
from fourth.report import key, read, tally

manifest = json.loads((base/'manifest.json').read_text())
addresses = {(b, n, a) for b, obj in manifest.items() for n,a in obj['cases'].items()}
runs = {}
for run in ('blind', 'replay'):
    data = read(base/(run+'.csv'))
    assert len(data) == len(addresses)
    assert {('_'.join((r['arch'],r['compiler'],r['opt'][1:],r['project'])),
             r['name'],int(r['address'], 16)) for r in data} == addresses
    runs[run] = {key(r):r for r in data}
for k, r in runs['blind'].items():
    assert all(runs['replay'][k][field] == v for field,v in r.items()
               if not field.startswith('uda_'))

with (base/'summary.csv').open('w', newline='') as f:
    writer = csv.writer(f, lineterminator='\n')
    writer.writerow(['run','group','cases','previous','uda','ida','syntax','gain','loss',
                     'uda_closer','ida_closer'])
    for run,rows in runs.items():
        for group in ['all','both_graphs','parson','tinyexpr','arm64','x64','multiple_branches']:
            subset = [r for r in rows.values() if group == 'all'
                      or group == 'both_graphs' and r['uda_ged'] and r['ida_ged']
                      or group == 'multiple_branches' and r['branch'] == '2'
                      or group in (r['arch'],r['project'])]
            counts = tally(subset)
            writer.writerow([run, group, *[counts[k] for k in
                ('cases','old','uda','ida','syntax','gain','loss','uda_closer','ida_closer')]])
