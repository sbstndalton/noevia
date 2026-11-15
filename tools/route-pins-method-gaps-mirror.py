#!/usr/bin/env python3
# Independent mirror of crates/route-pins method_gaps over the recording alone (council p30): the counts pinned in
# method_gaps_tests.rs the_recording_and_the_pinned_manifest_give_the_mirrors_counts. Usage: python3 -I THIS NOEVIA_RS_DIR
# Prints: gaps, rows, counts per answer, then one H line per Node-handler gap.
import re,json,sys
root=sys.argv[1]
t=open(root+'/contracts/http/routes.toml').read()
rows=[]
for b in t.split('[[route]]')[1:]:
    p=re.search(r'^path = "([^"]+)"',b,re.M).group(1)
    o=re.search(r'^owner = "([^"]+)"',b,re.M).group(1)
    m=re.search(r'^methods = \[(.*)\]',b,re.M)
    ms=re.findall(r'"([A-Z]+)"',m.group(1)) if m else None
    ca=bool(re.search(r'^catch_all = true',b,re.M))
    rows.append((p,o,ms,ca))
norm=lambda p: re.sub(r'\{[^}]*\}','{}',p)
man={(l.split(' ',1)[0],norm(l.split(' ',1)[1])) for l in open(root+'/crates/route-pins/fixtures/front-owned-routes.txt').read().splitlines() if l}
d=json.load(open(root+'/crates/route-pins/fixtures/node-refusal-stubs.json'))
behind={};bm={}
for s in d['stubs']:
    for p,h in (s.get('behind') or {}).items(): behind.setdefault(p,set()).update(h)
    for h,ms in (s.get('behind_methods') or {}).items(): bm.setdefault(h,ms)
def lines_for(m,p):
    out=set()
    for q,hs in behind.items():
        if norm(q)!=norm(p): continue
        for h in hs:
            named=bm.get(h)
            if named is None or any(x==m or (x=='GET' and m=='HEAD') for x in named): out.add(h)
    return sorted(out)
M=["GET","HEAD","POST","PUT","PATCH","DELETE","OPTIONS"]
c={'pin':0,'gated':0,'handler':0,'unnamed':0};gaps=0;grows=set();out=[]
for p,o,ms,ca in rows:
    if ca: continue
    for m in M:
        if (m,norm(p)) in man: continue
        gaps+=1;grows.add(p)
        ans=None
        for s in d['stubs']:
            if s.get('error'): continue
            r=next((r for r in s.get('refusals',[]) if not r.get('error') and r['method']==m and not (len(r['path'])>1 and r['path'].endswith('/')) and r.get('pattern') is not None and norm(r['pattern'])==norm(p)),None)
            if r:
                g=bool(s.get('env')) or bool(s.get('switched'))
                ans=('gated' if g else 'pin',s['file'],r['status']);break
        if ans is None:
            ls=lines_for(m,p); ans=('handler',ls) if ls else ('unnamed',)
        c[ans[0]]+=1; out.append((m,p,ans))
print(gaps,len(grows),c)
for x in out:
    if x[2][0]=='handler': print('H',x[0],x[1],x[2][1][:3])
