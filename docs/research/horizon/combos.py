# Build prediction files for GeoCalib (gated by roll uncertainty) and combinations with shotseer's detector.
import sys, os
hz = sys.argv[1]; k = sys.argv[2]
def rd(f, cols):
    out = {}
    for l in open(f):
        c = l.rstrip('\n').split('\t'); out[c[0]] = c
    return out
gc = rd(f'{hz}/gc_{k}.tsv', 5); new = rd(f'{hz}/p_new3_{k}.tsv', 5)
vis = rd(f'{hz}/p_vision_{k}.tsv', 2) if os.path.exists(f'{hz}/p_vision_{k}.tsv') else {}
def w(name, f):
    with open(f'{hz}/p_{name}_{k}.tsv', 'w') as o:
        for p in new:
            a = f(p); o.write(f"{p}\t{'' if a is None else round(a, 3)}\n")
g = lambda p: float(gc[p][1]) if p in gc else None
u = lambda p: float(gc[p][3]) if p in gc else 99
n = lambda p: float(new[p][1]) if new[p][1] else None
v = lambda p: float(vis[p][1]) if p in vis and vis[p][1] else None
w('gc', g)
for t in (0.5, 1.0, 2.0):
    w(f'gc_u{t}', lambda p, t=t: g(p) if u(p) <= t else None)
# shotseer, else GeoCalib when very sure
w('new+gc_u0.5', lambda p: n(p) if n(p) is not None else (g(p) if u(p) <= 0.5 else None))
# shotseer only when GeoCalib agrees within 1°
w('new&gc', lambda p: n(p) if n(p) is not None and g(p) is not None and abs(n(p) - g(p)) <= 1.0 else None)
# shotseer, else Vision
w('new+vision', lambda p: n(p) if n(p) is not None else v(p))
# shotseer only when Vision agrees (or Vision says < 1°: it abstains there)
w('new&vision', lambda p: n(p) if n(p) is not None and (v(p) is None and abs(n(p)) < 1.0 or v(p) is not None and abs(n(p) - v(p)) <= 1.0) else None)
