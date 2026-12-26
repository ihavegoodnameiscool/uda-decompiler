"""Audit paired control flow replays and summarize the frozen graph scores."""
import csv
from collections import Counter, defaultdict
from pathlib import Path
import importlib.util

base = Path(__file__).resolve().parent
# Keep the previous study's definition of a perfect graph match.
spec = importlib.util.spec_from_file_location("paired", base.parent / "fourth/report.py")
paired = importlib.util.module_from_spec(spec)
spec.loader.exec_module(paired)


def breakdown():
    """Keep missing graphs visible, and count repeated builds by source name."""
    results = []
    changes = Counter()
    for name, path in paired.suites.items():
        data = paired.read(path)
        for row in data:
            if row['uda_hit'] != row['old_hit']:
                changes[(row['project'], row['name'], row['branch'],
                         'gain' if row['uda_hit']=='True' else 'loss')] += 1
        results.extend(data)
    with (base/'changes.csv').open('w', newline='') as f:
        writer = csv.writer(f, lineterminator='\n')
        writer.writerow(['project','name','branches','change','builds'])
        for key,n in sorted(changes.items(), key=lambda item:(-item[1],item[0])):
            writer.writerow([*key,n])
    with (base/'shared.csv').open('w',newline='') as f:
        writer = csv.writer(f,lineterminator='\n')
        writer.writerow(['group','cases','prior_uda','uda','ida','uda_closer','tie','ida_closer'])
        for key in ['all','0','1','2','arm64','x64']:
            group = [r for r in results if key=='all' or key in [r['branch'],r['arch']]]
            rows = [r for r in group if r['uda_ged'] and r['ida_ged']]
            counts = paired.tally(rows)
            writer.writerow([key,len(rows),counts['old'],counts['uda'],counts['ida'],
                             counts['uda_closer'],len(rows)-counts['uda_closer']-counts['ida_closer'],
                             counts['ida_closer']])
    print((base/'shared.csv').read_text())
    print('Changed project and function pairs',len({k[:2] for k in changes}))
    # In this view each project/function combination has one vote across builds.
    from statistics import mean
    for label, rows in [('all', results), ('shared', [r for r in results if r['uda_ged'] and r['ida_ged']])]:
        groups = defaultdict(list)
        for r in rows:
            groups[(r['project'],r['name'])].append(r)
        print(label, 'groups', len(groups))
        for tool in ['old','uda','ida']:
            average = mean(mean(r[tool+'_hit']=='True' for r in g) for g in groups.values())
            print(tool,'group mean',round(average,6))
    # Show how sensitive the head-to-head margin is to any single project.
    shared = [r for r in results if r['uda_ged'] and r['ida_ged']]
    total = paired.tally(shared)
    projects = defaultdict(list)
    for row in shared:
        projects[row['project']].append(row)
    with (base/'leave-one-out.csv').open('w', newline='') as f:
        writer = csv.writer(f, lineterminator='\n')
        writer.writerow(['omitted_project', 'shared_cases_left', 'uda', 'ida', 'margin'])
        for project, rows in sorted(projects.items()):
            left = total - paired.tally(rows)
            writer.writerow([project, left['cases'], left['uda'], left['ida'],
                             left['uda'] - left['ida']])


def main(previous_dir='ssa', extra=None):
    changes = Counter()
    distances = []
    previous = {key: base.parent/previous_dir/(key+'.csv') for key in paired.suites}
    previous.update(extra or {})
    paired.suites = {name: base / (name + ".csv") for name in previous}
    paired.base = base
    for name, path in previous.items():
        prior = {paired.key(row): row for row in paired.read(path)}
        current = paired.read(paired.suites[name])
        assert len(prior) == len(current)
        for row in current:
            old = prior[paired.key(row)]
            if row['uda_ged'] and row['old_ged']:
                delta = float(row['uda_ged']) - float(row['old_ged'])
                if delta:
                    changes['closer' if delta < 0 else 'further'] += 1
                    distances.append([delta, name, *paired.key(row)])
            for tool in ['old', 'uda', 'ida']:
                for metric in ['lines', 'gotos', 'long_lines']:
                    k = f'{tool}_{metric}'
                    changes[k] += int(row[k] or 0)
            for tool, ref in [('old', 'uda'), ('ida', 'ida')]:
                for key in ['hit', 'ged', 'lines', 'status', 'gotos']:
                    assert row[f'{tool}_{key}'] == old[f'{ref}_{key}'], (name, key, row['name'])
    paired.main()
    breakdown()
    with (base / 'distances.csv').open('w', newline='') as out:
        writer = csv.writer(out, lineterminator='\n')
        writer.writerow(['delta', 'matrix', 'project', 'name', 'arch', 'compiler', 'opt', 'address'])
        writer.writerows(sorted(distances, reverse=True))
    print(dict(changes))
    print((base/'aggregate.csv').read_text())


if __name__ == '__main__':
    main()
