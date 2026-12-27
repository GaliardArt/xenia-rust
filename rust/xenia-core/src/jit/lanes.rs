//! Vector instructions on bytes, halfwords and words, as video and audio decoders use them.
//!
//! What handles every lane by itself works on native words, where the lanes only sit in another
//! order. `VSCR[SAT]` is not kept: titles do not look at it.

use super::*;

const BYTES: Type = types::I8X16;
const HALVES: Type = types::I16X8;
const WORDS: Type = types::I32X4;

/// What an instruction does to the halves of a wider lane.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    /// The first one of the guest: the upper bits.
    Even,
    Odd,
}

#[derive(Clone, Copy)]
enum Shift {
    Left,
    Right,
    Arithmetic,
    Rotate,
}

impl Translator<'_> {
    /// The same constant in every lane of `ty`.
    fn every(&mut self, ty: Type, value: u32) -> Value {
        let bytes: Vec<u8> = match ty {
            BYTES => vec![value as u8; 16],
            HALVES => (value as u16).to_le_bytes().repeat(8),
            _ => value.to_le_bytes().repeat(4),
        };
        let constant = self.b.func.dfg.constants.insert(bytes.into());
        self.b.ins().vconst(ty, constant)
    }

    fn table(&mut self, entry: impl FnMut(usize) -> u8) -> Value {
        let bytes: Vec<u8> = (0..16).map(entry).collect();
        let constant = self.b.func.dfg.constants.insert(bytes.into());
        self.b.ins().vconst(BYTES, constant)
    }

    /// An operation that treats all lanes alike.
    fn lanes<const N: usize>(
        &mut self,
        ty: Type,
        vd: usize,
        sources: [usize; N],
        operation: impl FnOnce(&mut Self, [Value; N]) -> Value,
    ) {
        let native = ty != BYTES
            || sources
                .iter()
                .any(|register| self.cache.vr[*register].words.is_some());
        let values = sources.map(|register| {
            let value = if native {
                self.words(register)
            } else {
                self.vector(register)
            };
            self.cast(ty, value)
        });
        let value = operation(self, values);
        if native {
            self.set_words(vd, value);
        } else {
            self.set_vector(vd, value);
        }
    }

    fn four(&mut self, lanes: [u32; 4]) -> Value {
        let bytes: Vec<u8> = lanes.iter().flat_map(|lane| lane.to_le_bytes()).collect();
        let constant = self.b.func.dfg.constants.insert(bytes.into());
        self.b.ins().vconst(types::I32X4, constant)
    }

    /// vupkd3d128: a vertex format to floats. Returns whether the format is known here.
    pub(super) fn unpack_d3d(&mut self, vd: usize, vb: usize, format: u32) -> bool {
        const ONE: u32 = 0x3F80_0000;
        /// 3.0: integers are added to its lowest bits.
        const THREE: u32 = 0x4040_0000;
        /// A byte of the zero vector.
        const NONE: u8 = 16;
        let raw = self.vector(vb);
        let zero = self.every(BYTES, 0);
        // The big-endian halfwords at the end, one per lane: as the upper or the lower half.
        let halves = |count: usize, upper: bool| -> [u8; 16] {
            std::array::from_fn(|index| {
                let (lane, byte) = (index / 4, index % 4);
                match byte.checked_sub(if upper { 2 } else { 0 }) {
                    Some(byte) if lane < count && byte < 2 => {
                        (16 - 2 * count + 2 * lane + 1 - byte) as u8
                    }
                    _ => NONE,
                }
            })
        };
        let value = match format {
            0 => {
                let order = [13, 14, 15, 12];
                let lanes = std::array::from_fn(|index| match index % 4 {
                    0 => order[index / 4],
                    _ => NONE,
                });
                let channels = self.shuffle(raw, zero, lanes);
                let channels = self.cast(types::I32X4, channels);
                let one = self.every(types::I32X4, ONE);
                self.b.ins().bor(channels, one)
            }
            1 | 4 => {
                let (count, base) = if format == 1 {
                    (2, [THREE, THREE, 0, ONE])
                } else {
                    (4, [THREE; 4])
                };
                let lanes = self.shuffle(raw, zero, halves(count, true));
                let lanes = self.cast(types::I32X4, lanes);
                let lanes = self.b.ins().sshr_imm(lanes, 16);
                let base = self.four(base);
                self.b.ins().iadd(lanes, base)
            }
            2 => {
                let words = self.words(vb);
                let word = self.b.ins().extractlane(words, 3);
                let word = self.b.ins().splat(types::I32X4, word);
                // Each field to the top of its lane, and down again with its sign.
                let up = self.four([1 << 22, 1 << 12, 1 << 2, 0]);
                let fields = self.b.ins().imul(word, up);
                let fields = self.b.ins().sshr_imm(fields, 22);
                let last = self.b.ins().ushr_imm(word, 30);
                let only_last = self.four([0, 0, 0, 3]);
                let last = self.b.ins().band(last, only_last);
                let fields = self.b.ins().bor(fields, last);
                let base = self.four([THREE, THREE, THREE, ONE]);
                self.b.ins().iadd(fields, base)
            }
            3 | 5 => {
                let count = if format == 3 { 2 } else { 4 };
                let lanes = self.shuffle(raw, zero, halves(count, false));
                let lanes = self.cast(types::I32X4, lanes);
                let mask = self.every(types::I32X4, 0x7FFF);
                let magnitude = self.b.ins().band(lanes, mask);
                let sign = self.b.ins().bxor(lanes, magnitude);
                let sign = self.b.ins().ishl_imm(sign, 16);
                let bits = self.b.ins().ishl_imm(magnitude, 13);
                let bias = self.every(types::I32X4, 112 << 23);
                let bits = self.b.ins().iadd(bits, bias);
                // Denormals become zero.
                let largest = self.every(types::I32X4, 0x3FF);
                let normal = self
                    .b
                    .ins()
                    .icmp(IntCC::SignedGreaterThan, magnitude, largest);
                let bits = self.b.ins().band(bits, normal);
                let bits = self.b.ins().bor(bits, sign);
                if format == 3 {
                    let last = self.four([0, 0, 0, ONE]);
                    self.b.ins().bor(bits, last)
                } else {
                    bits
                }
            }
            _ => return false,
        };
        self.set_words(vd, value);
        true
    }

    /// A constant choice of the 32 bytes of two registers, in guest order.
    pub(super) fn rearrange(&mut self, vd: usize, va: usize, vb: usize, lanes: [u8; 16]) {
        let native = |this: &Self, register: usize| {
            let vector = &this.cache.vr[register];
            vector.words.is_some() && vector.raw.is_none()
        };
        if native(self, va) && native(self, vb) {
            let (a, b) = (self.words(va), self.words(vb));
            let (a, b) = (self.cast(BYTES, a), self.cast(BYTES, b));
            let lanes = std::array::from_fn(|index| lanes[index ^ 3] ^ 3);
            let value = self.shuffle(a, b, lanes);
            self.set_words(vd, value);
        } else {
            let (a, b) = (self.vector(va), self.vector(vb));
            let value = self.shuffle(a, b, lanes);
            self.set_vector(vd, value);
        }
    }

    fn add_saturating(&mut self, a: Value, b: Value, signed: bool) -> Value {
        if self.b.func.dfg.value_type(a) != WORDS {
            return if signed {
                self.b.ins().sadd_sat(a, b)
            } else {
                self.b.ins().uadd_sat(a, b)
            };
        }
        let sum = self.b.ins().iadd(a, b);
        if signed {
            let from_a = self.b.ins().bxor(sum, a);
            let from_b = self.b.ins().bxor(sum, b);
            let overflow = self.b.ins().band(from_a, from_b);
            self.limited(a, sum, overflow)
        } else {
            let carried = self.b.ins().icmp(IntCC::UnsignedLessThan, sum, a);
            self.b.ins().bor(sum, carried)
        }
    }

    fn subtract_saturating(&mut self, a: Value, b: Value, signed: bool) -> Value {
        if self.b.func.dfg.value_type(a) != WORDS {
            return if signed {
                self.b.ins().ssub_sat(a, b)
            } else {
                self.b.ins().usub_sat(a, b)
            };
        }
        let difference = self.b.ins().isub(a, b);
        if signed {
            let unlike = self.b.ins().bxor(a, b);
            let changed = self.b.ins().bxor(a, difference);
            let overflow = self.b.ins().band(unlike, changed);
            self.limited(a, difference, overflow)
        } else {
            let enough = self.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, a, b);
            self.b.ins().band(difference, enough)
        }
    }

    /// `value`, or in words where the top bit of `overflow` is set the limit on the side of `a`.
    fn limited(&mut self, a: Value, value: Value, overflow: Value) -> Value {
        let overflow = self.b.ins().sshr_imm(overflow, 31);
        let side = self.b.ins().sshr_imm(a, 31);
        let top = self.every(WORDS, 0x7FFF_FFFF);
        let limit = self.b.ins().bxor(side, top);
        self.b.ins().bitselect(overflow, limit, value)
    }

    fn average(&mut self, a: Value, b: Value, signed: bool) -> Value {
        let ty = self.b.func.dfg.value_type(a);
        if ty == WORDS {
            let any = self.b.ins().bor(a, b);
            let unlike = self.b.ins().bxor(a, b);
            let half = if signed {
                self.b.ins().sshr_imm(unlike, 1)
            } else {
                self.b.ins().ushr_imm(unlike, 1)
            };
            return self.b.ins().isub(any, half);
        }
        if !signed {
            return self.b.ins().avg_round(a, b);
        }
        let sign = self.every(ty, if ty == BYTES { 0x80 } else { 0x8000 });
        let (a, b) = (self.b.ins().bxor(a, sign), self.b.ins().bxor(b, sign));
        let value = self.b.ins().avg_round(a, b);
        self.b.ins().bxor(value, sign)
    }

    /// Shifts halfwords each by its own amount. The host only shifts all lanes alike, so this
    /// multiplies by powers of two.
    fn shift_halves(&mut self, a: Value, count: Value, kind: Shift) -> Value {
        if let Shift::Arithmetic = kind {
            let sign = self.b.ins().sshr_imm(a, 15);
            let positive = self.b.ins().bxor(a, sign);
            let shifted = self.shift_halves(positive, count, Shift::Right);
            return self.b.ins().bxor(shifted, sign);
        }
        let right = matches!(kind, Shift::Right);
        let power = |count: usize| match (right, count) {
            (false, _) => 1_u32 << count,
            (true, 0) => 0,
            (true, _) => 1 << (16 - count),
        };
        let mask = self.every(HALVES, 15);
        let count = self.b.ins().band(count, mask);
        let upper = self.b.ins().ishl_imm(count, 8);
        // A set top bit gives zero, so each table only fills its own bytes.
        let (skip_upper, skip_lower) = (self.every(HALVES, 0x8000), self.every(HALVES, 0x80));
        let lower = self.b.ins().bor(count, skip_upper);
        let upper = self.b.ins().bor(upper, skip_lower);
        let (lower, upper) = (self.cast(BYTES, lower), self.cast(BYTES, upper));
        let table = self.table(|count| power(count) as u8);
        let lower = self.b.ins().x86_pshufb(table, lower);
        let table = self.table(|count| (power(count) >> 8) as u8);
        let upper = self.b.ins().x86_pshufb(table, upper);
        let powers = self.b.ins().bor(lower, upper);
        let powers = self.cast(HALVES, powers);
        match kind {
            Shift::Left => self.b.ins().imul(a, powers),
            Shift::Rotate => {
                let low = self.b.ins().imul(a, powers);
                let high = self.upper_products(a, powers);
                self.b.ins().bor(low, high)
            }
            _ => {
                let shifted = self.upper_products(a, powers);
                let zero = self.every(HALVES, 0);
                let unshifted = self.b.ins().icmp(IntCC::Equal, count, zero);
                let whole = self.b.ins().band(a, unshifted);
                self.b.ins().bor(shifted, whole)
            }
        }
    }

    /// The upper halves of the products of unsigned halfwords.
    fn upper_products(&mut self, a: Value, b: Value) -> Value {
        let (low_a, low_b) = (self.b.ins().uwiden_low(a), self.b.ins().uwiden_low(b));
        let low = self.b.ins().imul(low_a, low_b);
        let low = self.b.ins().ushr_imm(low, 16);
        let (high_a, high_b) = (self.b.ins().uwiden_high(a), self.b.ins().uwiden_high(b));
        let high = self.b.ins().imul(high_a, high_b);
        let high = self.b.ins().ushr_imm(high, 16);
        self.b.ins().unarrow(low, high)
    }

    /// The same for bytes, two in a halfword.
    fn shift_bytes(&mut self, a: Value, count: Value, kind: Shift) -> Value {
        if let Shift::Arithmetic = kind {
            let zero = self.every(BYTES, 0);
            let sign = self.b.ins().icmp(IntCC::SignedLessThan, a, zero);
            let positive = self.b.ins().bxor(a, sign);
            let shifted = self.shift_bytes(positive, count, Shift::Right);
            return self.b.ins().bxor(shifted, sign);
        }
        let right = matches!(kind, Shift::Right);
        let mask = self.every(BYTES, 7);
        let count = self.b.ins().band(count, mask);
        let table = self.table(|count| {
            if right {
                0x80 >> (count & 7)
            } else {
                1 << (count & 7)
            }
        });
        let powers = self.b.ins().x86_pshufb(table, count);
        let mut value = None;
        for part in [Part::Odd, Part::Even] {
            let (a, powers) = (self.part(a, part, false), self.part(powers, part, false));
            let product = self.b.ins().imul(a, powers);
            let mask = self.every(HALVES, 0xFF);
            let result = match kind {
                Shift::Left => self.b.ins().band(product, mask),
                Shift::Rotate => {
                    let over = self.b.ins().ushr_imm(product, 8);
                    let both = self.b.ins().bor(product, over);
                    self.b.ins().band(both, mask)
                }
                _ => self.b.ins().ushr_imm(product, 7),
            };
            value = Some(match value {
                None => result,
                Some(odd) => {
                    let even = self.b.ins().ishl_imm(result, 8);
                    self.b.ins().bor(odd, even)
                }
            });
        }
        let value = value.expect("two parts");
        self.cast(BYTES, value)
    }

    /// Every second byte or halfword of a native value, extended to twice the size.
    fn part(&mut self, value: Value, part: Part, signed: bool) -> Value {
        let (wide, bits) = if self.b.func.dfg.value_type(value) == BYTES {
            (HALVES, 8)
        } else {
            (WORDS, 16)
        };
        let value = self.cast(wide, value);
        match (part, signed) {
            (Part::Even, true) => self.b.ins().sshr_imm(value, bits),
            (Part::Even, false) => self.b.ins().ushr_imm(value, bits),
            (Part::Odd, true) => {
                let value = self.b.ins().ishl_imm(value, bits);
                self.b.ins().sshr_imm(value, bits)
            }
            (Part::Odd, false) => {
                let mask = self.every(wide, (1 << bits) - 1);
                self.b.ins().band(value, mask)
            }
        }
    }

    fn multiply_parts(&mut self, a: Value, b: Value, part: Part, signed: [bool; 2]) -> Value {
        let a = self.part(a, part, signed[0]);
        let b = self.part(b, part, signed[1]);
        self.b.ins().imul(a, b)
    }

    /// Adds the lanes of a native value in pairs, as lanes of twice the size.
    fn add_pairs(&mut self, value: Value, signed: bool) -> Value {
        let even = self.part(value, Part::Even, signed);
        let odd = self.part(value, Part::Odd, signed);
        self.b.ins().iadd(even, odd)
    }

    /// vmsum*: the products within each word, added to a word.
    fn multiply_sum(&mut self, operation: u32, [a, b, c]: [Value; 3]) -> Value {
        let signed = match operation {
            36 | 38 | 39 => [false; 2],
            37 => [true, false],
            _ => [true; 2],
        };
        let ty = if operation < 38 { BYTES } else { HALVES };
        let (a, b) = (self.cast(ty, a), self.cast(ty, b));
        let mut products =
            [Part::Even, Part::Odd].map(|part| self.multiply_parts(a, b, part, signed));
        if ty == BYTES {
            products = products.map(|product| self.add_pairs(product, signed[0]));
        }
        let [even, odd] = products;
        match operation {
            39 => {
                let sum = self.add_saturating(even, odd, false);
                self.add_saturating(sum, c, false)
            }
            41 => {
                let sum = self.b.ins().iadd(even, odd);
                let limited = self.add_saturating(sum, c, true);
                // Only four times -0x8000 leaves the range already here, as this very value.
                let lowest = self.every(WORDS, 0x8000_0000);
                let left = self.b.ins().icmp(IntCC::Equal, sum, lowest);
                let wrapped = self.b.ins().iadd(sum, c);
                let negative = self.b.ins().sshr_imm(c, 31);
                let highest = self.every(WORDS, 0x7FFF_FFFF);
                let beyond = self.b.ins().bitselect(negative, wrapped, highest);
                self.b.ins().bitselect(left, beyond, limited)
            }
            _ => {
                let sum = self.b.ins().iadd(even, odd);
                self.b.ins().iadd(sum, c)
            }
        }
    }

    /// vmhaddshs, vmhraddshs: the upper bits of the products, added to halfwords.
    fn multiply_high_add(&mut self, [a, b, c]: [Value; 3], round: bool) -> Value {
        let mut halves = [a, b, c].map(|value| {
            [
                self.b.ins().swiden_low(value),
                self.b.ins().swiden_high(value),
            ]
        });
        let [a, b, c] = &mut halves;
        let sums = std::array::from_fn::<_, 2, _>(|half| {
            let mut value = self.b.ins().imul(a[half], b[half]);
            if round {
                let bias = self.every(WORDS, 0x4000);
                value = self.b.ins().iadd(value, bias);
            }
            let value = self.b.ins().sshr_imm(value, 15);
            self.b.ins().iadd(value, c[half])
        });
        self.b.ins().snarrow(sums[0], sums[1])
    }

    /// vpk*: both registers in half the space, limited to the range of the smaller lanes.
    pub(super) fn pack(
        &mut self,
        [vd, va, vb]: [usize; 3],
        ty: Type,
        signed_input: bool,
        signed_output: bool,
    ) {
        let [a, b] = [va, vb].map(|register| {
            let value = self.words(register);
            let value = self.cast(ty, value);
            if signed_input {
                return value;
            }
            let top = self.every(ty, if ty == HALVES { 0xFF } else { 0xFFFF });
            self.b.ins().umin(value, top)
        });
        let value = if signed_output {
            self.b.ins().snarrow(a, b)
        } else {
            self.b.ins().unarrow(a, b)
        };
        // Halfwords were swapped in their words, and the packed ones are in host order.
        self.set_swapped_pairs(vd, value);
    }

    /// Keeps the upper halves away: vpkuhum, vpkuwum.
    pub(super) fn pack_modulo(&mut self, [vd, va, vb]: [usize; 3], width: u8) {
        let lanes = std::array::from_fn(|index| {
            let index = index as u8;
            index / width * 2 * width + width + index % width
        });
        self.rearrange(vd, va, vb, lanes);
    }

    fn set_swapped_pairs(&mut self, vd: usize, value: Value) {
        let bytes = self.cast(BYTES, value);
        let value = self.shuffle(bytes, bytes, std::array::from_fn(|index| index as u8 ^ 1));
        self.set_vector(vd, value);
    }

    /// vslo, vsro: the whole register by whole bytes.
    pub(super) fn shift_octets(&mut self, vd: usize, va: usize, vb: usize, left: bool) {
        let (a, b) = (self.vector(va), self.vector(vb));
        let count = self.b.ins().extractlane(b, 15);
        let count = self.b.ins().ushr_imm(count, 3);
        let count = self.b.ins().band_imm(count, 15);
        let count = self.b.ins().splat(BYTES, count);
        let places = self.table(|index| index as u8);
        // Places outside the register give zero.
        let places = if left {
            self.b.ins().iadd(places, count)
        } else {
            self.b.ins().isub(places, count)
        };
        let value = self.b.ins().swizzle(a, places);
        self.set_vector(vd, value);
    }

    /// The classic instructions on small lanes; false if this is none of them.
    pub(super) fn small_lanes(&mut self, instruction: u32) -> bool {
        let field = |shift: u32| ((instruction >> shift) & 0x1F) as usize;
        let (vd, va, vb, vc) = (field(21), field(16), field(11), field(6));
        let operation = instruction & 0x3F;
        match operation {
            32 | 33 => {
                self.lanes(HALVES, vd, [va, vb, vc], |t, values| {
                    t.multiply_high_add(values, operation == 33)
                });
                return true;
            }
            34 => {
                self.lanes(HALVES, vd, [va, vb, vc], |t, [a, b, c]| {
                    let product = t.b.ins().imul(a, b);
                    t.b.ins().iadd(product, c)
                });
                return true;
            }
            36..=41 => {
                self.lanes(WORDS, vd, [va, vb, vc], |t, values| {
                    t.multiply_sum(operation, values)
                });
                return true;
            }
            _ => {}
        }
        let sized = |size: u32| [BYTES, HALVES, WORDS][(size & 3) as usize % 3];
        let compare = match instruction & 0x3FF {
            6 | 70 => Some(IntCC::Equal),
            518 | 582 => Some(IntCC::UnsignedGreaterThan),
            774 | 838 => Some(IntCC::SignedGreaterThan),
            _ => None,
        };
        // Most instructions come in three sizes, two bits below the operation.
        let extended = instruction & 0x7FF;
        let ty = sized(extended >> 6);
        if let Some(code) = compare {
            self.lanes(ty, vd, [va, vb], |t, [a, b]| {
                let mask = t.b.ins().icmp(code, a, b);
                if instruction & (1 << 10) != 0 {
                    t.record_vector(mask);
                }
                mask
            });
            return true;
        }
        let two = [va, vb];
        match extended {
            0 | 64 => self.lanes(ty, vd, two, |t, [a, b]| t.b.ins().iadd(a, b)),
            1024 | 1088 => self.lanes(ty, vd, two, |t, [a, b]| t.b.ins().isub(a, b)),
            512 | 576 | 640 | 768 | 832 | 896 => self.lanes(ty, vd, two, |t, [a, b]| {
                t.add_saturating(a, b, extended >= 768)
            }),
            1536 | 1600 | 1664 | 1792 | 1856 | 1920 => self.lanes(ty, vd, two, |t, [a, b]| {
                t.subtract_saturating(a, b, extended >= 1792)
            }),
            2 | 66 | 130 => self.lanes(ty, vd, two, |t, [a, b]| t.b.ins().umax(a, b)),
            258 | 322 | 386 => self.lanes(ty, vd, two, |t, [a, b]| t.b.ins().smax(a, b)),
            514 | 578 | 642 => self.lanes(ty, vd, two, |t, [a, b]| t.b.ins().umin(a, b)),
            770 | 834 | 898 => self.lanes(ty, vd, two, |t, [a, b]| t.b.ins().smin(a, b)),
            1026 | 1090 | 1154 | 1282 | 1346 | 1410 => {
                self.lanes(ty, vd, two, |t, [a, b]| t.average(a, b, extended >= 1282))
            }
            // vaddcuw, vsubcuw
            384 | 1408 => self.lanes(WORDS, vd, two, |t, [a, b]| {
                let carried = if extended == 384 {
                    let rest = t.b.ins().bnot(a);
                    t.b.ins().icmp(IntCC::UnsignedGreaterThan, b, rest)
                } else {
                    t.b.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, a, b)
                };
                t.b.ins().ushr_imm(carried, 31)
            }),
            4 | 68 | 260 | 324 | 516 | 580 | 772 | 836 => {
                let kind = match extended >> 8 {
                    0 => Shift::Rotate,
                    1 => Shift::Left,
                    2 => Shift::Right,
                    _ => Shift::Arithmetic,
                };
                self.lanes(ty, vd, two, |t, [a, b]| {
                    if ty == BYTES {
                        t.shift_bytes(a, b, kind)
                    } else {
                        t.shift_halves(a, b, kind)
                    }
                });
            }
            132 => self.shift_words(vd, va, vb, 3),
            8 | 72 | 264 | 328 | 520 | 584 | 776 | 840 => {
                let part = if extended < 512 {
                    Part::Odd
                } else {
                    Part::Even
                };
                let signed = [extended & 256 != 0; 2];
                self.lanes(HALVES, vd, two, |t, [a, b]| {
                    let (a, b) = (t.cast(ty, a), t.cast(ty, b));
                    t.multiply_parts(a, b, part, signed)
                });
            }
            // vsum4ubs, vsum4shs, vsum4sbs
            1544 | 1608 | 1800 => {
                let signed = extended != 1544;
                self.lanes(WORDS, vd, two, |t, [a, b]| {
                    let mut sum = t.cast(ty, a);
                    if ty == BYTES {
                        sum = t.add_pairs(sum, signed);
                    }
                    let sum = t.add_pairs(sum, signed);
                    t.add_saturating(sum, b, signed)
                });
            }
            14 => self.pack_modulo([vd, va, vb], 1),
            78 => self.pack_modulo([vd, va, vb], 2),
            142 => self.pack([vd, va, vb], HALVES, false, false),
            206 => self.pack([vd, va, vb], WORDS, false, false),
            270 => self.pack([vd, va, vb], HALVES, true, false),
            334 => self.pack([vd, va, vb], WORDS, true, false),
            398 => self.pack([vd, va, vb], HALVES, true, true),
            462 => self.pack([vd, va, vb], WORDS, true, true),
            // vupkhsb, vupklsb
            526 | 654 => {
                let b = self.vector(vb);
                let value = if extended == 526 {
                    self.b.ins().swiden_low(b)
                } else {
                    self.b.ins().swiden_high(b)
                };
                self.set_swapped_pairs(vd, value);
            }
            844 => {
                let value = ((va as i32) << 27 >> 27) as u32;
                let value = self.every(HALVES, value);
                self.set_words(vd, value);
            }
            1036 => self.shift_octets(vd, va, vb, true),
            1100 => self.shift_octets(vd, va, vb, false),
            _ => return false,
        }
        true
    }

    /// The VMX128 packs and shifts by bytes; false if this is none of them.
    pub(super) fn small_lanes_128(&mut self, instruction: u32) -> bool {
        let (vd, va, vb) = vmx128_registers(instruction);
        let registers = [vd, va, vb];
        match instruction & 0x3D0 {
            0x200 => self.pack(registers, HALVES, true, true),
            0x240 => self.pack(registers, HALVES, true, false),
            0x280 => self.pack(registers, WORDS, true, true),
            0x2C0 => self.pack(registers, WORDS, true, false),
            0x300 => self.pack_modulo(registers, 1),
            0x340 => self.pack(registers, HALVES, false, false),
            0x380 => self.pack_modulo(registers, 2),
            0x3C0 => self.pack(registers, WORDS, false, false),
            0x390 => self.shift_octets(vd, va, vb, true),
            0x3D0 => self.shift_octets(vd, va, vb, false),
            _ => return false,
        }
        true
    }
}

