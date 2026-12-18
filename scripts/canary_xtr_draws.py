#!/usr/bin/env python3
"""Lista os packets/draws de um trace .xtr do Xenia Canary (formato: src/xenia/gpu/trace_protocol.h).
Uso: python3 -I scripts/canary_xtr_draws.py FRAME.xtr
Palavras de packet vêm em big-endian (memória do guest crua)."""
import struct, sys, collections
def snappy_decode(b):
    i=0; n=0; s=0
    while True:
        c=b[i]; i+=1; n|=(c&0x7f)<<s; s+=7
        if not c&0x80: break
    out=bytearray()
    while i<len(b):
        t=b[i]; i+=1; k=t&3
        if k==0:
            l=t>>2
            if l>=60:
                nb=l-59; l=int.from_bytes(b[i:i+nb],'little'); i+=nb
            l+=1; out+=b[i:i+l]; i+=l
        else:
            if k==1: l=((t>>2)&7)+4; o=((t>>5)<<8)|b[i]; i+=1
            elif k==2: l=(t>>2)+1; o=int.from_bytes(b[i:i+2],'little'); i+=2
            else: l=(t>>2)+1; o=int.from_bytes(b[i:i+4],'little'); i+=4
            for _ in range(l): out.append(out[-o])
    assert len(out)==n
    return bytes(out)
def parse(path):
    d=open(path,'rb').read(); p=48; ev=[]
    while p<len(d):
        t,=struct.unpack_from('<I',d,p)
        if t==4:
            a,c=struct.unpack_from('<II',d,p+4); ev.append((t,a,c,struct.unpack_from('>%dI'%c,d,p+12))); p+=12+4*c
        elif t in (0,2):
            a,c=struct.unpack_from('<II',d,p+4); ev.append((t,a,c)); p+=12
        elif t in (1,3,5): ev.append((t,)); p+=4
        elif t in (6,7):
            base,fmt,el,dl=struct.unpack_from('<IIII',d,p+4); p+=20
            raw=d[p:p+el]; p+=el
            ev.append((t,base,snappy_decode(raw) if fmt==1 else raw))
        elif t==8:
            fmt,el=struct.unpack_from('<II',d,p+4); p+=12+el; ev.append((t,))
        elif t==9:
            e,=struct.unpack_from('<I',d,p+4); p+=8; ev.append((t,e))
        elif t==10:
            first,cnt,cb,fmt,el=struct.unpack_from('<IIIII',d,p+4); p+=24
            raw=d[p:p+el]; p+=el
            ev.append((t,first,cnt,snappy_decode(raw) if fmt==1 else raw))
        elif t==11:
            _,fmt,el=struct.unpack_from('<III',d,p+4); p+=16+el; ev.append((t,))
        else: raise SystemExit(f'bad type {t} at {p}')
    return ev

if __name__=='__main__':
    ev=parse(sys.argv[1])
    print('eventos', dict(collections.Counter(e[0] for e in ev)))
    ops=collections.Counter(); draws=[]
    for e in ev:
        if e[0]!=4: continue
        w=e[3]; h=w[0]; ty=h>>30
        if ty==3:
            op=(h>>8)&0x7f; ops[hex(op)]+=1
            if op in (0x22,0x36,0x34): draws.append((hex(op),[hex(x) for x in w[1:4]]))
        else: ops['type%d'%ty]+=1
    print('opcodes', dict(ops)); print('draws', len(draws)); 
    for x in draws[:12]: print(x)
