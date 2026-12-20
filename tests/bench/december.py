"""Deterministic independent controls for the December reader, clients and migration.

Use the default smoke set on CI. --full runs the larger rehearsal.
Reports are JSON Lines. Fixtures and generated artifacts live in a temporary directory.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import random
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time

SEED = 184627
MAX_OUTPUT = 128 * 1024**2
VERSION = "2026-12"


def sha(data):
    return hashlib.sha256(data).hexdigest()


def emit(**data):
    print(json.dumps(data, ensure_ascii=True, separators=(",", ":")), flush=True)


def digest(root):
    h = hashlib.sha256()
    for path in sorted(p for p in root.rglob("*") if p.is_file()):
        h.update(path.relative_to(root).as_posix().encode() + b"\0")
        h.update(hashlib.sha256(path.read_bytes()).digest())
    return h.hexdigest()


def run(root, *args, status=(0,), stdin=None, timeout=180, record=None):
    """Time one child. Use the OS process high-water mark where available."""
    with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
        started = time.monotonic_ns()
        child = subprocess.Popen([str(binary), *args], cwd=root, stdin=stdin or subprocess.DEVNULL,
                                 stdout=out, stderr=err)
        finished = threading.Event()

        def watch():
            while not finished.wait(.05):
                if (time.monotonic_ns() - started > timeout * 10**9
                        or os.fstat(out.fileno()).st_size > MAX_OUTPUT
                        or os.fstat(err.fileno()).st_size > 1024**2):
                    try:
                        os.kill(child.pid, 9)
                    except ProcessLookupError:
                        pass
                    return

        watcher = threading.Thread(target=watch, daemon=True)
        watcher.start()
        peak_kib = None
        try:
            if hasattr(os, "wait4"):
                _, code, usage = os.wait4(child.pid, 0)
                child.returncode = os.waitstatus_to_exitcode(code)
                peak_kib = int(usage.ru_maxrss / (1024 if sys.platform == "darwin" else 1))
            else:
                child.wait(timeout=timeout)
        finally:
            elapsed = (time.monotonic_ns() - started) / 1e6
            finished.set()
            watcher.join()
            if child.returncode is None:
                child.kill()
                child.wait()
        size = os.fstat(out.fileno()).st_size
        assert size <= MAX_OUTPUT, (size, args)
        out.seek(0)
        err.seek(0)
        data = out.read()
        log = err.read(1024)
        assert child.returncode in status, (args, child.returncode, log, data[:500])
        if record is not None:
            record.append(dict(ms=round(elapsed, 3), peakKiB=peak_kib, bytes=size,
                               sha256=sha(data), status=child.returncode))
        return data, log


def samples(case, root, *args, repeat=None, stable=True, **kwargs):
    rows = []
    for _ in range(repeat or loops):
        data, log = run(root, *args, record=rows, **kwargs)
    if stable:
        assert len({r["sha256"] for r in rows}) == 1, case
    emit(case=case, args=[a[:16] if a.startswith("v1-") else a for a in args],
         medianMs=statistics.median(r["ms"] for r in rows), samples=rows)
    return data, log


def write(root, path, data):
    dest = root / path
    dest.parent.mkdir(parents=True, exist_ok=True)
    if isinstance(data, dict):
        data = json.dumps({"opentp": VERSION, **data}, separators=(",", ":")) + "\n"
    dest.write_bytes(data.encode())


def setup(root, fields, count, event_fields=None):
    write(root, "opentp.yaml", {
        "info": {"title": "Synthetic", "version": "1"},
        "spec": {"paths": {"events": {"root": "/events", "template": "{key}.yaml"}},
                 "events": {"taxonomy": {"key": {"type": "string"}},
                            "payload": {"targets": {"all": ["web"]},
                                        "schema": {"event_name": {"type": "string"}, **fields}}}},
    })
    for i in range(count):
        name = f"action_{i:05d}"
        uses = event_fields(i) if event_fields else {k: {} for k in fields}
        schema = {"event_name": {"value": name}, **uses}
        write(root, "events/" + name + ".yaml",
              {"event": {"key": name, "payload": {"schema": schema}}})


def normalize(v):
    if isinstance(v, dict):
        return {k: normalize(x) for k, x in v.items() if k != "typeId"}
    if isinstance(v, list):
        return [normalize(x) for x in v]
    return v


def validate(case, root, n):
    out, _ = samples(case, root, "validate", "--offline", "--json")
    report = json.loads(out)
    assert report["success"] and report["complete"] and report["events"] == n


def graph(root, n, depth, width, named):
    leaf = {"type": "string", "enum": ["start", "finish"]}
    if named:
        for i in range(width):
            write(root, f"types/Leaf{i}.yaml", leaf)
    count = min(n, width)
    fields = {}
    for i in range(count):
        field = {"type": f"Leaf{i}"} if named else leaf
        for _ in range(depth - 1):
            field = {"type": "object", "properties": {"nested": {**field, "required": True}}}
        fields[f"field{i}"] = field
    setup(root, fields, n, lambda i: {f"field{i % count}": {"required": True}})


def reading():
    matrix = [(100, 1, 1), (100, 4, 100), (100, 16, 1)]
    if opts.full:
        matrix += [(n, d, w) for n in (1000, 10000) for d in (1, 4, 16)
                   for w in ((1, 100, 1000) if d == 1 else (1,))]
    for n, depth, width in matrix:
        case = f"B2/n{n}/depth{depth}/types{width}"
        proofs = []
        for named in (True, False):
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                graph(root, n, depth, width, named)
                name = case + ("/shared" if named else "/inline")
                emit(fixture=name, sha256=digest(root))
                validate(name + "/read", root, n)
                output, _ = samples(name + "/json", root, "generate", "json", "--offline",
                                    "--no-pretty")
                doc = json.loads(output)
                assert len(doc["events"]) == n
                proofs.append(sha(json.dumps(normalize(doc), sort_keys=True).encode()))
                del doc, output
        assert proofs[0] == proofs[1], case
        emit(case=case, equivalent=proofs[0])


def domain(root, members, uses):
    options = [f"option_{i:05d}" for i in range(members)]
    write(root, "types/Choice.yaml", {"type": "string", "enum": options})
    write(root, "types/Product.yaml",
          {"type": "object", "properties": {"style": {"type": "Choice", "required": True}}})
    fields = {"choice": {"type": "Choice"}, "styles": {"type": "array", "items": {"type": "Choice"}},
              "product": {"type": "Product"}, "subset": {"type": "Choice"}}

    def use(i):
        result = {"choice": {"required": True}}
        if i == 0:
            result.update(styles={}, product={})
            if members > 1:
                result["subset"] = {"enum": options[:1]}
        return result

    setup(root, fields, uses, use)
    write(root, "count.txt", "{{events.length}} {{types.Choice.enum.length}}")
    return options


def generation():
    sizes = [1, 2, 256, 257, 4096, 4097, 24000]
    for size in (sizes if opts.full else [2, 256, 257, 24000]):
        for n in ((1, 100, 1000) if opts.full else ([1000] if size == 24000 else [3])):
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                choices = domain(root, size, n)
                case = f"B6/m{size}/n{n}"
                emit(fixture=case, sha256=digest(root))
                for gen, definition in [
                    ("ts", rb"export type Choice\b"),
                    ("swift", rb"public (?:enum|typealias) Choice\b"),
                    ("kotlin", rb"public (?:enum )?class Choice\b"),
                ]:
                    out, _ = samples(case + "/" + gen, root, "generate", gen, "--target", "web",
                                     "--offline")
                    assert len(re.findall(definition, out)) == 1, (gen, out[:300])
                    assert out.count(json.dumps(choices[-1]).encode()) == 1, (case, gen)
                    assert out.count(b'"option_00000"') == (1 if size == 1 else 2), (case, gen)
                too_big = (n + 2) * size * (32 + len(choices[0])) > MAX_OUTPUT
                workloads = {
                    "json": ["json", "--no-pretty"],
                    "yaml": ["yaml"],
                    "full": ["json", "--full", "--no-pretty"],
                    "full-yaml": ["yaml", "--full"],
                    "template": ["template", "--file", "count.txt"],
                }
                for name, args in workloads.items():
                    data, log = samples(case + "/" + name, root, "generate", *args, "--offline",
                                        status=(1, 2) if too_big else (0,))
                    if too_big:
                        assert not data and b"128 MiB expansion budget" in log, log
                    elif name == "template":
                        assert data.strip() == f"{n} {size}".encode()
                    elif name == "json":
                        doc = json.loads(data)
                        assert len(doc["events"]) == n
                        for event in doc["events"]:
                            fields = event["payload"]["web"]["fields"]
                            assert fields["choice"]["enum"] == choices
                            assert fields["choice"]["typeId"] == "Choice"
                        del doc
                    elif name == "full":
                        doc = json.loads(data)
                        assert doc["types"]["Choice"]["enum"] == choices
                        assert len(doc["events"]) == n
                        del doc
                    else:
                        assert choices[-1].encode() in data



def migration_fixture(root, n):
    write(root, "opentp.yaml", """opentp: 2026-11
