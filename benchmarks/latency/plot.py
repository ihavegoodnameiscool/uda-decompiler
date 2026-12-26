"""Audit paired backend timings and plot latency by function position."""
import csv
import statistics
from pathlib import Path

import matplotlib.pyplot as plt
from matplotlib.ticker import MultipleLocator

root = Path(__file__).resolve().parent


def read(name):
    with (root / (name + '.csv')).open() as f:
        rows = list(csv.DictReader(f))
    assert len(rows) == len({r['address'] for r in rows}) == 90
    return rows


def paired(*names):
    samples = list(map(read, names))
    for rows in zip(*samples):
        assert len({tuple((k,v) for k,v in r.items() if k != 'micros') for r in rows}) == 1
    half = len(names) // 2
    return [(int(r['region']), *[statistics.mean(int(s[i]['micros']) for s in group) / 1000
                                 for group in (samples[:half], samples[half:])])
            for i,r in enumerate(samples[0])]


def stats(rows):
    for key, fn in [('Median', statistics.median), ('P95', lambda a: sorted(a)[85]),
                    ('Max', max), ('Total', sum)]:
        a,b = [fn([r[i] for r in rows]) for i in (1,2)]
        print(key, round(a, 3), round(b, 3), round(a/b, 3))
    print('Faster', sum(a>b for _,a,b in rows))


data = paired('base','base2','final','final2')
stats(data)
print('Ledger')
stats(paired('ledger','ledger2'))
ink, muted, blue, grey = '#102944', '#486078', '#007562', '#9AAEC2'
fig = plt.figure(figsize=(10,5.15), facecolor='white')
fig.text(.06,.90,'Decompilation time by function position',size=21,weight='bold',color=ink)
fig.text(.06,.827,'RobloxPlayer  /  ARM64     •     90 functions     •     Median backend time in milliseconds',size=11,color=muted)
ax=fig.add_axes([.15,.21,.72,.51])
for j,(label,color) in enumerate([('Before',grey),('After',blue)]):
    x=.15+j*.135
    fig.text(x,.726,'■',color=color,size=14)
    fig.text(x+.025,.73,label,color=ink,size=11)
for k,label in enumerate(['Early','Middle','Late']):
    y=2-k
    vals=[statistics.median(r[i] for r in data if r[0]==k) for i in (1,2)]
    print(label,*vals,vals[0]/vals[1])
    for v,dy,c in zip(vals,[.15,-.15],[grey,blue]):
        ax.barh(y+dy,v,.23,color=c)
        ax.text(v+2.5,y+dy,f'{v:.1f}',va='center',color=ink,size=10)
    ax.text(-5,y,label,ha='right',va='center',size=12,color=ink,weight='bold')
    ax.text(209,y,f'{vals[0]/vals[1]:.1f}×',color=blue,size=14,va='center',weight='bold')
ax.set(xlim=(0,200),ylim=(-.47,2.47),yticks=[])
ax.set_axisbelow(True)
ax.xaxis.set_major_locator(MultipleLocator(50))
ax.grid(axis='x',color='#E1E8EF')
ax.tick_params(axis='x',length=0,colors=muted,labelsize=10)
for sp in ax.spines.values():
    sp.set_visible(False)
fig.text(.06,.055,'30 functions per region, two runs per build. Excludes file opening, background queueing and UI drawing.',color=muted,size=9.6)
fig.savefig(root/'latency.png',dpi=180)
