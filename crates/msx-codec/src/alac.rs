// made in Kim.T.W. 수정일 : 2026-11-28
//! ALAC(Apple Lossless) 해독기 (9.0.23 `third_party/alac`(Apple, Apache-2.0) + 겉포장 `src/alacdec.cpp` 의 Rust 이식).
//! 패킷 하나 = 최대 `frame_length` 프레임, 결과는 16비트 교차 배치(L R L R…). 24·32비트 소리는 윗 16비트만 쓴다(원본 겉포장과 같음).
//! 규칙은 원본과 같은 정수 연산이며, 패킷 끝 너머를 읽는 곳은 0 으로 본다(원본은 그 자리의 아무 값을 읽음 — 올바른 스트림에서는 결과가 같다).
//! 원본이 버퍼를 넘어 쓰는 잘못된 입력(프레임 수가 `frame_length` 보다 큼, 채널 수 초과)은 오류로 돌려준다.

#![allow(clippy::needless_range_loop, clippy::precedence, clippy::too_many_arguments, clippy::manual_range_patterns, clippy::collapsible_if, clippy::if_same_then_else)] // 원본 C 의 모양을 그대로 따름

const MAX_FRAME: usize = 16384;

#[derive(Clone, Copy, Default)]
struct Config {
    frame_length: u32,
    bit_depth: u8,
    pb: u8,
    mb: u8,
    kb: u8,
    num_channels: u8,
    max_run: u16,
    sample_rate: u32,
}

/// 해독기 (큰 배열을 품으므로 `Box` 등으로 따로 잡아 쓸 것: 약 260 KB)
pub struct Alac {
    cfg: Config,
    open: bool,
    mix_u: [i32; MAX_FRAME],
    mix_v: [i32; MAX_FRAME],
    /// 예측기 결과 칸. 원본은 같은 메모리를 `u16` 배열(자리 이동 값)로도 쓴다 — 아래 `shift_*` 가 그 겹침을 따라 한다
    predictor: [i32; MAX_FRAME],
    /// 원본 겉포장의 `raw`(패킷 사이에 값이 남음): 쓰이지 않은 자리는 이전 패킷 값이 그대로 나간다
    raw: [i16; 2 * MAX_FRAME],
}

const PARAM_ERROR: i32 = -50;

/// 비트 읽기 (원본 `BitBuffer`): `byte_size` 너머는 0
#[derive(Clone)]
struct Bits<'a> {
    d: &'a [u8],
    cur: usize,
    bit_index: u32,
    end: usize,
}

impl<'a> Bits<'a> {
    fn new(d: &'a [u8]) -> Self {
        Self { d, cur: 0, bit_index: 0, end: d.len() }
    }
    fn byte(&self, i: usize) -> u32 {
        u32::from(self.d.get(i).copied().unwrap_or(0))
    }
    fn read(&mut self, n: u32) -> u32 {
        let b = (self.byte(self.cur) << 16) | (self.byte(self.cur + 1) << 8) | self.byte(self.cur + 2);
        let mut r = (b << self.bit_index) & 0x00FF_FFFF;
        self.bit_index += n;
        r >>= 24 - n.min(24);
        self.cur += (self.bit_index >> 3) as usize;
        self.bit_index &= 7;
        r
    }
    fn read_small(&mut self, n: u32) -> u32 {
        let b = ((self.byte(self.cur) << 8) | self.byte(self.cur + 1)) & 0xFFFF;
        let mut r = (b << self.bit_index) & 0xFFFF;
        self.bit_index += n;
        r >>= 16 - n;
        self.cur += (self.bit_index >> 3) as usize;
        self.bit_index &= 7;
        r & 0xFF
    }
    fn read_one(&mut self) -> u32 {
        let r = (self.byte(self.cur) >> (7 - self.bit_index)) & 1;
        self.bit_index += 1;
        self.cur += (self.bit_index >> 3) as usize;
        self.bit_index &= 7;
        r
    }
    fn advance(&mut self, n: u32) {
        if n != 0 {
            self.bit_index = self.bit_index.wrapping_add(n);
            self.cur = self.cur.wrapping_add((self.bit_index >> 3) as usize);
            self.bit_index &= 7;
        }
    }
    fn byte_align(&mut self) {
        if self.bit_index != 0 {
            self.advance(8 - self.bit_index);
        }
    }
}

