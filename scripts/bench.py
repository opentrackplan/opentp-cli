#!/usr/bin/env python3
"""Compare two local executables on disposable, deterministic plans (Linux or macOS)."""

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import re
import signal
import statistics
import subprocess
import sys
import tempfile
from time import perf_counter_ns

ENV = {k: v for k, v in os.environ.items() if not k.startswith("OPENTP_")}
FIXTURES = Path(__file__).resolve().parents[1] / "tests/compat/contracts.json"
CASES = {
    "version": (0, ["--version"]),
    "single": (1, ["validate", "--json"]),
    "sparse": (1000, ["validate", "--json"]),
    "large": (5000, ["validate", "--json"]),
    "invalid": (1000, ["validate", "--json"]),
    "dense": (1000, ["validate", "--json"]),
    "export": (5000, ["generate", "json"]),
    "mcp": (1000, ["mcp"]),
}


def fixture(root, name, size):
    base = json.loads(FIXTURES.read_bytes())["inputs"]
    (root / "opentp.yaml").write_text(base["examples/simple/opentp.yaml"])
    events = root / "events/auth"
    events.mkdir(parents=True)
    for i in range(size):
        event = f"open_{i:05d}"
        value = "same" if name == "dense" else event
        method = "invalid" if name == "invalid" else "email"
        (events / (event + ".yaml")).write_text(f"""opentp: 2026-09
event:
  key: auth::{event}
  taxonomy:
    action: Open button {i}
  payload:
    schema:
      event_name:
        value: {value}
      auth_method:
        value: {method}
""")


def milliseconds(start):
    return (perf_counter_ns() - start) / 1e6


def session(process, start):
    rows = []

    def request(method, params):
        msg = dict(jsonrpc="2.0", id=len(rows)+1, method=method, params=params)
        process.stdin.write(json.dumps(msg).encode() + b"\n")
        process.stdin.flush()
        row = json.loads(process.stdout.readline())
        assert row["id"] == msg["id"] and "result" in row, row
        rows.append(row["result"])

    request("initialize", dict(protocolVersion="2025-06-18", capabilities={},
                               clientInfo=dict(name="bench", version="1")))
    process.stdin.write(b'{"jsonrpc":"2.0","method":"notifications/initialized"}\n')
    cold = milliseconds(start)

    def search(i):
        query = f"auth::open_{i:05d}"
        request("tools/call", dict(name="search_events", arguments=dict(query=query, limit=3)))
        hit = rows[-1]["structuredContent"]["results"][0]
        assert hit["exactKeyMatch"] and hit["key"] == query

    search(0)  # Build the index once before measuring repeated queries.
    begin = perf_counter_ns()
    for i in range(10):
        search(i * 83 + 1)
    warm = milliseconds(begin) / 10
    process.stdin.close()
    assert process.stdout.read() == b""
    return rows, {"initialize_ms": cold, "search_ms": warm}


def identity(exe):
    output = subprocess.check_output([exe, "--version"], env=ENV, timeout=30)
    match = re.fullmatch(
        rb"opentp v([^\s]+) \(spec (\d{4}-\d{2})\)\nSchemas: https://opentp.dev/schemas/\2\n",
        output,
    )
    if not match:
        raise RuntimeError(f"Unexpected version output from {exe}")
    return dict(version=match[1].decode(), spec=match[2].decode(),
                sha256=hashlib.sha256(exe.read_bytes()).hexdigest())


