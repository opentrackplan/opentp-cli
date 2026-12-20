"""Local OpenTrackPlan agent workflow benchmarks. No credentials or model calls."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import time


def emit(**row):
    print(json.dumps(row, separators=(',', ':')), flush=True)


def event(spec, index, broad=False):
    key = f'cart::item{index}'
    schema = {} if broad else {'code': {'value': f'item{index}'}}
    return json.dumps({'opentp': spec, 'event': {'key': key, 'taxonomy': {},
                       'payload': {'schema': schema}}}) + '\n'


def create(root, size, spec, broad=False):
    root.mkdir()
    (root / 'events/cart').mkdir(parents=True)
    folder = 'types' if spec == '2026-12' else 'dictionaries'
    (root / folder).mkdir()
    (root / 'opentp.yaml').write_text("""opentp: VERSION
info: { title: Shop, version: "1" }
spec:
  paths:
    events: { root: /events, template: "{area}/{event}.yaml" }
    dictionaries: { root: /dictionaries }
  events:
    taxonomy:
      area: {title: Area, type: string, required: true}
      event: {title: Event, type: string, required: true}
    payload:
      targets: {all: [web]}
      schema:
        code: {type: string}
""".replace('VERSION', spec).replace('dictionaries', folder), encoding='utf-8')
    (root / 'opentp.cli.yaml').write_text(
        "opentp: " + spec + "\nkeygen: { template: '{area}::{event}' }\n", encoding='utf-8')
    count = 24000 if size == 1000 else 10
    values = list(range(count))
    definition = ({'type': 'integer', 'enum': values} if spec == '2026-12'
                  else {'dict': {'type': 'integer', 'values': values}})
    (root / folder / 'catalog.yaml').write_text(json.dumps({'opentp': spec, **definition}))
    for i in range(size):
        (root / f'events/cart/item{i}.yaml').write_text(event(spec, i, broad))


def bench(exe, work, size, spec, mode, old, quick):
    system = ('SystemRoot', 'WINDIR', 'TEMP', 'TMP', 'TMPDIR')
    env = {name: os.environ[name] for name in system if name in os.environ}
    env.update(HOME=str(work), USERPROFILE=str(work), PATH='', OPENTP_CACHE_DIR=str(work / 'cache'))
    plan = work / 'plan'
    cwd = work
    broad = mode == 'broad'
    if mode == 'pin':
        ref = 'file:///local-unavailable#fixture'
        key = hashlib.sha256(ref.encode()).hexdigest()[:16]
        plan = work / 'cache/plans' / key
        plan.parent.mkdir(parents=True)
        (work / 'opentp.cli.yaml').write_text(f'opentp: {spec}\nplan: git+{ref}\n')
    else:
        cwd = plan
    create(plan, size, spec, broad)
    if mode == 'pin':
        (plan / '.git/objects').mkdir(parents=True)
        (plan / '.git/HEAD').write_text('b' * 40 + '\n')
    tag = dict(build='control' if old else 'candidate', mode=mode, events=size, spec=spec)
    peak = 0

    def bytes_and_time(label, run, large=False, setup=None, reset=None):
        nonlocal peak
        samples = []
        sizes = []
        times = 1 if quick else 5 if large else 30
        for iteration in range(0 if quick else -3, times):
            if setup:
                setup()
            start = time.perf_counter_ns()
            response = run()
            ms = (time.perf_counter_ns() - start) / 1e6
            if reset:
                reset()
            if iteration >= 0:
                samples.append(round(ms, 3))
                sizes.append(len(response))
        emit(**tag, operation=label, samplesMs=samples, medianMs=statistics.median(samples),
             p95Ms=sorted(samples)[math.ceil(.95 * times)-1] if times >= 20 else None,
             responseBytes=max(sizes))

    def command(*args, status=0):
        proc = subprocess.run([exe, *args], env=env, cwd=cwd, timeout=90, capture_output=True)
        assert proc.returncode == status, (args,proc.stderr[:500],proc.stdout[:500])
        return proc.stdout

    def server():
        return subprocess.Popen([exe, 'mcp'], cwd=cwd, env=env,
                                stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                stderr=subprocess.DEVNULL)

    def send(proc, name, args):
        message = {'id': 1, 'jsonrpc': '2.0', 'method': 'tools/call',
                   'params': {'name': name, 'arguments': args}}
        proc.stdin.write((json.dumps(message) + '\n').encode())
        proc.stdin.flush()
        result = proc.stdout.readline()
        assert len(result) <= 256 * 1024, (name, len(result))
        reply = json.loads(result)
        assert 'error' not in reply and not reply['result'].get('isError'), result[:360]
        return result

    def close(proc):
        proc.stdin.close()
        assert proc.wait(timeout=10) == 0
        proc.stdout.close()

    def cold():
        process = server()
        try:
            return send(process, 'describe_plan', {})
        finally:
            close(process)

    def call(tool, **args):
        return send(proc, tool, args)

    def sample_memory():
        nonlocal peak
        if os.name == 'posix':
            try:
                result = subprocess.run(['ps', '-o', 'rss=', '-p', str(proc.pid)], capture_output=True)
            except OSError:
                return
            if result.stdout.strip().isdigit():
                peak = max(peak, int(result.stdout))

    def load(reply):
        return json.loads(reply)['result']['structuredContent']

    bytes_and_time('cold-mcp-describe', cold, True)
    proc = server()
    try:
        assert load(call('describe_plan'))['counts']['events'] == size
        sample_memory()
        args = {'key': 'cart::item0'}
        draft = event(spec, size, broad)
        for label, fn in [
            ('describe', lambda: call('describe_plan')),
            ('search', lambda: call('search_events', query='cart::item0')),
            ('event', lambda: call('get_event', **args)),
            ('draft', lambda: call('validate_event_draft', yaml=draft, path=f'cart/item{size}.yaml')),
        ]:
            bytes_and_time(label, fn)
            sample_memory()
        first = plan / 'events/cart/item0.yaml'
        first.write_text(event(spec, 0, broad) + '# edit 0\n')

        def replace_same(path, text):
            st = path.stat()
            path.write_text(text)
            os.utime(path, ns=(st.st_atime_ns, st.st_mtime_ns))
            assert path.stat().st_size == st.st_size

        def change():
            replace_same(first, event(spec, 0, broad) + ('# edit 1\n' if '# edit 0' in first.read_text() else '# edit 0\n'))

        bytes_and_time('reload-event', lambda: call('get_event', **args), True, setup=change)
        sample_memory()
        typed = spec == '2026-12'
        scope = 'type' if typed else 'dictionary'
        tool = 'get_type' if typed else 'get_dictionary'
        field = 'members' if typed else 'values'
        path = plan / ('types' if typed else 'dictionaries') / 'catalog.yaml'
        query = {'id' if typed else 'name': 'catalog'}
        if size == 1000:
            bytes_and_time(scope+'-page', lambda: call(tool, **query))
            def full():
                found = []
                raw = bytearray()
                args = dict(query, limit=5000)
                seen = set()
                while True:
                    page = call(tool, **args)
                    raw.extend(page)
                    data = load(page)
                    found.extend(data[field])
                    if 'nextCursor' not in data:
                        break
                    args['cursor'] = data['nextCursor']
                    assert args['cursor'] not in seen
                    seen.add(args['cursor'])
                assert found == list(range(24000))
                return raw
            bytes_and_time(scope+'-all', full, True)
        expected = 0
        def reorder():
            nonlocal expected
            doc = json.loads(path.read_text())
            domain = doc['enum'] if typed else doc['dict']['values']
            domain[0],domain[1] = domain[1],domain[0]
            expected = domain[0]
            replace_same(path,json.dumps(doc))
        def reloaded():
            page = call(tool,**query)
            assert load(page)[field][0] == expected, 'MCP reused a stale domain'
            return page
        bytes_and_time('reload-'+scope, reloaded, True, setup=reorder)
        sample_memory()
        if mode == 'pin':
            return
        for n in (1, 10, 100):
            source = '---\n'.join(event(spec, size + i, broad) for i in range(n))
            review = load(call('preview_import', yaml=source))
            assert review['errorCount'] == 0 and review['eventCount'] == n, str(review)[:240]
            bytes_and_time(f'mcp-preview-{n}', lambda: call('preview_import', yaml=source), True)
        sample_memory()
    finally:
        emit(**tag, operation='mcp-memory', sampledPeakKiB=peak or None)
        close(proc)
    local = ['--offline']
    bytes_and_time('cli-validate', lambda: command('validate', '--json', *local), True)
    bytes_and_time('cli-export', lambda: command('generate', 'json', *local), True)
    if mode != 'sparse':
        return
    batch = work / 'batch.yaml'
    for n in (1, 10, 100):
        batch.write_text('---\n'.join(event(spec, size+i) for i in range(n)))

        def preview():
            return command('import', batch, '--dry-run', '--json')
        bytes_and_time(f'cli-preview-{n}', preview, True)
        flag = ['--expect-preview', json.loads(preview())['previewId']]
        if n == 1:
            reorder()
            rejected = command('import', batch, '--json', *flag, status=1)
            assert not (plan / f'events/cart/item{size}.yaml').exists()
            assert b'preview' in rejected.lower(), rejected[:350]
            reorder()

        def apply():
            return command('import', batch, '--json', *flag)

        def remove():
            for i in range(n):
                (plan / f'events/cart/item{size+i}.yaml').unlink()
        bytes_and_time(f'apply-{n}', apply, True, reset=remove)
        apply()
        bytes_and_time(f'repeat-{n}', lambda: command(
            'import', batch, '--dry-run', '--json', status=1), True)
        remove()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('candidate', type=Path)
    parser.add_argument('control', type=Path, help='verified published v0.17.0 binary')
    parser.add_argument('--quick', action='store_true', help='one untimed qualification pass')
    parser.add_argument('--sizes', nargs='+', type=int, default=[100, 1000, 10000])
    options = parser.parse_args()
    for path in (options.candidate, options.control):
        version = subprocess.check_output([path.resolve(), '--version'], text=True).split()[1]
        assert version == ('v0.17.0' if path == options.control else 'v0.18.0')
        emit(version=version, bytes=path.stat().st_size, sha256=hashlib.sha256(path.read_bytes()).hexdigest())
    profiles = [(n,'2026-11','sparse') for n in options.sizes]
    profiles += [(100,'2026-11','broad'),(1000,'2026-09','legacy'),(1000,'2026-11','pin')]
    profiles += [(n,'2026-12','sparse') for n in options.sizes]
    profiles += [(100,'2026-12','broad'), (1000,'2026-12','pin')]
    for index,(size, spec, mode) in enumerate(profiles):
        pair = [options.candidate] if spec == '2026-12' else [options.control, options.candidate]
        if index % 2:
            pair.reverse()
        for path in pair:
            with tempfile.TemporaryDirectory(prefix='opentp-bench-') as tmp:
                bench(path.resolve(),Path(tmp),size,spec,mode,path==options.control,options.quick)