// ---- 가변 길이(적응 골롬) 해독 (원본 `ag_dec.c`) ----

const QBSHIFT: u32 = 9;
const QB: u32 = 1 << QBSHIFT;
const MMULSHIFT: u32 = 2;
const MDENSHIFT: u32 = QBSHIFT - MMULSHIFT - 1;
const MOFF: u32 = 1 << (MDENSHIFT - 2);
const BITOFF: u32 = 24;
const MAX_PREFIX_16: u32 = 9;
const MAX_PREFIX_32: u32 = 9;
const MAX_DATATYPE_BITS_16: u32 = 16;
const N_MAX_MEAN_CLAMP: u32 = 0xFFFF;

fn lead(m: u32) -> u32 {
    m.leading_zeros()
}

fn read32(d: &[u8], pos: usize) -> u32 {
    let g = |i: usize| u32::from(d.get(pos + i).copied().unwrap_or(0));
    g(0) << 24 | g(1) << 16 | g(2) << 8 | g(3)
}

fn getstreambits(d: &[u8], bitoffset: u32, numbits: u32) -> u32 {
    let byteoffset = (bitoffset / 8) as usize;
    let load1 = read32(d, byteoffset);
    let mut result;
    // (비트 수가 32 를 넘는 잘못된 값에서 원본의 시프트는 x86 에서 자리 수를 5 비트로 잘라 쓴다 — 그대로 따라 함)
    if numbits.wrapping_add(bitoffset & 7) > 32 {
        result = load1 << (bitoffset & 7);
        let mut load2 = u32::from(d.get(byteoffset + 4).copied().unwrap_or(0));
        let load2shift = 8u32.wrapping_sub(numbits.wrapping_add(bitoffset & 7).wrapping_sub(32));
        load2 = load2.wrapping_shr(load2shift);
        result = result.wrapping_shr(32u32.wrapping_sub(numbits));
        result |= load2;
    } else {
        result = load1.wrapping_shr(32u32.wrapping_sub(numbits).wrapping_sub(bitoffset & 7));
    }
    if numbits != 32 {
        result &= (!(0xFFFF_FFFFu64.wrapping_shl(numbits))) as u32;
    }
    result
}

fn dyn_get(d: &[u8], bit_pos: &mut u32, m: u32, k: u32) -> u32 {
    let mut tempbits = *bit_pos;
    let mut streamlong = read32(d, (tempbits >> 3) as usize);
    streamlong <<= tempbits & 7;
    let mut pre = lead(!streamlong);
    let result;
    if pre >= MAX_PREFIX_16 {
        pre = MAX_PREFIX_16;
        tempbits += pre;
        streamlong <<= pre;
        result = streamlong >> (32 - MAX_DATATYPE_BITS_16);
        tempbits += MAX_DATATYPE_BITS_16;
    } else {
        tempbits += pre;
        tempbits += 1;
        streamlong <<= pre + 1;
        let v = streamlong.wrapping_shr(32u32.wrapping_sub(k));
        tempbits += k;
        let mut r = pre.wrapping_mul(m).wrapping_add(v).wrapping_sub(1);
        if v < 2 {
            r = r.wrapping_sub(v.wrapping_sub(1));
            tempbits -= 1;
        }
        result = r;
    }
    *bit_pos = tempbits;
    result
}

