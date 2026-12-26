"""Descriptive C export counts on paired listings. Do not score on these."""
import collections
import json
import re
import sys
from pathlib import Path

root = Path(sys.argv[1])
manifest = json.loads((root / 'manifest.json').read_text())
patterns = {
    'possible argument lists': r'\buda_unknown_args\(',
    'explicit assembly fallbacks': r'\buda_opaque\(',
    'for loops': r'\bfor \(',
    'goto statements': r'\bgoto \w+;',
    'parallel copy temporaries': r'\buda_tmp\d+ = ',
    'unresolved post-call values': r'\bunknown_after_call\(',
    'library calls with recovered names': r'\b(?:free|malloc|memcpy|memcmp|realloc|strlen|ftello|fseeko|fread|fwrite|ferror|__isoc99_sscanf|operator_delete|operator_new|std_(?:cxx11_)?string_(?:size|empty))\(',
}
totals = {t:collections.Counter() for t in ('old','uda')}
files = {t:collections.Counter() for t in totals}
for b,m in manifest.items():
    by_tool = {}
    for t in totals:
        p = root / b / 'blind' / (t+'.jsonl')
        listings = [json.loads(l) for l in p.read_text().splitlines()]
        assert sorted(r['address'] for r in listings) == sorted(m['cases'].values())
        by_tool[t] = {r['address']:r.get('code','').partition('// warning:')[0] for r in listings}
    for addr in m['cases'].values():
        if not all(rows[addr] for rows in by_tool.values()):
            continue
        for t,rows in by_tool.items():
            code = re.sub(r'"(?:\\.|[^"\\])*"|/\*.*?\*/|//[^\n]*', ' ', rows[addr], flags=re.S)
            code = re.sub(r'^\s*extern [^;]*;', '', code, flags=re.M)
            totals[t]['paired exports'] += 1
            for name,pattern in patterns.items():
                n = len(re.findall(pattern,code))
                totals[t][name] += n
                files[t][name] += int(n>0)
print('paired exports',totals['uda']['paired exports'])
print('metric,old occurrences,new occurrences,old affected exports,new affected exports')
for name in patterns:
    print(name, totals['old'][name], totals['uda'][name], files['old'][name],files['uda'][name],sep=',')