def run(exe, name, root, version):
    size, args = CASES[name]
    interactive = name == "mcp"
    with tempfile.TemporaryFile() as output, tempfile.TemporaryFile() as error:
        start = perf_counter_ns()
        process = subprocess.Popen([exe, *args], cwd=root, env=ENV, stderr=error,
                                   stdout=subprocess.PIPE if interactive else output,
                                   stdin=subprocess.PIPE if interactive else subprocess.DEVNULL)
        try:
            signal.alarm(120)
            rows, stats = session(process, start) if interactive else (None, {})
            _, status, usage = os.wait4(process.pid, 0)
            process.returncode = os.waitstatus_to_exitcode(status)
            elapsed = milliseconds(start)
        finally:
            signal.alarm(0)
            if process.returncode is None:
                process.kill()
                process.wait()
        error.seek(0)
        stderr = error.read()
        if process.returncode != int(name == "invalid"):
            raise RuntimeError(f"{name} exited with {process.returncode}: {stderr[:400]}")
        output.seek(0)
        data = output.read()
        output_size = len(data)
        # Check each version before comparing releases. Normalization is outside the timer.
        if interactive:
            assert rows[0]["serverInfo"]["version"] == version
            output_size = len(json.dumps(rows, sort_keys=True).encode())
            rows[0]["serverInfo"]["version"] = "<version>"
            data = json.dumps(rows, sort_keys=True).encode()
            assert b"ready on stdio" in stderr
        elif name == "version":
            prefix = f"opentp v{version} ".encode()
            assert data.startswith(prefix)
            data = b"opentp v<version> " + data[len(prefix):]
        elif name == "export":
            assert len(json.loads(data)["events"]) == size
        else:
            report = json.loads(data)
            assert report["events"] == size
            assert bool(report["errors"]) == (name == "invalid")
            assert bool(report["warnings"]) == (name == "dense")
            if name == "invalid":
                # The Bun executable traverses in filesystem order. Require identical
                # formatting, multiplicity and diagnostics within each event.
                def serialize():
                    return (json.dumps(report, ensure_ascii=False, indent=2) + "\n").encode()
                assert serialize() == data
                assert len(report["errors"]) == size
                report["errors"].sort(key=lambda error: error["event"])
                data = serialize()
        digest = hashlib.sha256(data + b"\0" + stderr).hexdigest()
        divisor = 1024**2 if sys.platform == "darwin" else 1024
        stats.update(elapsed_ms=elapsed, peak_mib=usage.ru_maxrss/divisor)
        return stats, digest, output_size


def summary(samples):
    result = {}
    for key in samples[0]:
        items = sorted(s[key] for s in samples)
        result[key] = dict(median=statistics.median(items),
                           p95=items[math.ceil(0.95 * len(items))-1], maximum=items[-1])
    return result


def compare(name, exes, count, identities):
    with tempfile.TemporaryDirectory(prefix="opentp-bench-") as work:
        root = Path(work)
        fixture(root, name, CASES[name][0])
        samples = {k: [] for k in exes}
        lengths = {}
        expected = None
        for iteration in range(count+1):
            order = list(exes) if iteration % 2 else list(reversed(exes))
            for key in order:
                row, digest, length = run(exes[key], name, root, identities[key]["version"])
                if lengths.setdefault(key, length) != length:
                    raise RuntimeError(f"{name}: unstable output size from {key}")
                if expected is not None and digest != expected:
                    raise RuntimeError(f"{name}: mismatched output from {key} in run {iteration}")
                expected = digest
                if iteration:
                    samples[key].append(row)
        values = {k: summary(v) for k, v in samples.items()}
        for k, group in values.items():
            print(name, k, *(f"{m}={x['median']:.2f}/{x['p95']:.2f}" for m, x in group.items()),
                  flush=True)
        return dict(summary=values, samples=samples, output_bytes=lengths)


def timeout(*_args):
    raise TimeoutError("Benchmark subprocess timed out")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--samples", type=int, default=30)
    parser.add_argument("--case", dest="cases", action="append", choices=CASES)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if args.samples < 1:
        parser.error("--samples must be positive")
    signal.signal(signal.SIGALRM, timeout)
    exes = {"baseline": args.reference.resolve(), "rust": args.candidate.resolve()}
    identities = {key: identity(exe) for key, exe in exes.items()}
    if identities["baseline"]["spec"] != identities["rust"]["spec"]:
        parser.error("Both executables must support the same spec version")
    report = dict(platform=platform.platform(), samples=args.samples, cases={}, binaries=identities,
                  bytes={k: exe.stat().st_size for k, exe in exes.items()})
    for name in args.cases or CASES:
        report["cases"][name] = compare(name, exes, args.samples, identities)
        if args.output:
            args.output.write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