fn dyn_get_32bit(d: &[u8], bit_pos: &mut u32, m: u32, k: u32, maxbits: u32) -> u32 {
    let mut tempbits = *bit_pos;
    let mut streamlong = read32(d, (tempbits >> 3) as usize);
    streamlong <<= tempbits & 7;
    let mut result = lead(!streamlong);
    if result >= MAX_PREFIX_32 {
        result = getstreambits(d, tempbits + MAX_PREFIX_32, maxbits);
        tempbits += MAX_PREFIX_32 + maxbits;
    } else {
        tempbits += result;
        tempbits += 1;
        if k != 1 {
            streamlong <<= result + 1;
            let v = streamlong.wrapping_shr(32u32.wrapping_sub(k));
            tempbits += k;
            tempbits -= 1;
            result = result.wrapping_mul(m);
            if v >= 2 {
                result = result.wrapping_add(v - 1);
                tempbits += 1;
            }
        }
    }
    *bit_pos = tempbits;
    result
}

struct AgParams {
    mb0: u32,
    pb: u32,
    kb: u32,
    wb: u32,
}

fn set_ag_params(m: u32, p: u32, k: u32) -> AgParams {
    AgParams { mb0: m, pb: p, kb: k, wb: (1u32 << k).wrapping_sub(1) }
}

/// 가변 길이 부호를 풀어 `pc[..num_samples]` 에 (원본 `dyn_decomp`). 상태(0 또는 [`PARAM_ERROR`])
fn dyn_decomp(p: &AgParams, bits: &mut Bits<'_>, pc: &mut [i32], num_samples: u32, max_size: u32) -> i32 {
    let d = &bits.d[bits.cur.min(bits.d.len())..];
    let start_pos = bits.bit_index;
    let max_pos = (bits.end as u32).wrapping_mul(8);
    let mut bit_pos = start_pos;
    let mut mb = p.mb0;
    let mut zmode = 0u32;
    let mut c = 0u32;
    let mut out = 0usize;
    let mut status = 0;
    while c < num_samples {
        if bit_pos >= max_pos {
            status = PARAM_ERROR;
            break;
        }
        let mut m = mb >> QBSHIFT;
        // lg3a: 31 - lead(m + 3)
        let mut k = 31u32.wrapping_sub(lead(m.wrapping_add(3)));
        k = k.min(p.kb);
        m = (1u32 << k).wrapping_sub(1);
        let n = dyn_get_32bit(d, &mut bit_pos, m, k, max_size);
        let ndecode = n.wrapping_add(zmode);
        let multiplier = (ndecode & 1).wrapping_neg() | 1;
        let del = (ndecode.wrapping_add(1) >> 1).wrapping_mul(multiplier) as i32;
        if out < pc.len() {
            pc[out] = del;
        }
        out += 1;
        c += 1;
        mb = p.pb.wrapping_mul(n.wrapping_add(zmode)).wrapping_add(mb).wrapping_sub(p.pb.wrapping_mul(mb) >> QBSHIFT);
        if n > N_MAX_MEAN_CLAMP {
            mb = 0xFFFF;
        }
        zmode = 0;
        if (mb << MMULSHIFT) < QB && c < num_samples {
            zmode = 1;
            let k = lead(mb).wrapping_sub(BITOFF).wrapping_add((mb + MOFF) >> MDENSHIFT);
            let mz = (1u32.wrapping_shl(k).wrapping_sub(1)) & p.wb;
            let n = dyn_get(d, &mut bit_pos, mz, k);
            if c.wrapping_add(n) > num_samples {
                status = PARAM_ERROR;
                break;
            }
            for _ in 0..n {
                if out < pc.len() {
                    pc[out] = 0;
                }
                out += 1;
                c += 1;
            }
            if n >= 65535 {
                zmode = 0;
            }
            mb = 0;
        }
    }
    let bits_used = bit_pos - start_pos;
    bits.advance(bits_used);
    if bits.cur > bits.end {
        status = PARAM_ERROR;
    }
    status
}

// ---- 예측기 되돌리기 (원본 `dp_dec.c`) ----

fn sign_of(i: i32) -> i32 {
    i.signum()
}

