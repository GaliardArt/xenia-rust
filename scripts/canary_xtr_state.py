#!/usr/bin/env python3
"""Reconstrói o estado de registradores em cada draw de um trace .xtr do Canary e imprime
os registradores-chave, constantes de busca e vértices do draw 1.
Uso: python3 -I scripts/canary_xtr_state.py FRAME.xtr"""
import sys, struct
import os
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
from canary_xtr_draws import parse
ev=parse(sys.argv[1])
reg=[0]*0x5200
for e in ev:
    if e[0]==10:
        first,cnt,raw=e[1],e[2],e[3]
        for i in range(cnt): reg[first+i]=struct.unpack_from('<I',raw,4*i)[0]
        break
names={0x2000:'RB_SURFACE_INFO',0x2001:'RB_COLOR_INFO',0x2104:'RB_COLOR_MASK',0x2208:'RB_MODECONTROL',0x2200:'RB_DEPTHCONTROL',0x2201:'RB_BLENDCONTROL0',0x2206:'PA_CL_VTE_CNTL',0x2081:'WIN_SCISSOR_TL',0x2082:'WIN_SCISSOR_BR',0x2080:'WIN_OFFSET',0x2180:'SQ_PROGRAM_CNTL',0x2184:'SQ_VS_PROGRAM',0x2183:'SQ_PS_PROGRAM',0x2205:'PA_SU_SC_MODE',0x2010:'RB_COLORCONTROL',0x2100:'unk2100',0x2181:'SQ_CONTEXT_MISC',0x2182:'SQ_INTERPOLATOR',0x2204:'PA_CL_CLIP_CNTL',0x2307:'SQ_VS_CONST',0x2308:'SQ_PS_CONST',0x2302:'PA_SU_VTX_CNTL',0x2312:'PA_SC_AA_MASK',0x2318:'RB_COPY_CONTROL',0x2319:'RB_COPY_DEST_BASE',0x231A:'RB_COPY_DEST_PITCH',0x231B:'RB_COPY_DEST_INFO',0x231C:'RB_COPY_DEST_PITCH2',0x2316:'RB_COPY_REF',0x2317:'RB_COPY_SURFACE_SLICE',0x2002:'RB_COLOR1_INFO',0x2003:'RB_COLOR2_INFO',0x2004:'RB_COLOR3_INFO',0x2005:'RB_DEPTH_INFO',0x2301:'PA_SC_WINDOW_SCISSOR',0x2314:'RB_BLEND_RGBA',0x2315:'RB_COLOR_CLEAR'}
n=0
for e in ev:
    if e[0]!=4: continue
    w=e[3]; h=w[0]; ty=h>>30
    if ty==0:
        base=h&0x7fff; cnt=((h>>16)&0x3fff)+1; one=(h>>15)&1
        for i in range(cnt):
            if 1+i<len(w): reg[base+(0 if one else i)]=w[1+i]
    elif ty==3:
        op=(h>>8)&0x7f
        if op in (0x2b,0x27): print(f'  shader load op {hex(op)}:',[hex(x) for x in w[1:6]],'len',len(w))
        if op in (0x36,0x22):
            n+=1; print(f'DRAW {n} op {hex(op)} words',[hex(x) for x in w[1:]])
            for r,nm in sorted(names.items()): print(f'    {nm}({hex(r)})={reg[r]:#x}')
            for c in range(0,32):
                v=[reg[0x4800+c*6+k] for k in range(6)]
                if v[0]&3==2 or (v[0]&3==1 and any(v)): print(f'    fetch{c}: type{v[0]&3}',[hex(x) for x in v])

# vertex fetch constants + vertex data at draw 1
import itertools
mem={}
def put(base,data):
    for i in range(0,len(data)-3,4): mem[base+i]=data[i:i+4]
reg2=[0]*0x5200
for e in ev:
    if e[0]==10:
        first,cnt,raw=e[1],e[2],e[3]
        for i in range(cnt): reg2[first+i]=struct.unpack_from('<I',raw,4*i)[0]
        break
for e in ev:
    if e[0]==4 and (e[3][0]>>30)==3 and (((e[3][0]>>8)&0x7f) in (0x36,0x22)): break
    if e[0]==4 and (e[3][0]>>30)==0:
        w=e[3];h=w[0];base=h&0x7fff;cnt=((h>>16)&0x3fff)+1;one=(h>>15)&1
        for i in range(cnt):
            if 1+i<len(w): reg2[base+(0 if one else i)]=w[1+i]
    if e[0]==6: put(e[1],e[2])
print('--- vertex fetch constants at draw 1 (2 dwords each, type bits 1:0 == 3)')
for k in range(96):
    d0=reg2[0x4800+k*2]; d1=reg2[0x4801+k*2]
    if d0&3==3: print(k,hex(d0),hex(d1),'addr',hex(d0&~3),'size dwords',d1>>2)
for e in ev:
    if e[0]==6: put(e[1],e[2])
print('--- vertex data at 0x1fc53640 (draw 1 fetch const 0), 21 dwords as BE floats')
vals=[]
for i in range(21):
    a=0x1fc53640+4*i
    b=mem.get(a)
    if b is None:
        # try covering reads
        vals.append(None); continue
    vals.append(struct.unpack('>f',b)[0])
for v in range(0,21,7): print(vals[v:v+7])
print('--- memory reads (base,len)')
for e in ev:
    if e[0]==6: print(hex(e[1]),len(e[2]), end=' | ')
print()