#[cfg(all(test, target_arch = "x86_64", target_os = "linux"))]
mod tests {
    use super::super::tests::{CODE, machine};
    use super::*;
    use crate::GuestAddress;

    /// Every instruction on interesting and on random lanes, against the interpreter.
    #[test]
    fn small_lanes_match_the_interpreter() {
        let vx = |operation: u32| 4 << 26 | 1 << 21 | 2 << 16 | 3 << 11 | operation;
        let mut cases: Vec<u32> = [
            0, 64, 1024, 1088, 512, 576, 640, 768, 832, 896, 1536, 1600, 1664, 1792, 1856, 1920, 2,
            66, 130, 258, 322, 386, 514, 578, 642, 770, 834, 898, 1026, 1090, 1154, 1282, 1346,
            1410, 384, 1408, 4, 68, 132, 260, 324, 516, 580, 772, 836, 8, 72, 264, 328, 520, 584,
            776, 840, 1544, 1608, 1800, 14, 78, 142, 206, 270, 334, 398, 462, 526, 654, 844, 1036,
            1100, 12, 76, 140, 268, 332, 396, 524, 588, 652,
        ]
        .map(vx)
        .to_vec();
        for operation in [6, 70, 518, 582, 774, 838] {
            cases.extend([vx(operation), vx(operation | 1 << 10)]);
        }
        // The fourth register: v5.
        cases.extend([32, 33, 34, 36, 37, 38, 39, 40, 41, 44].map(|it| vx(it | 5 << 6)));
        for operation in [
            0x200, 0x240, 0x280, 0x2C0, 0x300, 0x340, 0x380, 0x3C0, 0x390, 0x3D0,
        ] {
            cases.push(5 << 26 | 1 << 21 | 2 << 16 | 3 << 11 | operation);
        }
        // vupkd3d128
        cases
            .extend((0..6).map(|format| 6 << 26 | 1 << 21 | (format << 2) << 16 | 3 << 11 | 0x7F0));
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 32) as u32
        };
        let special = [
            0x8000_8000_u32,
            0x7FFF_FFFF,
            0xFFFF_FFFF,
            0x8080_7F7F,
            0,
            1,
            0x0001_00FF,
            0x7FFF_7FFF,
        ];
        // As the registers are, and as native words: vspltisw v4,0; vor each with it.
        let or = |register: u32| 4 << 26 | register << 21 | register << 16 | 4 << 11 | 1156;
        let zero = 4 << 26 | 4 << 21 | 908;
        let programs: Vec<Vec<u32>> = cases
            .iter()
            .flat_map(|case| {
                [
                    vec![*case, 0x4400_0002],
                    vec![zero, or(2), or(3), or(5), *case, 0x4400_0002],
                ]
            })
            .collect();
        for programs in programs.chunks(0x1000 / 32) {
            let (mut memory, jit, start) = machine(&[]);
            for (code, base) in programs.iter().zip((CODE..).step_by(32)) {
                for (word, address) in code.iter().zip((base..).step_by(4)) {
                    memory.write_u32_be(GuestAddress(address), *word).unwrap();
                }
                for round in 0..64 {
                    let mut cpu = start.clone();
                    cpu.state.pc = base;
                    for register in [1, 2, 3, 5] {
                        for word in cpu.state.vr[register].chunks_exact_mut(4) {
                            let value = match random() {
                                pick if round < 32 => special[pick as usize % special.len()],
                                value if round < 40 => value & 0x000F_0F0F,
                                value => value,
                            };
                            word.copy_from_slice(&value.to_be_bytes());
                        }
                    }
                    let sources = [2, 3, 5].map(|register| cpu.state.vr[register]);
                    jit.interpreted.0.store(0, Ordering::Relaxed);
                    let mut reference = cpu.clone();
                    let (done, _) = jit.execute(&mut cpu, &mut memory, 10, 0);
                    while reference.step(&mut memory).is_ok() {}
                    let place = format!("{code:08X?} of {sources:02X?}");
                    assert_eq!(done, code.len() - 1, "{place}");
                    // Only the system call was left.
                    assert_eq!(jit.interpreted.0.load(Ordering::Relaxed), 1, "{place}");
                    reference.state.vscr = cpu.state.vscr;
                    assert_eq!(cpu.state.vr[1], reference.state.vr[1], "{place}");
                    assert_eq!(cpu.state, reference.state, "{place}");
                }
            }
        }
    }
}