/// `numactive == 31` 만 있는 제자리 차분 되돌리기
fn unpc_inplace31(buf: &mut [i32], num: usize, chanbits: u32) {
    let chanshift = 32u32.wrapping_sub(chanbits);
    if num == 0 {
        return;
    }
    let mut prev = buf[0];
    for j in 1..num {
        let del = buf[j].wrapping_add(prev);
        prev = del.wrapping_shl(chanshift).wrapping_shr(chanshift);
        buf[j] = prev;
    }
}

/// 예측 필터를 되돌린다 (원본 `unpc_block`, `pc1 != out` 인 쓰임)
fn unpc_block(pc1: &[i32], out: &mut [i32], num: usize, coefs: &mut [i16], numactive: usize, chanbits: u32, denshift: u32) {
    let chanshift = 32u32.wrapping_sub(chanbits);
    let denhalf = 1i32.wrapping_shl(denshift.wrapping_sub(1));
    if num == 0 {
        return;
    }
    out[0] = pc1[0];
    if numactive == 0 {
        if num > 1 {
            out[1..num].copy_from_slice(&pc1[1..num]);
        }
        return;
    }
    if numactive == 31 {
        let mut prev = out[0];
        for j in 1..num {
            let del = pc1[j].wrapping_add(prev);
            prev = del.wrapping_shl(chanshift).wrapping_shr(chanshift);
            out[j] = prev;
        }
        return;
    }
    for j in 1..=numactive.min(num - 1) {
        let del = pc1[j].wrapping_add(out[j - 1]);
        out[j] = del.wrapping_shl(chanshift).wrapping_shr(chanshift);
    }
    let lim = numactive + 1;
    for j in lim..num {
        let top = out[j - lim];
        let mut sum1 = 0i32;
        for k in 0..numactive {
            sum1 = sum1.wrapping_add(i32::from(coefs[k]).wrapping_mul(out[j - 1 - k].wrapping_sub(top)));
        }
        let mut del = pc1[j];
        let mut del0 = del;
        let sg = sign_of(del);
        del = del.wrapping_add(top.wrapping_add(sum1.wrapping_add(denhalf).wrapping_shr(denshift)));
        out[j] = del.wrapping_shl(chanshift).wrapping_shr(chanshift);
        if sg > 0 {
            for k in (0..numactive).rev() {
                let dd = top.wrapping_sub(out[j - 1 - k]);
                let sgn = sign_of(dd);
                coefs[k] = coefs[k].wrapping_sub(sgn as i16);
                del0 = del0.wrapping_sub(((numactive - k) as i32).wrapping_mul(sgn.wrapping_mul(dd).wrapping_shr(denshift)));
                if del0 <= 0 {
                    break;
                }
            }
        } else if sg < 0 {
            for k in (0..numactive).rev() {
                let dd = top.wrapping_sub(out[j - 1 - k]);
                let sgn = sign_of(dd);
                coefs[k] = coefs[k].wrapping_add(sgn as i16);
                del0 = del0.wrapping_sub(((numactive - k) as i32).wrapping_mul((sgn.wrapping_neg()).wrapping_mul(dd).wrapping_shr(denshift)));
                if del0 >= 0 {
                    break;
                }
            }
        }
    }
}

impl Alac {
    pub const fn new() -> Self {
        Self { cfg: Config { frame_length: 0, bit_depth: 0, pb: 0, mb: 0, kb: 0, num_channels: 0, max_run: 0, sample_rate: 0 }, open: false, mix_u: [0; MAX_FRAME], mix_v: [0; MAX_FRAME], predictor: [0; MAX_FRAME], raw: [0; 2 * MAX_FRAME] }
    }

