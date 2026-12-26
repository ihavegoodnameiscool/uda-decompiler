"""Local DecBench sample-set evaluation. Only the scorer reads reference data."""

import concurrent.futures
import hashlib
import json
import math
import os
import re
import sys
from pathlib import Path

from decbench.evalkit.ingest import _build_entry, _Counters
from decbench.pipeline.evaluate import evaluate_decompilation
from decbench.publish.cfg_export import rebuild_cfg


def c_export(text, word):
    # Preserve the emitted graph. Unknown arguments, instructions and memory
    # operations stay explicit as helpers. This is a syntax adapter only.
    lines = [l for l in text.splitlines() if not l.startswith("//")]
    head, body = lines[0], "\n".join(lines[1:])
    types = {
        "bits8": "unsigned char",
        "bits16": "unsigned short",
        "bits32": "unsigned int",
        "bits64": "unsigned long long",
        "bits128": "unsigned __int128",
        "unknown": word,
        "ptr": "void *",
        "let": word,
        "void": "void",
        "char": "char",
        "u32": "unsigned int",
        "i32": "int",
        "i8": "signed char",
        "u8": "unsigned char",
        "i16": "short",
        "u16": "unsigned short",
        "u64": "unsigned long long",
        "i64": "long long",
    }

    def ctype(t):
        if t and t.startswith("ptr<"):
            return ctype(t[4:-1]) + " *"
        return types[t] if t else word

    ret, name, args = re.fullmatch(r"(?:(\S+) )?(\w+)\((.*)\) \{", head).groups()
    params = []
    for arg in re.sub(r"/\*.*?\*/", "", args).split(","):
        if arg.strip() in ("", "..."):
            continue
        t, _, v = arg.strip().rpartition(" ")
        params.append(ctype(t) + " " + v)
    header = (
        ctype(ret)
        + " "
        + name
        + "("
        + (", ".join(params) if params else ("" if "..." in args else "void"))
        + ") {"
    )

    def change(m):
        if m[1]:
            return m[1]
        if m[2]:
            return ctype(m[2]) + " "
        if m[3]:
            return "uda_opaque("
        if m[4]:
            return "uda_unknown_args()"
        if m[5]:
            return (
                "(("
                + ("unsigned " if m[5] == "u" else "signed ")
                + {"8": "char", "16": "short", "32": "int", "64": "long long"}[m[6]]
                + ")"
            )
        return "="

    body = re.sub(
        r'("(?:[^"\\]|\\.)*"|/\*.*?\*/)|\b(ptr<bits\d+>|bits\d+|ptr|unknown|let|[ui](?:32|64)) (?=\w+\s*[=;])|\b(asm)\(|(\.\.\.)|\b([ui])(8|16|32|64)\(|:=',
        change,
        body,
    )
    return name, header + "\n" + body + "\n"


def evaluate(job):
    f, b, entry = job
    path = Path(b["binary_path"])
    if not path.resolve().is_relative_to(Path("binaries").resolve()):
        raise ValueError(path)
    if hashlib.sha256(path.read_bytes()).hexdigest() != b["sha256"]:
        raise ValueError(f"Reference hash mismatch for {path}")
    for field in ("opt", "project"):
        if Path(b[field]).name != b[field] or b[field] in ("", ".."):
            raise ValueError(b[field])
    folder = Path("tree") / b["opt"] / b["project"] / "compiled"
    folder.mkdir(parents=True, exist_ok=True)
    dest = folder / path.name
    if not dest.exists():
        os.link(path, dest)
    assert os.path.samefile(path, dest)
    allowed = {(b["project"], b["opt"], b["binary"], n) for n in b["functions"]}
    warnings = []
    item = _build_entry(
        Path("tree"),
        allowed,
        Path("results"),
        f,
        entry,
        "uda",
        "0.1.0",
        "sample-set",
        _Counters(),
        warnings,
    )
    if item is None:
        return {"file": f, "warnings": warnings, "values": {}}
    source = (
        json.loads(Path(b["source_cfg_path"]).read_text())["functions"]
        if b["source_cfg_path"]
        else {}
    )
    graphs = {n: rebuild_cfg(source[n]) for n in b["functions"] if n in source}
    scores = evaluate_decompilation(
        item.result, graphs, metrics=["ged", "type_match", "byte_match"]
    )
    values = {}
    for key, res in scores.items():
        warnings.extend(res.errors)
        for n, v in res.function_results.items():
            row = values.setdefault(n, {})
            if math.isfinite(v.value):
                row[key] = v.value
            if key == "byte_match":
                row["compiled"] = v.metadata.get("compilable", False)
            for k in ("error", "reason"):
                if k in v.metadata:
                    row[key + "_" + k] = str(v.metadata[k])[:220]
    return {"file": f, "warnings": warnings, "values": values}


def main():
    kit = json.loads((Path(sys.argv[1]) / "functions.json").read_text())
    results = {}
    Path("results").mkdir(exist_ok=True)
    bodies = {}
    for row in map(json.loads, Path("output.jsonl").read_text().splitlines()):
        if row["status"] != 0:
            continue
        b = row["binary"]
        assert row["address"] in kit["public"][b]
        f = Path(b).stem + ".c"
        if row.get("native_c"):
            code = row["stdout"].split("// warning: ", 1)[0]
            match = re.search(r"\b([A-Za-z_]\w*)\(", code.partition("\n")[0])
            if not match:
                raise ValueError(b)
            name = match[1]
        else:
            name, code = c_export(
                row["stdout"],
                "unsigned long long"
                if "SysV" in row["stdout"].splitlines()[0]
                else "unsigned int",
            )
        funcs = results.setdefault(f, {"binary": b, "functions": {}})["functions"]
        assert name not in funcs
        funcs[name] = row["address"]
        bodies.setdefault(f, []).append(code)
    for f, defs in bodies.items():
        (Path("results") / f).write_text("\n".join(defs))
    Path("results/results.json").write_text(
        json.dumps(
            {"decompiler": {"name": "uda", "version": "0.1.0"}, "results": results},
            indent=2,
        )
    )
    refs = {
        (b["project"], b["opt"], b["binary"]): b
        for b in json.loads(Path("manifest.json").read_text())["binaries"]
    }
    jobs = []
    for f, entry in results.items():
        idn = kit["private"][entry["binary"]]
        b = refs[idn["project"], idn["opt"], idn["binary"]]
        jobs.append((f, b, dict(entry, binary=idn)))
    with (
        concurrent.futures.ProcessPoolExecutor(4) as pool,
        open("scores.jsonl", "w") as out,
    ):
        for future in concurrent.futures.as_completed(
            [pool.submit(evaluate, j) for j in jobs]
        ):
            print(json.dumps(future.result()), file=out, flush=True)


if __name__ == "__main__":
    main()
