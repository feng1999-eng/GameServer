"""Loopback, synthetic keys, isolated SQLite, no production configuration."""
import os, tempfile, subprocess, socket, time, secrets, http.client
from concurrent.futures import ThreadPoolExecutor

with socket.socket() as sock:
    sock.bind(('127.0.0.1', 0))
    port = sock.getsockname()[1]
access, a, b = [secrets.token_hex(32) for _ in range(3)]

def call(key=a, name=None, rev=1, game='ninjareel', expected=200, auth=access):
    c = http.client.HTTPConnection('127.0.0.1', port, timeout=3)
    c.request('POST' if name is None else 'PUT', '/v1/players/'+game+'/me',
              (name or '').encode(), {'Authorization':'Bearer '+auth, 'X-Save-Key':key,
                                        'X-Expected-Revision':str(rev)})
    r = c.getresponse()
    data = r.read()
    c.close()
    assert r.status == expected, r.status
    return r.getheader('X-Player-Id'), r.getheader('X-Revision'), data.decode()

def ledger(key, write=False, expected=200):
    c = http.client.HTTPConnection('127.0.0.1', port, timeout=3)
    headers = {'Authorization':'Bearer '+access, 'X-Save-Key':key}
    if write:
        headers.update({'X-Expected-Revision':'0', 'X-Request-ID':secrets.token_hex(16)})
    c.request('PUT' if write else 'GET', '/v1/saves/ninjareel/0',
              b'{"routes":5}' if write else None, headers)
    r = c.getresponse()
    data = r.read()
    c.close()
    assert r.status == expected, r.status
    if not write and expected == 200:
        assert data == b'{"routes":5}' and r.getheader('X-Revision') == '1'


with tempfile.TemporaryDirectory() as tmp:
    for step in range(2):
        p = subprocess.Popen(['target/debug/game-relay'], env=dict(GS_DB=tmp+'/test.db',
                            GS_PORT=str(port), GS_ACCESS=access))
        try:
            for _ in range(100):
                assert p.poll() is None
                try:
                    socket.create_connection(('127.0.0.1',port), .1).close()
                    break
                except OSError:
                    time.sleep(.03)
            if step:
                assert call() == renamed
                ledger(a)
                ledger(b, expected=404)
                continue
            call(auth='', expected=401)
            call('x', expected=401)
            call(game='unknown', expected=404)
            call(b,'乙',expected=404)
            with ThreadPoolExecutor(4) as pool:
                profiles = list(pool.map(call, [a]*4))
            assert len(set(profiles)) == 1
            uid = profiles[0][0]
            assert uid and len({uid,call(b)[0],call(game='mahjong')[0]}) == 3
            for bad in ['', 'a'*13, '<b>', 'a\n']:
                call(a,bad,expected=400)
            call(a,'a'*49,expected=413)
            ledger(a, write=True)
            renamed = call(a,'小明_28')
            assert renamed == (uid,'2','小明_28')
            call(a,'覆盖',expected=409)
            assert call(b,'小明_28')[0] != uid
            ledger(a)
            ledger(b, expected=404)
        finally:
            p.terminate()
            p.wait(5)
print('PASS registration, rename, isolation, restart')
