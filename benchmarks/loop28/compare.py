"""Check frozen rows and keep the first independent run distinct from replays."""
import csv
from pathlib import Path
import sys

base = Path(__file__).resolve().parent
sys.path.insert(0, str(base.parent))
from fourth.report import read, tally, key

suites = ['expanded', 'previous', 'second', 'third', 'fourth', 'fifth', 'sixth','seventh']
development = [r for name in suites for r in read(base / (name+'.csv'))]
blind = read(base.parent / 'eighth/blind.csv')
assert len(development) == 9232 and len(blind) == 718
assert len({key(r) for r in development + blind}) == len(development) + len(blind)
assert {r['project'] for r in development}.isdisjoint(r['project'] for r in blind)

columns = ['cases','old','uda','ida','syntax','gain','loss','uda_closer','ida_closer']
with (base/'comparison.csv').open('w',newline='') as f:
    out = csv.writer(f,lineterminator='\n')
    out.writerow(['dataset','filter',*columns])
    for name, data in [('development',development), ('first_independent',blind),
                       ('pooled',development+blind)]:
        common = [r for r in data if r['uda_ged'] and r['ida_ged']]
        for label, rows in [('all',data),('shared',common),
                            ('shared_complex',[r for r in common if r['branch']=='2'])]:
            counts = tally(rows)
            out.writerow([name,label,*(counts[k] for k in columns)])
print((base/'comparison.csv').read_text())
