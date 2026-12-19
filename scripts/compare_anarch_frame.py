#!/usr/bin/env python3
"""Compara o frame do Rust (PPM de XENIA_PROBE_SWAP_PPM) com um PNG de referência do Canary,
aplicando a rampa de gama de 256 entradas gravada no .xtr do Canary (arredondamento 10->8 bits
(v*255+511)//1023). Imprime a fração de pixels idênticos por faixa horizontal.
Uso: python3 -I scripts/compare_anarch_frame.py RUST.ppm CANARY.png CANARY.xtr [altura_da_faixa]"""
import os, struct, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from canary_xtr_draws import snappy_decode
from PIL import Image


def gamma_table(xtr_path):
    d = open(xtr_path, 'rb').read()
    p, ramp = 48, None
    while p < len(d):
        t, = struct.unpack_from('<I', d, p)
        if t == 4:
            _, c = struct.unpack_from('<II', d, p + 4); p += 12 + 4 * c
        elif t in (0, 2): p += 12
        elif t in (1, 3, 5): p += 4
        elif t in (6, 7):
            _, _, el, _ = struct.unpack_from('<IIII', d, p + 4); p += 20 + el
        elif t == 8:
            _, el = struct.unpack_from('<II', d, p + 4); p += 12 + el
        elif t == 9: p += 8
        elif t == 10:
            el, = struct.unpack_from('<I', d, p + 24 - 4); p += 24 + el
        elif t == 11:
            _, fmt, el = struct.unpack_from('<III', d, p + 4)
            raw = d[p + 16:p + 16 + el]
            ramp = snappy_decode(raw) if fmt == 1 else raw
            p += 16 + el
        else:
            raise SystemExit(f'comando de trace desconhecido {t}')
    if ramp is None:
        raise SystemExit('o trace não tem rampa de gama')
    table = struct.unpack_from('<256I', ramp, 0)
    return [[(((table[i] >> shift) & 0x3FF) * 255 + 511) // 1023 for i in range(256)]
            for shift in (20, 10, 0)]  # R, G, B


def main():
    rust_path, canary_path, xtr_path = sys.argv[1:4]
    band = int(sys.argv[4]) if len(sys.argv) > 4 else 108
    lut = gamma_table(xtr_path)
    rust = Image.open(rust_path).convert('RGB')
    canary = Image.open(canary_path).convert('RGB')
    if rust.size != canary.size:
        raise SystemExit(f'tamanhos diferentes: {rust.size} vs {canary.size}')
    r, c = rust.tobytes(), canary.tobytes()
    width, height = rust.size
    total_bad = 0
    for y0 in range(0, height, band):
        y1 = min(y0 + band, height)
        bad = 0
        for y in range(y0, y1):
            row = y * width * 3
            for x in range(width):
                o = row + x * 3
                if (lut[0][r[o]], lut[1][r[o + 1]], lut[2][r[o + 2]]) != (c[o], c[o + 1], c[o + 2]):
                    bad += 1
        total_bad += bad
        print(f'linhas {y0:4}-{y1:4}: {100 * (1 - bad / ((y1 - y0) * width)):7.3f}% idênticos')
    print(f'total: {100 * (1 - total_bad / (width * height)):.3f}% idênticos')


if __name__ == '__main__':
    main()
