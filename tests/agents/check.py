"""Execute the hand-reviewed oracle on disposable copies, with no agent or network."""
import csv
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path


HERE = Path(__file__).resolve().parent
SOURCE = HERE.parent / 'data/silver/plan'
BIN = Path(sys.argv[1]).resolve(strict=True)
EXPECT = json.loads((HERE / 'expected.json').read_text())
BATCH = HERE / 'batch.yaml'


def files(root):
    return {p.relative_to(root).as_posix(): p.read_bytes() for p in root.rglob('*') if p.is_file()}


def check(work):
    for path in SOURCE.rglob('*'):
        assert not path.is_symlink() and not path.name.startswith('opentp.cli.')
    base = shutil.copytree(SOURCE, work / 'base')
    root = shutil.copytree(base, work / 'draft')
    # Windows normalizes environment keys to uppercase. Look up each name directly.
    system = ('PATH', 'SystemRoot', 'SystemDrive', 'WINDIR', 'ComSpec', 'PATHEXT',
              'TEMP', 'TMP', 'TMPDIR')
    env = {name: os.environ[name] for name in system if name in os.environ}
    env.update(HOME=str(work), USERPROFILE=str(work), OPENTP_CACHE_DIR=str(work / 'cache'))

    def run(*args, status=0, stdin=''):
        res = subprocess.run([BIN, *args], cwd=root, text=True, encoding="utf-8", input=stdin, env=env,
                             timeout=20, capture_output=True)
        assert res.returncode == status, (args, res.returncode, res.stdout, res.stderr)
        return json.loads(res.stdout) if '--json' in args or args[:2] == ('generate', 'json') else res.stdout

    with (HERE / 'events.csv').open(encoding='utf-8', newline='') as file:
        rows = list(csv.DictReader(file))
    assert [x['id'] for x in rows] == list(EXPECT['rows'])
    before = files(base)
    initial = run('validate', '--offline', '--json')
    assert sorted(w['rule'] for w in initial['warnings']) == EXPECT['preserveWarnings']
    preview = run('import', BATCH, '--dry-run', '--json')
    assert not preview['written'] and not preview['errors'] and files(root) == before
    assert [x['file'] for x in preview['events']] == EXPECT['files']
    assert all(not e['replaces'] for e in preview['events'])
    expected = [d for d in EXPECT['rows'].values() if d['decision'] == 'create']
    assert [(d['document'], d['key']) for d in expected] == [
        (e['document'], e['key']) for e in preview['events']]
    assert not preview['skippedChecks'] and not preview['writtenFiles']
    written = run('import', BATCH, '--expect-preview', preview['previewId'], '--json')
    assert written['writtenFiles'] == EXPECT['files']
    assert written['written'] and written['events'] == preview['events']
    after = files(root)
    assert after.keys() - before.keys() == set(EXPECT['files'])
    assert all(after[k] == v for k, v in before.items())
    final = run('validate', '--offline', '--json')
    assert final['events'] == initial['events'] + 2 and initial['warnings'] == final['warnings']
    delta = run('diff', '--base-dir', base, '--fail-on', 'breaking,new-overlap', '--json')
    assert delta['summary']['breaking'] == EXPECT['newBreakingChanges']
    assert delta['summary']['newKeyPairs'] == EXPECT['newOverlaps']
    assert len(delta['changes']) == 2 and all(x['kind'] == 'eventAdded' for x in delta['changes'])
    resolved = {e['key']: e for e in run('generate', 'json', '--offline')['events']}
    obligations = {'auth::logout': ('session_id', True), 'catalog::filter': ('kind', False)}
    for event in expected:
        value = resolved[event['key']]
        assert list(value['payload']) == [event['target']]
        assert value['taxonomy'] == dict(zip(['area', 'action'], event['key'].split('::')))
        field, required = obligations[event['key']]
        fields = value['payload'][event['target']]['fields']
        assert set(fields) == {'event_name', 'platform', field} and fields[field]['required'] is required
        assert run('overlap', '--event', event['key'], '--json')['keyPairs'] == 0
    for test in EXPECT['hits']:
        out = run('match', '-', '--target', test['target'], '--current-only', '--expect', test['key'],
                  '--json', stdin=json.dumps(test['hit']), status=int(test['outcome'] != 'matched'))
        assert out['outcome'] == test['outcome']
    # A reviewed repeat has no additions. The CLI must still reject a blind re-import.
    assert sum(e['key'] not in resolved for e in expected) == EXPECT['repeatCreates']
    repeat = run('import', BATCH, '--dry-run', '--json', status=1)
    assert not repeat['written'] and len(repeat['errors']) == 2 and files(root) == after
    dest = 'events.gen.mts'
    gen = ['generate', 'ts', '--offline', '--target', 'web', '-o', dest]
    run(*gen)
    run(*gen, '--check')
    example = """
import {trackAuthLogout} from './events.gen.mts'
trackAuthLogout({send(key, payload) {console.log(JSON.stringify({key, payload}))}}, {sessionId: 'sample'})
"""
    node = subprocess.run(['node', '--input-type=module', '-e', example], text=True,
                          cwd=root, env=env, encoding='utf-8', capture_output=True, timeout=15)
    assert node.returncode == 0, (node.returncode, node.stderr, node.stdout)
    emitted = json.loads(node.stdout)
    assert emitted == {'key': EXPECT['hits'][0]['key'], 'payload': EXPECT['hits'][0]['hit']}
    run('match', '-', '--target', 'web', '--current-only', '--expect', emitted['key'],
        '--json', stdin=json.dumps(emitted['payload']))
    assert files(base) == before
    return {'before': initial['events'], 'after': final['events'], 'delta': delta['summary'],
            'checks': len(EXPECT['hits']), 'generated_call_replayed': True,
            'unguarded_reimport': 'existing destinations rejected'}


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as tmp:
        print(json.dumps(check(Path(tmp)), indent=2))
