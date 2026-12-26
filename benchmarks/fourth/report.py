"""Recompute aggregate counts without treating repeated builds as independent."""
from collections import Counter
import csv
from pathlib import Path

base = Path(__file__).resolve().parent
suites = {
    'expanded': base/'expanded.csv',
    'previous': base/'previous.csv',
    'second': base/'second.csv',
    'third': base/'third.csv',
    'fourth': base/'replay.csv',
    'fifth': base.parent/'fifth/replay.csv',
}


def read(path):
    with path.open() as f:
        return list(csv.DictReader(f))


def key(r):
    return tuple(r[k] for k in ['project', 'name', 'arch', 'compiler', 'opt', 'address'])


def tally(rows):
    result = Counter()
    for row in rows:
        result['cases'] += 1
        for tool in ['old', 'uda', 'ida']:
            result[tool] += row[tool+'_hit'] == 'True'
        result['syntax'] += row['uda_syntax'] == 'ok'
        result['uda_only'] += row['uda_hit'] == 'True' and row['ida_hit'] != 'True'
        result['ida_only'] += row['ida_hit'] == 'True' and row['uda_hit'] != 'True'
        result['gain'] += row['uda_hit'] == 'True' and row['old_hit'] == 'False'
        result['loss'] += row['uda_hit'] == 'False' and row['old_hit'] == 'True'
        if row['uda_ged'] and row['ida_ged']:
            result['both_graphs'] += 1
            result['uda_closer'] += float(row['uda_ged']) < float(row['ida_ged'])
            result['ida_closer'] += float(row['ida_ged']) < float(row['uda_ged'])
    return result


def main():
    rows = {}
    groups = {}
    total = Counter()
    for label, path in suites.items():
        data = read(path)
        assert len(set(map(key, data))) == len(data)
        if path.name == 'replay.csv':
            blind = {key(r): r for r in read(path.with_name('blind.csv'))}
            assert set(blind) == set(map(key, data))
            for row in data:
                for field in ('ida_hit', 'ida_ged', 'old_hit', 'old_ged'):
                    assert row[field] == blind[key(row)][field]
        for field in ('branch', 'lang', 'arch', 'project'):
            for value in sorted({r[field] for r in data}):
                counts = tally(r for r in data if r[field] == value)
                groups.setdefault((field, value), Counter()).update(counts)
        rows[label] = tally(data)
        total.update(rows[label])
    rows['all_replays'] = total
    with (base/'subgroups.csv').open('w', newline='') as f:
        w = csv.DictWriter(f, fieldnames=['field', 'value', *total], lineterminator='\n')
        w.writeheader()
        for (field, value), counts in sorted(groups.items()):
            w.writerow(dict(field=field, value=value, **counts))
    with (base/'aggregate.csv').open('w', newline='') as f:
        w = csv.DictWriter(f, fieldnames=['matrix', *total], lineterminator='\n')
        w.writeheader()
        for label, counts in rows.items():
            assert counts['uda'] == counts['old'] + counts['gain'] - counts['loss']
            w.writerow(dict(matrix=label, **counts))


if __name__ == '__main__':
    main()
