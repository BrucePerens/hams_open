# SPDX-License-Identifier: AGPL-3.0-or-later
"""Pull a symbol (and its pin table) out of the KiCad standard symbol libraries."""
import re,sys
import os
SYM = os.environ.get('KICAD9_SYMBOL_DIR', '/usr/share/kicad/symbols') + '/'
def extract(lib,name):
    t=open(SYM+lib+'.kicad_sym').read()
    m=re.search(r'\n\t\(symbol "%s"\n'%re.escape(name),t)
    if not m: raise KeyError(lib+':'+name)
    i=m.start()+1; d=0; j=i
    while True:
        c=t[j]
        if c=='(' : d+=1
        elif c==')':
            d-=1
            if d==0: break
        elif c=='"':
            j=t.index('"',j+1) if True else j
            while t[j-1]=='\\': j=t.index('"',j+1)
        j+=1
    return t[i:j+1]
def pins(s):
    out=[]
    for m in re.finditer(r'\(pin (\w+) (\w+)\s+\(at ([-\d.]+) ([-\d.]+) (\d+)\)\s+\(length ([\d.]+)\)(.*?)\(name "([^"]*)".*?\(number "([^"]*)"',s,re.S):
        out.append(dict(num=m.group(9),name=m.group(8),x=float(m.group(3)),y=float(m.group(4)),ang=int(m.group(5)),len=float(m.group(6)),hide='hide' in m.group(7)))
    return out
if __name__=='__main__':
    for a in sys.argv[1:]:
        lib,n=a.split(':'); s=extract(lib,n)
        print(a,'extends' in s[:300], [ (p['num'],p['name']) for p in pins(s)])