    /// 마법 쿠키(24 바이트 빅엔디안 `ALACSpecificConfig`)로 연다. 돌려줌 = (프레임 길이, 샘플율, 채널 수, 비트 수), 지원 안 하면 `None` (원본 `alacdec_open`)
    pub fn open(&mut self, cookie: &[u8]) -> Option<(u32, u32, u32, u32)> {
        self.open = false;
        if cookie.len() < 24 {
            return None;
        }
        let c = &cookie[..24];
        if &c[4..8] == b"frma" || &c[4..8] == b"alac" {
            return None;
        }
        let be32 = |i: usize| u32::from(c[i]) << 24 | u32::from(c[i + 1]) << 16 | u32::from(c[i + 2]) << 8 | u32::from(c[i + 3]);
        let cfg = Config { frame_length: be32(0), bit_depth: c[5], pb: c[6], mb: c[7], kb: c[8], num_channels: c[9], max_run: u16::from(c[10]) << 8 | u16::from(c[11]), sample_rate: be32(20) };
        if c[4] != 0 {
            return None; // compatibleVersion > 0
        }
        let (fl, nch, nbits) = (cfg.frame_length, cfg.num_channels, cfg.bit_depth);
        if !(64..=16384).contains(&fl) || !(1..=2).contains(&nch) || (nbits != 16 && nbits != 24 && nbits != 32) || !(8000..=192_000).contains(&cfg.sample_rate) {
            return None;
        }
        self.cfg = cfg;
        self.raw.fill(0);
        self.open = true;
        Some((fl, cfg.sample_rate, u32::from(nch), u32::from(nbits)))
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    fn shift_read(&self, idx: usize) -> u32 {
        let w = self.predictor[idx / 2] as u32;
        if idx & 1 == 0 { w & 0xFFFF } else { w >> 16 }
    }

    fn shift_write(&mut self, idx: usize, v: u32) {
        let w = self.predictor[idx / 2] as u32;
        let nw = if idx & 1 == 0 { (w & 0xFFFF_0000) | (v & 0xFFFF) } else { (w & 0x0000_FFFF) | ((v & 0xFFFF) << 16) };
        self.predictor[idx / 2] = nw as i32;
    }

    /// 패킷 하나를 해독해 `out` 에 16비트 교차 배치로 쓴다 (`out.len()` ≥ 프레임 길이 × 채널 수). 돌려줌 = 프레임 수, 실패 −1 (원본 `alacdec_decode`)
    pub fn decode(&mut self, packet: &[u8], out: &mut [i16]) -> i32 {
        if !self.open || packet.is_empty() {
            return -1;
        }
        let frame_len = self.cfg.frame_length;
        let nch = u32::from(self.cfg.num_channels);
        if out.len() < (frame_len * nch) as usize {
            return -1;
        }
        let mut got = 0u32;
        if self.decode_inner(packet, frame_len, nch, &mut got) != 0 || got == 0 || got > frame_len {
            return -1;
        }
        let n = (got * nch) as usize;
        out[..n].copy_from_slice(&self.raw[..n]);
        got as i32
    }

    #[allow(unused_assignments)]
    fn decode_inner(&mut self, packet: &[u8], mut num_samples: u32, num_channels: u32, out_num: &mut u32) -> i32 {
        let frame_len = self.cfg.frame_length;
        let depth = u32::from(self.cfg.bit_depth);
        let mut bits = Bits::new(packet);
        let mut channel_index = 0u32;
        let mut status = 0i32;
        *out_num = num_samples;
        let mut coefs_u = [0i16; 32];
        let mut coefs_v = [0i16; 32];
        let nch = num_channels as usize;
        'outer: while status == 0 {
            if bits.cur >= bits.end {
                return PARAM_ERROR;
            }
            let pb = u32::from(self.cfg.pb);
            let tag = bits.read_small(3);
            match tag {
                0 | 3 | 1 => {
                    let cpe = tag == 1;
                    if cpe && channel_index + 2 > num_channels {
                        break 'outer;
                    }
                    if !cpe && channel_index >= num_channels {
                        return PARAM_ERROR;
                    }
                    let _inst = bits.read_small(4);
                    let unused = bits.read(12);
                    if unused != 0 {
                        return PARAM_ERROR;
                    }
                    let header = bits.read(4);
                    let partial = header >> 3;
                    let mut bytes_shifted = (header >> 1) & 3;
                    if bytes_shifted == 3 {
                        return PARAM_ERROR;
                    }
                    let escape = header & 1;
                    let mut chan_bits = depth - bytes_shifted * 8 + u32::from(cpe);
                    if partial != 0 {
                        num_samples = bits.read(16) << 16;
                        num_samples |= bits.read(16);
                    }
                    if num_samples > frame_len {
                        return PARAM_ERROR;
                    }
                    let ns = num_samples as usize;
                    let (mut mix_bits, mut mix_res) = (0u32, 0i32);
                    let mut shift_bits = bits.clone();
                    if escape == 0 {
                        mix_bits = bits.read(8);
                        mix_res = i32::from(bits.read(8) as u8 as i8);
                        let h = bits.read(8);
                        let (mode_u, den_u) = (h >> 4, h & 0xF);
                        let h = bits.read(8);
                        let (pbf_u, num_u) = (h >> 5, (h & 0x1F) as usize);
                        for c in coefs_u.iter_mut().take(num_u) {
                            *c = bits.read(16) as u16 as i16;
                        }
                        let (mut mode_v, mut den_v, mut pbf_v, mut num_v) = (0, 0, 0, 0usize);
                        if cpe {
                            let h = bits.read(8);
                            mode_v = h >> 4;
                            den_v = h & 0xF;
                            let h = bits.read(8);
                            pbf_v = h >> 5;
                            num_v = (h & 0x1F) as usize;
                            for c in coefs_v.iter_mut().take(num_v) {
                                *c = bits.read(16) as u16 as i16;
                            }
                        }
                        if bytes_shifted != 0 {
                            shift_bits = bits.clone();
                            bits.advance((bytes_shifted * 8).wrapping_mul(if cpe { 2 } else { 1 }).wrapping_mul(num_samples));
                        }
                        let ag = set_ag_params(u32::from(self.cfg.mb), (pb * pbf_u) / 4, u32::from(self.cfg.kb));
                        status = dyn_decomp(&ag, &mut bits, &mut self.predictor, num_samples, chan_bits);
                        if status != 0 {
                            return status;
                        }
                        if mode_u == 0 {
                            unpc_block(&self.predictor, &mut self.mix_u, ns, &mut coefs_u, num_u, chan_bits, den_u);
                        } else {
                            unpc_inplace31(&mut self.predictor, ns, chan_bits);
                            unpc_block(&self.predictor, &mut self.mix_u, ns, &mut coefs_u, num_u, chan_bits, den_u);
                        }
                        if cpe {
                            let ag = set_ag_params(u32::from(self.cfg.mb), (pb * pbf_v) / 4, u32::from(self.cfg.kb));
                            status = dyn_decomp(&ag, &mut bits, &mut self.predictor, num_samples, chan_bits);
                            if status != 0 {
                                return status;
                            }
                            if mode_v == 0 {
                                unpc_block(&self.predictor, &mut self.mix_v, ns, &mut coefs_v, num_v, chan_bits, den_v);
                            } else {
                                unpc_inplace31(&mut self.predictor, ns, chan_bits);
                                unpc_block(&self.predictor, &mut self.mix_v, ns, &mut coefs_v, num_v, chan_bits, den_v);
                            }
                        }
                    } else {
                        if cpe {
                            chan_bits = depth;
                        }
                        let shift = 32u32.wrapping_sub(chan_bits);
                        let rd = |b: &mut Bits<'_>| -> i32 {
                            if chan_bits <= 16 {
                                let v = b.read(chan_bits) as i32;
                                v.wrapping_shl(shift).wrapping_shr(shift)
                            } else {
                                let v = b.read(16) as i32;
                                let hi = v.wrapping_shl(16).wrapping_shr(shift);
                                hi | b.read(chan_bits - 16) as i32
                            }
                        };
                        for i in 0..ns {
                            self.mix_u[i] = rd(&mut bits);
                            if cpe {
                                self.mix_v[i] = rd(&mut bits);
                            }
                        }
                        mix_bits = 0;
                        mix_res = 0;
                        bytes_shifted = 0;
                    }
                    if bytes_shifted != 0 {
                        let shift = bytes_shifted * 8;
                        if cpe {
                            let mut i = 0;
                            while i < ns * 2 {
                                let a = shift_bits.read(shift);
                                self.shift_write(i, a);
                                let b = shift_bits.read(shift);
                                self.shift_write(i + 1, b);
                                i += 2;
                            }
                        } else {
                            for i in 0..ns {
                                let a = shift_bits.read(shift);
                                self.shift_write(i, a);
                            }
                        }
                    }
                    let ci = channel_index as usize;
                    // 16 비트로 줄여 쓰기: 16 = 그대로, 24 = (값 >> 8), 32 = (값 >> 16)
                    let to16 = |v: i32| -> i16 {
                        match depth {
                            16 => v as i16,
                            24 => (v >> 8) as i16,
                            _ => (v >> 16) as i16,
                        }
                    };
                    let sh = bytes_shifted * 8;
                    if !cpe {
                        for i in 0..ns {
                            let mut v = self.mix_u[i];
                            if depth != 16 && bytes_shifted != 0 {
                                v = v.wrapping_shl(sh) | self.shift_read(i) as i32;
                            }
                            self.raw[i * nch + ci] = to16(v);
                        }
                        channel_index += 1;
                    } else {
                        for j in 0..ns {
                            let (u, v) = (self.mix_u[j], self.mix_v[j]);
                            let (mut l, mut r);
                            if mix_res != 0 {
                                l = u.wrapping_add(v).wrapping_sub(mix_res.wrapping_mul(v).wrapping_shr(mix_bits));
                                r = l.wrapping_sub(v);
                            } else {
                                l = u;
                                r = v;
                            }
                            match depth {
                                16 => {}
                                24 => {
                                    if bytes_shifted != 0 {
                                        l = l.wrapping_shl(sh) | self.shift_read(2 * j) as i32;
                                        r = r.wrapping_shl(sh) | self.shift_read(2 * j + 1) as i32;
                                    }
                                }
                                _ => {
                                    // 원본 unmix32: 행렬 섞기를 쓸 때는 자리 이동 칸을 (바이트 이동이 없어도) 그대로 합친다
                                    if mix_res != 0 || bytes_shifted != 0 {
                                        l = l.wrapping_shl(sh) | self.shift_read(2 * j) as i32;
                                        r = r.wrapping_shl(sh) | self.shift_read(2 * j + 1) as i32;
                                    }
                                }
                            }
                            self.raw[j * nch + ci] = to16(l);
                            self.raw[j * nch + ci + 1] = to16(r);
                        }
                        channel_index += 2;
                    }
                    *out_num = num_samples;
                }
                2 | 5 => {
                    status = PARAM_ERROR;
                }
                4 => {
                    // DSE
                    let _tag = bits.read_small(4);
                    let align = bits.read_one();
                    let mut count = bits.read_small(8);
                    if count == 255 {
                        count += bits.read_small(8);
                    }
                    if align != 0 {
                        bits.byte_align();
                    }
                    bits.advance(count * 8);
                    if bits.cur > bits.end {
                        status = PARAM_ERROR;
                    }
                }
                6 => {
                    // FIL
                    let mut count = bits.read_small(4) as i32;
                    if count == 15 {
                        count += bits.read_small(8) as i32 - 1;
                    }
                    bits.advance((count as u32).wrapping_mul(8));
                    if bits.cur > bits.end {
                        status = PARAM_ERROR;
                    }
                }
                _ => {
                    // END
                    bits.byte_align();
                    return status;
                }
            }
            if channel_index >= num_channels {
                break;
            }
        }
        // 못 채운 채널은 0
        while channel_index < num_channels {
            let ci = channel_index as usize;
            for i in 0..num_samples as usize {
                self.raw[i * nch + ci] = 0;
            }
            channel_index += 1;
        }
        let _ = (self.cfg.max_run, self.mix_u.len());
        status
    }
}

impl Default for Alac {
    fn default() -> Self {
        Self::new()
    }
}

