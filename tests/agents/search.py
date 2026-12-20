"""Labelled lexical retrieval cases, independent of the ranking implementation."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


# Canonical key, former key, human taxonomy, dictionary, typo, short query,
# independent multilingual query and dictionary term.
CASES = [
    ('auth::login','sign_in','Вход в приложение', ['passkey','totp'], 'logni', 'вх','вход','passkey'),
    ('auth::logout','sign_out','Выход из приложения', ['expiry','explicit'], 'lgout', 'вы','выход','expiry'),
    ('auth::register','signup','Создание профиля', ['referrer','invitation'], 'regster', 'со','профиля','referrer'),
    ('account::restore','recover','Réinitialiser accès', ['backup','phrase'], 'restor', 'ré','reinitialiser','phrase'),
    ('cart::add','basket_put','カート追加', ['upsell','listing'], 'baskt put', '追加','カート追加','upsell'),
    ('cart::remove','basket_delete','Удаление товара', ['swipe','trash'], 'remve', 'уд','удаление','swipe'),
    ('checkout::started','order_begin','Inicio de compra', ['pickup','courier'], 'chekout start', 'in','compra','courier'),
    ('checkout::paid','payment_confirm','決済完了', ['debit','credit'], 'paymnt', '決済','完了','debit'),
    ('search::query','lookup','Buscar artículos', ['suggestion','keyboard'], 'qurey', 'bu','articulos','keyboard'),
    ('search::filters','facets','Фильтры каталога', ['availability','price'], 'filtrs', 'фи','каталога','availability'),
    ('support::chat','help_desk','Chat mit Berater', ['human','assistance'], 'suport chat', 'he','berater','assistance'),
    ('media::play','watch_video','Reprodução de vídeo', ['autoplay','fullscreen'], 'vido', 'ví','reproducao','fullscreen'),
]
NEGATIVES = ['ʬʬʬ', '不存在', 'zzzzzzz', '무관', 'ΩΩΩΩ']


def fixture(root, version):
    december=version=='2026-12'
    def write(path, fields):
        dest=root/path
        dest.parent.mkdir(parents=True,exist_ok=True)
        dest.write_text(json.dumps({'opentp':version,**fields},ensure_ascii=False),encoding='utf-8')
    write('opentp.yaml',{'info':{'title':'Search','version':'1'},'spec':{
        'paths':{'events':{'root':'/events','template':'{area}/{action}.yaml'},
                 **({'types':{'root':'/types'}} if december else {'dictionaries':{'root':'/dictionaries'}})},
        'events':{'taxonomy':{name:{'title':name.title(),'type':'string'} for name in ['area','action','summary']},
                  'payload':{'targets':{'all':['web']},'schema':{'channel':{'type':'string'}}}},
        'targets':{'all':{'schema':{'code':{'type':'string','policy':'fixed'}}}}}})
    for i,(key,old,title,terms,*_) in enumerate(CASES):
        if december:
            write(f'types/Channel{i}.yaml',{'type':'string','enum':terms})
        else:
            write(f'dictionaries/terms{i}.yaml',{'dict':{'type':'string','values':terms}})
        channel={'type':f'Channel{i}'} if december else {'dict':f'terms{i}'}
        write('events/'+key.replace('::','/')+'.yaml',{'event':{
            'key':key,'aliases':[{'key':old}],'taxonomy':{'summary':title},
            'payload':{'schema':{'code':{'value':key},'channel':channel}}}})
        for action in ['view','cancel','start','repeat','complete']:
            other=key+'_'+action
            write('events/'+other.replace('::','/')+'.yaml',{'event':{
                'key':other,'payload':{'schema':{'code':{'value':other}}}}})


def check(exe,root,version):
    system = ('SystemRoot', 'WINDIR', 'TEMP', 'TMP', 'TMPDIR')
    env = {name: os.environ[name] for name in system if name in os.environ}
    env.update(HOME=str(root),USERPROFILE=str(root),PATH='')
    subprocess.run([exe,'validate','--root',root],check=True,capture_output=True,env=env)
    with subprocess.Popen([exe,'mcp','--root',root],env=env,stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE,stderr=subprocess.DEVNULL) as proc:
        def search(query):
            msg={'jsonrpc':'2.0','id':1,'method':'tools/call',
                 'params':{'name':'search_events','arguments':{'query':query,'limit':20}}}
            proc.stdin.write((json.dumps(msg)+'\n').encode())
            proc.stdin.flush()
            data=json.loads(proc.stdout.readline())['result']['structuredContent']
            assert data['eventCount']==72
            return [r['key'] for r in data['results']]

        groups={name:[] for name in ['key','alias','typo','short','multilingual','dictionary']}
        for key,alias,_,_,*terms in CASES:
            for group,query in zip(groups,[key,alias,*terms]):
                keys=search(query)
                rank=keys.index(key)+1 if key in keys else None
                if group in ['key','alias']:
                    assert rank==1,(group,query,keys)
                groups[group].append(rank)
        if version=='2026-12':
            for i,(key,*_) in enumerate(CASES):
                assert search(f'Channel{i}')[0]==key, (i,key)
        empty=[q for q in NEGATIVES if not search(q)]
        assert empty == NEGATIVES, empty
        proc.stdin.close()
        assert proc.wait(timeout=10)==0
    ranks=sum(groups.values(),[])
    def hits(rs):
        return {f'hit@{k}':sum(1 for r in rs if r and r<=k) for k in (1,5,20)}
    return dict(version=version, typeQueries=len(CASES) if version=='2026-12' else 0,
                queries=len(ranks),**hits(ranks),groups={g:hits(rs) for g,rs in groups.items()},
                negatives=len(NEGATIVES),empty=len(empty))


if __name__=='__main__':
    with tempfile.TemporaryDirectory(prefix='opentp-search-') as tmp:
        for version in ('2026-11','2026-12'):
            root=Path(tmp)/version
            fixture(root, version)
            for binary in sys.argv[1:]:
                print(json.dumps(check(Path(binary).resolve(),root,version)))