info: {title: Synthetic, version: "1"}
spec:
  paths:
    events: {root: /events, template: "{name}.yaml"}
    dictionaries: {root: /dictionaries}
  events:
    taxonomy:
      name: {title: Name, type: string}
    payload:
      targets: {all: [web]}
      schema:
        event_name: {type: string}
        method: {type: string, dict: Method}
""")
    write(root, "dictionaries/Method.yml", "opentp: 2026-11\ndict:\n  type: string\n  values: [email, web]\n")
    for i in range(n):
        name = f"action_{i:05d}"
        write(root, f"events/{name}.yaml",
              f"opentp: 2026-11\nevent:\n  key: {name}\n  payload:\n    schema:\n"
              f"      event_name: {{value: {name}}} # preserved\n      method: {{required: true}}\n")
    return root / "events" / f"action_{n-1:05d}.yaml"


def migration():
    for n in ((100, 1000, 10000) if opts.full else [100]):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            case = f"B7/upgrade/n{n}"
            end = migration_fixture(root, n)
            before = digest(root)
            emit(fixture=case, sha256=before)
            args = ["migrate", "--to", VERSION, "--json"]
            first = None
            for flag, code in [("--dry-run", 0), ("--check", 1)]:
                data, _ = samples(case + "/" + flag[2:], root, *args, flag, status=(code,))
                result = json.loads(data)
                assert result["summary"]["changed"] == n + 2
                assert len(result["inventory"]) == n + 2
                assert result["summary"]["ready"] and not result["summary"]["written"]
                assert first is None or result["previewId"] == first
                first = result["previewId"]
                assert digest(root) == before
            valid = end.read_bytes()
            end.write_bytes(valid.replace(b"required: true", b"value: invalid"))
            bad = digest(root)
            data, _ = samples(case + "/last-file-error", root, *args, status=(1,))
            assert not json.loads(data)["summary"]["written"] and digest(root) == bad
            end.write_bytes(valid)
            data, _ = samples(case + "/publish", root, *args, "--expect-preview", first, repeat=1)
            assert json.loads(data)["summary"]["written"]
            assert end.read_bytes() == valid.replace(b"2026-11", b"2026-12")
            assert (root / "types/Method.yml").is_file()
            assert not (root / "dictionaries/Method.yml").exists()
            after = digest(root)
            data, _ = samples(case + "/current", root, *args, "--check")
            assert json.loads(data)["summary"]["changed"] == 0
            assert digest(root) == after
            validate(case + "/verify", root, n)


def diff():
    for n in ((1000, 10000) if opts.full else [100]):
        with tempfile.TemporaryDirectory() as tmp:
            parent = Path(tmp)
            base, head = parent / "base", parent / "head"
            fields = {}
            original = {"type": "integer", "minimum": 0}
            for name in ("every", "one", "unused"):
                write(base, f"types/{name}.yaml", original)
                fields[name] = {"type": name}
            setup(base, fields, n, lambda i: {"every": {}, **({"one": {}} if i == 0 else {})})
            shutil.copytree(base, head)
            case = f"B7/diff/n{n}"
            emit(fixture=case, sha256=digest(base))
            for key, affected in [("none", 0), ("unused", 0), ("one", 1), ("every", n)]:
                path = f"types/{key}.yaml"
                if key != "none":
                    write(head, path, {**original, "minimum": 1})
                data, _ = samples(case + "/" + key, head, "diff", "--base-dir", "../base", "--json")
                result = json.loads(data)
                assert result["summary"]["affectedEvents"] == affected, result["summary"]
                # The unused type also changes its unused catalog entry.
                assert result["summary"]["changes"] == (0 if key == "none" else 2)
                if affected:
                    change = next(c for c in result["changes"] if c["kind"] == "fieldChanged")
                    for side in ("afterSource", "beforeSource"):
                        assert change[side] == {"file": path, "segments": ["minimum"]}
                    assert sorted(a["key"] for a in change["affected"]) == [
                        f"action_{i:05d}" for i in range(affected)
                    ]
                if key != "none":
                    assert path.encode() in data
                    write(head, path, original)


def stream(root, case, count, size, mode, workers):
    """Keep unknown rows and hot keys in the shuffled stream, with an independent manifest."""
    rng = random.Random(SEED)
    mixed = list(range(count))
    rng.shuffle(mixed)
    orders = mode == "orders"
    expected = [[0, 0] for _ in range(1000)]
    invalid = unmatched = 0
    with (root / "rows.jsonl").open("wb") as file:
        for i in mixed:
            key = i % 1000 if i % 3 else 0
            known = i % 10 != 0
            bad = i % 10 in (1, 2)
            hit = {"event_name": f"action_{key:05d}" if known else "unknown"}
            if orders:
                items = [{"qty": j, "price": 0} for j in range(size)]
                if bad:
                    items[0 if i % 10 == 1 else -1]["price"] = -1
                hit["items"] = items
            else:
                labels = ["Open - Panel - A"] * size
                labels[-1] += " - data" * [1, 10, 100][i % 3]
                if bad:
                    labels[-1] = "Bad - Panel - A" if i % 10 == 1 else "Missing"
                hit["labels"] = labels
            file.write(json.dumps(hit, separators=(",", ":")).encode() + b"\n")
            if known:
                rejected = int(bad and mode != "plain")
                expected[key][rejected] += 1
                invalid += rejected
            else:
                unmatched += 1
    path = root / "rows.jsonl"
    checksum = sha(path.read_bytes())
    emit(fixture=case, rows=count, elements=size * count, bytes=path.stat().st_size,
         input=checksum, matched=count-invalid-unmatched, invalid=invalid, unmatched=unmatched)
    proof = None
    for w in workers:
        data, _ = samples(case + f"/workers{w}", root, "coverage", "rows.jsonl", "--target", "web",
                          "--json", "--workers", str(w), stable=False)
        obj = json.loads(data)
        assert obj["run"]["complete"] and obj["source"]["peakQueueBytes"] <= 16 * 1024**2
        t = obj["traffic"]
        assert (t["records"], t["invalid"], t["unmatched"]) == (count, invalid, unmatched), t
        assert t["matchedCurrent"] == count-invalid-unmatched
        assert len(obj["events"]) == 1000
        for index, event in enumerate(obj["events"]):
            assert event["key"] == f"action_{index:05d}"
            assert [event["currentHits"], event["invalidHits"]] == expected[index]
        current = sha(json.dumps([t, expected], sort_keys=True).encode())
        assert proof is None or proof == current
        proof = current
    return checksum, proof


def composites():
    for large in ([False, True] if opts.full else [True]):
        for size in ([1, 10, 50] if opts.full else [10]):
            control = None
            for mode in ("plain", "inline", "shared"):
                with tempfile.TemporaryDirectory() as tmp:
                    root = Path(tmp)
                    verbs = ["Open", "Close"]
                    if large:
                        verbs += [f"verb{i:05d}" for i in range(23998)]
                    write(root, "types/Verb.yaml", {"type": "string", "enum": verbs})
                    rule = {"type": "string", "template": "{verb} - {subject} - {detail}",
                            "fragments": {"verb": {"type": "Verb"},
                                          "subject": {"type": "string", "enum": ["Panel", "Screen"]},
                                          "detail": {"type": "string", "required": True}}}
                    item = rule
                    if mode == "shared":
                        write(root, "types/Label.yaml", rule)
                        item = {"type": "Label"}
                    elif mode == "plain":
                        item = {"type": "string"}
                    setup(root, {"labels": {"type": "array", "items": item}}, 1000)
                    case = f"C1/m{len(verbs)}/strings{size}/{mode}"
                    result = stream(root, case, 10000 if opts.full else 1000, size, mode, [1])
                    if mode == "plain":
                        plain = result[0]
                    elif mode == "inline":
                        assert result[0] == plain
                        control = result
                    else:
                        assert result == control


def templates():
    # Keep the stream byte-identical across the old thread-local cache boundary.
    # Prefix length varies, and all templates accept the very same string.
    count = 256
    cycles = 32 if opts.full else 4
    label = "a" * count + "!"
    cycle = "".join(json.dumps({"event_name": f"action_{i:05d}", "label": label}) + "\n"
                    for i in range(count))
    for different in ([1, 128, 129, 256] if opts.full else [129]):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            setup(root, {"label": {"type": "string"}}, count, lambda i: {
                "label": {"template": "a" * (1 + i % different) + "{end}",
                          "fragments": {"end": {"type": "string", "minLength": 1}}}
            })
            write(root, "rows.jsonl", cycle * cycles)
            case = f"C1/patterns{different}"
            emit(fixture=case, rows=count * cycles, input=sha((cycle * cycles).encode()),
                 sha256=digest(root))
            for workers in [1, 4]:
                data, _ = samples(case + f"/workers{workers}", root, "coverage", "rows.jsonl",
                                  "--target", "web", "--json", "--workers", str(workers), stable=False)
                doc = json.loads(data)
                assert doc["run"]["complete"] and doc["source"]["peakQueueBytes"] <= 16 * 1024**2
                assert doc["traffic"]["records"] == doc["traffic"]["matchedCurrent"] == count * cycles
                assert [(e["key"], e["currentHits"]) for e in doc["events"]] == [
                    (f"action_{i:05d}", cycles) for i in range(count)]


def wide():
    for mode in ("shared", "inline"):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            record = {"type": "object", "properties": {
                "qty": {"type": "integer", "required": True},
                "price": {"type": "number", "minimum": 0, "required": True}}}
            if mode == "shared":
                write(root, "types/OrderItem.yaml", record)
                record = {"type": "OrderItem"}
            setup(root, {"items": {"type": "array", "items": record}}, 1000)
            result = stream(root, "B4/items200/" + mode, 5000 if opts.full else 300,
                            200, "orders", [1, 4])
            if mode == "shared":
                control = result
            else:
                assert result == control


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Run with assertions enabled")
    suites = (reading, generation, diff, migration, composites, templates, wide)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--full", action="store_true")
    parser.add_argument("--only", choices=[f.__name__ for f in suites], action="append")
    parser.add_argument("--repeat", type=int, choices=range(1, 31))
    opts = parser.parse_args()
    binary = opts.binary.resolve()
    loops = opts.repeat or (5 if opts.full else 1)
    emit(seed=SEED, platform=platform.platform(), binary=sha(binary.read_bytes()),
         bytes=binary.stat().st_size, repeat=loops, full=opts.full,
         rss="wait4 high-water mark" if hasattr(os, "wait4") else "unavailable")
    for suite in suites:
        if not opts.only or suite.__name__ in opts.only:
            suite()
    emit(exact=True)
