"""Compile generated clients at the shared-domain boundaries and replay their calls.

Run from the CLI root. Each compiler starts in a fresh process. Warm means
rebuilding unchanged sources with the same module cache and output path.
"""
import argparse
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile
import time

from december import digest, domain, emit, sha


def run(cmd, root, quiet=True):
    with tempfile.TemporaryFile() as output:
        start = time.monotonic_ns()
        process = subprocess.Popen(cmd, cwd=root, stdout=output, stderr=subprocess.STDOUT,
                                   stdin=subprocess.DEVNULL)
        peak = None
        if hasattr(os, "wait4"):
            _, code, usage = os.wait4(process.pid, 0)
            process.returncode = os.waitstatus_to_exitcode(code)
            peak = int(usage.ru_maxrss / (1024 if sys.platform == "darwin" else 1))
        else:
            process.wait()
        elapsed = (time.monotonic_ns() - start) / 1e6
        output.seek(0)
        data = output.read()
        if process.returncode:
            raise RuntimeError(f"{cmd[0]} failed ({process.returncode}): {data[:1600].decode(errors='replace')}")
        if quiet:
            assert data.strip() == b"ok", data[:1000]
        return dict(ms=round(elapsed, 2), peakKiB=peak)


def tools(language):
    if language == "ts":
        return ["node", str(Path("tests/clients/web/node_modules/typescript/bin/tsc").resolve())]
    if language == "swift":
        return ["swiftc"]
    compiler = os.environ.get("KOTLINC") or shutil.which("kotlinc")
    if not compiler:
        raise RuntimeError("Set KOTLINC to the Kotlin compiler")
    return [compiler] if os.access(compiler, os.X_OK) else ["bash", compiler]


def client(language, root, option, last):
    compiler = tools(language)
    if language == "ts":
        src = """import {createAnalytics, type Choice} from './Analytics';
const seen: string[] = [];
const api = createAnalytics({send(key, payload) {
  seen.push(key);
  if (payload.choice !== 'LAST') throw Error('value');
  if (seen.length === 1 && JSON.stringify(payload) !== JSON.stringify({
    event_name: 'action_00000', choice: 'LAST', styles: ['LAST'], product: {style: 'LAST'}
  })) throw Error(JSON.stringify(payload));
}});
const method: Choice = 'LAST';
api.action_00000({choice: method, styles: [method], product: {style: method}});
api.ACTION({choice: method});
if (seen.join(',') !== 'action_00000,ACTION') throw Error('keys');
console.log('ok');
"""
        file = "Client.ts"
        command = [*compiler, "--strict", "--target", "ES2020", "--module", "CommonJS",
                   "--skipLibCheck", "--typeRoots", "./empty", "Analytics.ts", file]
        replay = ["node", "Client.js"]
    elif language == "swift":
        src = """import Foundation
var seen: [String] = []
let api = Analytics { key, hit in
    seen.append(key)
    precondition(hit["choice"] as? String == "LAST")
    if seen.count == 1 {
        precondition(hit["styles"] as? [String] == ["LAST"])
        precondition(hit["product"] as? [String:String] == ["style": "LAST"])
    }
}
let method = Analytics.Types.Choice.LAST
precondition(api.action_00000(choice: method, styles: [method], product: .init(style: method)))
precondition(api.ACTION(choice: method))
precondition(seen == ["action_00000","ACTION"])
print("ok")
"""
        file = "main.swift"
        command = [*compiler, "-module-cache-path", "cache", "-whole-module-optimization",
                   "Analytics.swift", file, "-o", "client"]
        replay = [str(root / "client")]
    else:
        src = """import opentp.generated.Analytics
fun main() {
    val seen = mutableListOf<String>()
    val api = Analytics { key, hit ->
        seen.add(key)
        check(hit["choice"] == "LAST")
        if (seen.size == 1) {
            check(hit["styles"] == listOf("LAST"))
            check(hit["product"] == mapOf("style" to "LAST"))
        }
    }
    val method = Analytics.Types.Choice.UPPER
    check(api.action_00000(choice = method, styles = listOf(method), product = Analytics.Types.Product(method)))
    check(api.ACTION(choice = method))
    check(seen == listOf("action_00000", "ACTION"))
    println("ok")
}
"""
        file = "Client.kt"
        command = [*compiler, "-J-Xmx2g", "Analytics.kt", file, "-include-runtime", "-d", "client.jar"]
        replay = ["java", "-jar", "client.jar"]
    (root / file).write_text(src.replace("UPPER", option.upper()).replace("LAST", option)
                             .replace("ACTION", last), encoding="utf-8")
    return command, replay


def measure(binary, language, size, uses, repeats):
    with tempfile.TemporaryDirectory(prefix="opentp-compile-") as directory:
        root = Path(directory).resolve()
        options = domain(root, size, uses)
        tag = dict(language=language, members=size, uses=uses, fixture=digest(root))
        suffix = {"ts": "ts", "kotlin": "kt", "swift": "swift"}[language]
        src = root / ("Analytics." + suffix)
        generation = run([binary, "generate", language, "--root", root, "-o", src], root, quiet=False)
        command, replay = client(language, root, options[-1], f"action_{uses - 1:05d}")
        tag.update(sourceBytes=src.stat().st_size, sha256=sha(src.read_bytes()), generator=generation)
        for i in range(repeats):
            build = run(command, root, quiet=False)
            check = run(replay, root)
            emit(**tag, run=i, compile=build, replay=check)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Use Python with assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--languages", nargs="+", choices=["ts", "swift", "kotlin"],
                        default=["ts", "swift", "kotlin"])
    parser.add_argument("--sizes", nargs="+", type=int, default=[1, 2, 256, 257, 4096, 4097, 24000])
    parser.add_argument("--uses", nargs="+", type=int, default=[1, 100, 1000])
    parser.add_argument("--repeat", type=int, default=2)
    args = parser.parse_args()
    toolchains = {lang: subprocess.check_output([*tools(lang), "-version" if lang == "kotlin" else "--version"],
                  stderr=subprocess.STDOUT, text=True).strip() for lang in args.languages}
    emit(binary=sha(args.binary.read_bytes()), platform=platform.platform(), tools=toolchains,
         rss="wait4 high-water mark" if hasattr(os, "wait4") else "unavailable")
    for count in args.uses:
        for size in args.sizes:
            for language in args.languages:
                measure(args.binary.resolve(), language, size, count, args.repeat)
