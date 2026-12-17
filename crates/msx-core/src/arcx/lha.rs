// made in Kim.T.W. 수정일 : 2026-11-28
//! LHA 묶음의 옛 방식 해독기들 (-pm1-·-pm2-·-lh1-·-lzs-·-lz5-) — 9.0.23 `third_party/lhasa` (Simon Howard 의 lhasa) 를 그대로 옮김.
//! -lh4-~-lh7- 은 여기가 아니라 [`super`] 의 ARJ 엔진(`aj_decode`)으로 푼다 (C 와 같음).
//!
//! 원본 저작권 알림 (ISC):
//!
//! Copyright (c) 2011, 2012, Simon Howard
//!
//! Permission to use, copy, modify, and/or distribute this software
//! for any purpose with or without fee is hereby granted, provided
//! that the above copyright notice and this permission notice appear
//! in all copies.
//!
//! THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL
//! WARRANTIES WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED
//! WARRANTIES OF MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE
//! AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT, INDIRECT, OR
//! CONSEQUENTIAL DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM
//! LOSS OF USE, DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT,
//! NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF OR IN
//! CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.
//!
//! C 에서 정의되지 않은 동작(배열 밖 읽기 등)이 될 자리는 패닉 없이 0·실패로 막았다 — 바른 자료에서는 결과가 같다.

/// 해독기 작업 자리 (C 의 `pm_state` 32 KiB + 내보내기 버퍼 4 KiB 에 해당, 스택이 아니라 [`super::Work`] 안)
pub(super) struct Bufs<'w> {
    /// 기록 고리 (pm1 16 KiB 가 가장 큼)
    pub ring: &'w mut [u8],
    /// `read` 한 번이 내놓는 자리 (C `buf[4096]`)
    pub buf: &'w mut [u8],
    /// lh1 나무 칸: 칸마다 [잎, 자식, 부모, 빈도, 무리] 5 개
    pub nodes: &'w mut [u32],
    pub leaf_nodes: &'w mut [u32],
    pub groups: &'w mut [u32],
    pub leader: &'w mut [u32],
    pub off_lookup: &'w mut [u8],
    pub off_len: &'w mut [u8],
}

pub(super) const RING: usize = 16384;
pub(super) const BUF: usize = 4096;
pub(super) const LH1_NODES: usize = 314 * 2 - 1;
pub(super) const LH1_CODES: usize = 314;

/// 방식
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum M {
    Pm1,
    Pm2,
    Lh1,
    Lzs,
    Lz5,
}

fn g(s: &[u32], i: usize) -> u32 {
    s.get(i).copied().unwrap_or(0)
}
fn sv(s: &mut [u32], i: usize, v: u32) {
    if let Some(x) = s.get_mut(i) {
        *x = v;
    }
}
fn gb(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}
fn sb(s: &mut [u8], i: usize, v: u8) {
    if let Some(x) = s.get_mut(i) {
        *x = v;
    }
}

/// 입력 (C 의 `pm_cb`): 남은 만큼 준다
struct Src<'a> {
    d: &'a [u8],
    pos: usize,
}

impl Src<'_> {
    fn read(&mut self, buf: &mut [u8]) -> usize {
        let k = buf.len().min(self.d.len() - self.pos.min(self.d.len()));
        buf[..k].copy_from_slice(&self.d[self.pos..self.pos + k]);
        self.pos += k;
        k
    }
}

/// `bit_stream_reader.c`. `zero` = pm1 의 `read_callback_wrapper` (끝을 넘으면 0 으로 채워 줌)
struct Bits<'a> {
    src: Src<'a>,
    buf: u32,
    bits: u32,
    zero: bool,
}

impl<'a> Bits<'a> {
    fn new(d: &'a [u8], zero: bool) -> Self {
        Self { src: Src { d, pos: 0 }, buf: 0, bits: 0, zero }
    }

    fn peek(&mut self, n: u32) -> i32 {
        if n == 0 {
            return 0;
        }
        if n > 32 {
            return -1;
        }
        while self.bits < n {
            let fill = ((32 - self.bits) / 8) as usize;
            let mut b = [0u8; 4];
            let mut k = self.src.read(&mut b[..fill]);
            if k == 0 && self.zero {
                k = fill; // 끝: 0 으로 채움 (fill 이 0 이면 그대로 실패)
            }
            if k == 0 {
                return -1;
            }
            for &x in &b[..k] {
                self.buf |= u32::from(x) << (24 - self.bits);
                self.bits += 8;
            }
        }
        (self.buf >> (32 - n)) as i32
    }

    fn read(&mut self, n: u32) -> i32 {
        let r = self.peek(n);
        if r >= 0 {
            self.buf = self.buf.checked_shl(n).unwrap_or(0);
            self.bits -= n;
        }
        r
    }

    fn bit(&mut self) -> i32 {
        self.read(1)
    }
}

/// `pma_common.c` VariableLengthTable: (offset, bits)
fn var_len(b: &mut Bits<'_>, t: &[(u32, u32)], h: usize) -> i32 {
    let Some(&(off, bits)) = t.get(h) else { return -1 };
    let v = b.read(bits);
    if v < 0 {
        return -1;
    }
    off as i32 + v
}

/// `pma_common.c` HistoryLinkedList
struct Hist {
    prev: [u8; 256],
    next: [u8; 256],
    head: u8,
}

impl Hist {
    fn new() -> Self {
        let mut h = Hist { prev: [0; 256], next: [0; 256], head: 0x20 };
        for i in 0..256usize {
            h.prev[i] = (i as u8).wrapping_add(1);
            h.next[i] = (i as u8).wrapping_sub(1);
        }
        h.prev[0x7f] = 0x00;
        h.next[0x00] = 0x7f;
        h.prev[0x1f] = 0xa0;
        h.next[0xa0] = 0x1f;
        h.prev[0xdf] = 0x80;
        h.next[0x80] = 0xdf;
        h.prev[0x9f] = 0xe0;
        h.next[0xe0] = 0x9f;
        h.prev[0xff] = 0x20;
        h.next[0x20] = 0xff;
        h
    }

    fn find(&self, count: u8) -> u8 {
        let mut code = self.head;
        if count < 128 {
            for _ in 0..count {
                code = self.prev[usize::from(code)];
            }
        } else {
            for _ in 0..(256 - u32::from(count)) {
                code = self.next[usize::from(code)];
            }
        }
        code
    }

    fn update(&mut self, b: u8) {
        if self.head == b {
            return;
        }
        let (bi, np, nn) = (usize::from(b), self.prev[usize::from(b)], self.next[usize::from(b)]);
        self.prev[usize::from(nn)] = np;
        self.next[usize::from(np)] = nn;
        let oh = usize::from(self.head);
        self.prev[bi] = self.head;
        self.next[bi] = self.next[oh];
        let on = usize::from(self.next[oh]);
        self.prev[on] = b;
        self.next[oh] = b;
        self.head = b;
    }
}

pub(super) trait Dec {
    /// 한 번 풀기: 내놓은 바이트 수 (0 = 끝·오류)
    fn read(&mut self, buf: &mut [u8]) -> usize;
}

// ---------------------------------------------------------------- -lzs-
struct Lzs<'a> {
    b: Bits<'a>,
    ring: &'a mut [u8],
    pos: u32,
}

impl Dec for Lzs<'_> {
    fn read(&mut self, buf: &mut [u8]) -> usize {
        const RB: u32 = 2048;
        let mut n = 0usize;
        let mut out = |s: &mut Self, v: u8| {
            sb(buf, n, v);
            n += 1;
            sb(s.ring, s.pos as usize, v);
            s.pos = (s.pos + 1) % RB;
        };
        let bit = self.b.bit();
        if bit < 0 {
            return 0;
        }
        if bit != 0 {
            let v = self.b.read(8);
            if v < 0 {
                return 0;
            }
            out(self, v as u8);
        } else {
            let pos = self.b.read(11);
            let len = self.b.read(4);
            if pos < 0 || len < 0 {
                return 0;
            }
            for i in 0..(len as u32 + 2) {
                let v = gb(self.ring, ((pos as u32 + i) % RB) as usize);
                out(self, v);
            }
        }
        n
    }
}

// ---------------------------------------------------------------- -lz5-
struct Lz5<'a> {
    src: Src<'a>,
    ring: &'a mut [u8],
    pos: u32,
}

impl Dec for Lz5<'_> {
    fn read(&mut self, buf: &mut [u8]) -> usize {
        const RB: u32 = 4096;
        let mut n = 0usize;
        let mut bm = [0u8; 1];
        if self.src.read(&mut bm) == 0 {
            return 0;
        }
        for bit in 0..8 {
            if bm[0] & (1 << bit) != 0 {
                let mut b = [0u8; 1];
                if self.src.read(&mut b) == 0 {
                    break;
                }
                sb(buf, n, b[0]);
                n += 1;
                sb(self.ring, self.pos as usize, b[0]);
                self.pos = (self.pos + 1) % RB;
            } else {
                let mut cmd = [0u8; 2]; // C 는 1 바이트만 남았을 때 cmd[1] 이 초기화 안 된 값 — 여기서는 0
                if self.src.read(&mut cmd) == 0 {
                    break;
                }
                let start = ((u32::from(cmd[1]) & 0xf0) << 4) | u32::from(cmd[0]);
                let len = (u32::from(cmd[1]) & 0x0f) + 3;
                for i in 0..len {
                    let v = gb(self.ring, ((start + i) % RB) as usize);
                    sb(buf, n, v);
                    n += 1;
                    sb(self.ring, self.pos as usize, v);
                    self.pos = (self.pos + 1) % RB;
                }
            }
        }
        n
    }
}

fn lz5_fill(ring: &mut [u8]) {
    let mut p = 0usize;
    let mut put = |v: u8| {
        sb(ring, p, v);
        p += 1;
    };
    for i in 0..256u32 {
        for _ in 0..13 {
            put(i as u8);
        }
    }
    for i in 0..256u32 {
        put(i as u8);
    }
    for i in 0..256u32 {
        put((255 - i) as u8);
    }
    for _ in 0..128 {
        put(0);
    }
    for _ in 0..110 {
        put(b' ');
    }
    for _ in 0..18 {
        put(0);
    }
}

// ---------------------------------------------------------------- -lh1-
const N_LEAF: usize = 0;
const N_CHILD: usize = 1;
const N_PARENT: usize = 2;
const N_FREQ: usize = 3;
const N_GROUP: usize = 4;

struct Lh1<'a> {
    b: Bits<'a>,
    ring: &'a mut [u8],
    rpos: u32,
    nd: &'a mut [u32],
    leaf_nodes: &'a mut [u32],
    groups: &'a mut [u32],
    ngroups: u32,
    leader: &'a mut [u32],
    olook: &'a mut [u8],
    olen: &'a mut [u8],
}

impl Lh1<'_> {
    fn n(&self, i: usize, f: usize) -> u32 {
        g(self.nd, i * 5 + f)
    }
    fn sn(&mut self, i: usize, f: usize, v: u32) {
        let v = match f {
            N_LEAF => v & 1,
            N_CHILD => v & 0x7FFF,
            _ => v & 0xFFFF,
        };
        sv(self.nd, i * 5 + f, v);
    }
    fn copy_node(&mut self, dst: isize, src: isize) {
        if dst < 0 || src < 0 {
            return;
        }
        for f in 0..5 {
            let v = self.n(src as usize, f);
            self.sn(dst as usize, f, v);
        }
    }

    fn alloc_group(&mut self) -> u32 {
        let r = g(self.groups, self.ngroups as usize) & 0xFFFF;
        self.ngroups += 1;
        r
    }
    fn free_group(&mut self, gr: u32) {
        self.ngroups = self.ngroups.wrapping_sub(1);
        sv(self.groups, self.ngroups as usize, gr);
    }
    fn init_groups(&mut self) {
        for i in 0..LH1_NODES {
            sv(self.groups, i, i as u32);
        }
        self.ngroups = 0;
    }

    fn init_tree(&mut self) {
        let mut ni = LH1_NODES as isize - 1;
        let lg = self.alloc_group();
        for i in 0..LH1_CODES as u32 {
            let k = ni as usize;
            self.sn(k, N_LEAF, 1);
            self.sn(k, N_CHILD, i);
            self.sn(k, N_FREQ, 1);
            self.sn(k, N_GROUP, lg);
            sv(self.leader, lg as usize, k as u32);
            sv(self.leaf_nodes, i as usize, k as u32);
            ni -= 1;
        }
        let mut child = LH1_NODES - 1;
        while ni >= 0 {
            let k = ni as usize;
            self.sn(k, N_LEAF, 0);
            self.sn(k, N_CHILD, child as u32);
            self.sn(child, N_PARENT, k as u32);
            self.sn(child - 1, N_PARENT, k as u32);
            let f = (self.n(child, N_FREQ) + self.n(child - 1, N_FREQ)) & 0xFFFF;
            self.sn(k, N_FREQ, f);
            if f == self.n(k + 1, N_FREQ) {
                let gr = self.n(k + 1, N_GROUP);
                self.sn(k, N_GROUP, gr);
            } else {
                let gr = self.alloc_group();
                self.sn(k, N_GROUP, gr);
            }
            let gr = self.n(k, N_GROUP);
            sv(self.leader, gr as usize, k as u32);
            ni -= 1;
            child = child.wrapping_sub(2);
        }
    }

    fn init_offset_table(&mut self) {
        const FDIST: [u32; 6] = [1, 3, 8, 12, 24, 16];
        let (mut code, mut offset) = (0u8, 0u8);
        for (i, &fd) in FDIST.iter().enumerate() {
            let len = i as u32 + 3;
            let iterbit = (1u32 << (8 - len)) as u8;
            for _ in 0..fd {
                let mask = u32::from(iterbit.wrapping_sub(1));
                let mut k = 0u32;
                while k & !mask == 0 {
                    sb(self.olook, usize::from(code) | k as usize, offset);
                    k += 1;
                }
                sb(self.olen, usize::from(offset), len as u8);
                code = code.wrapping_add(iterbit);
                offset = offset.wrapping_add(1);
            }
        }
    }

    fn make_group_leader(&mut self, ni: u32) -> u32 {
        let gr = self.n(ni as usize, N_GROUP);
        let li = g(self.leader, gr as usize);
        if li == ni {
            return ni;
        }
        let (n, l) = (ni as usize, li as usize);
        let tl = self.n(l, N_LEAF);
        let nl = self.n(n, N_LEAF);
        self.sn(l, N_LEAF, nl);
        self.sn(n, N_LEAF, tl);
        let tc = self.n(l, N_CHILD);
        let nc = self.n(n, N_CHILD);
        self.sn(l, N_CHILD, nc);
        self.sn(n, N_CHILD, tc);
        for (x, xi) in [(n, ni), (l, li)] {
            let c = self.n(x, N_CHILD) as usize;
            if self.n(x, N_LEAF) != 0 {
                sv(self.leaf_nodes, c, xi);
            } else {
                self.sn(c, N_PARENT, xi);
                self.sn(c.wrapping_sub(1), N_PARENT, xi);
            }
        }
        li
    }

    fn increment_node_freq(&mut self, ni: u32) {
        let n = ni as usize;
        let o = n.wrapping_sub(1);
        let f = (self.n(n, N_FREQ) + 1) & 0xFFFF;
        self.sn(n, N_FREQ, f);
        if n < LH1_NODES - 1 && self.n(n, N_GROUP) == self.n(n + 1, N_GROUP) {
            let gr = self.n(n, N_GROUP) as usize;
            let v = (g(self.leader, gr) + 1) & 0xFFFF;
            sv(self.leader, gr, v);
            if f == self.n(o, N_FREQ) {
                let og = self.n(o, N_GROUP);
                self.sn(n, N_GROUP, og);
            } else {
                let ng = self.alloc_group();
                self.sn(n, N_GROUP, ng);
                sv(self.leader, ng as usize, ni);
            }
        } else if f == self.n(o, N_FREQ) {
            let gr = self.n(n, N_GROUP);
            self.free_group(gr);
            let og = self.n(o, N_GROUP);
            self.sn(n, N_GROUP, og);
        }
    }

    fn reconstruct_tree(&mut self) {
        let mut lf = 0usize;
        for i in 0..LH1_NODES {
            if self.n(i, N_LEAF) != 0 {
                let c = self.n(i, N_CHILD);
                let f = ((self.n(i, N_FREQ) + 1) & 0xFFFF) / 2;
                self.sn(lf, N_LEAF, 1);
                self.sn(lf, N_CHILD, c);
                self.sn(lf, N_FREQ, f);
                lf += 1;
            }
        }
        let mut lf = LH1_CODES as isize - 1;
        let mut child = LH1_NODES as isize - 1;
        let mut i = LH1_NODES as isize - 1;
        while i >= 0 {
            while child - i < 2 {
                if lf < 0 {
                    return; // C 는 배열 밖 — 바른 나무에서는 안 옴
                }
                self.copy_node(i, lf);
                let c = self.n(lf as usize, N_CHILD) as usize;
                sv(self.leaf_nodes, c, i as u32);
                i -= 1;
                lf -= 1;
            }
            let freq = self.n(child as usize, N_FREQ) + self.n(child as usize - 1, N_FREQ);
            while lf >= 0 && freq >= self.n(lf as usize, N_FREQ) {
                if i < 0 {
                    return;
                }
                self.copy_node(i, lf);
                let c = self.n(lf as usize, N_CHILD) as usize;
                sv(self.leaf_nodes, c, i as u32);
                i -= 1;
                lf -= 1;
            }
            if i < 0 {
                return;
            }
            let k = i as usize;
            self.sn(k, N_LEAF, 0);
            self.sn(k, N_FREQ, freq);
            self.sn(k, N_CHILD, child as u32);
            self.sn(child as usize, N_PARENT, k as u32);
            self.sn(child as usize - 1, N_PARENT, k as u32);
            i -= 1;
            child -= 2;
        }
        self.init_groups();
        let gr = self.alloc_group();
        self.sn(0, N_GROUP, gr);
        sv(self.leader, gr as usize, 0);
        for i in 1..LH1_NODES {
            if self.n(i, N_FREQ) == self.n(i - 1, N_FREQ) {
                let pg = self.n(i - 1, N_GROUP);
                self.sn(i, N_GROUP, pg);
            } else {
                let gr = self.alloc_group();
                self.sn(i, N_GROUP, gr);
                sv(self.leader, gr as usize, i as u32);
            }
        }
    }

    fn increment_for_code(&mut self, code: u32) {
        if self.n(0, N_FREQ) >= 32 * 1024 {
            self.reconstruct_tree();
        }
        let f = (self.n(0, N_FREQ) + 1) & 0xFFFF;
        self.sn(0, N_FREQ, f);
        let mut ni = g(self.leaf_nodes, code as usize);
        let mut guard = 0;
        while ni != 0 && guard < 4 * LH1_NODES {
            ni = self.make_group_leader(ni);
            self.increment_node_freq(ni);
            ni = self.n(ni as usize, N_PARENT);
            guard += 1;
        }
    }

    fn read_code(&mut self) -> Option<u32> {
        let mut ni = 0usize;
        let mut guard = 0;
        while self.n(ni, N_LEAF) == 0 {
            let bit = self.b.bit();
            if bit < 0 || guard > LH1_NODES {
                return None;
            }
            ni = (self.n(ni, N_CHILD).wrapping_sub(bit as u32)) as usize;
            guard += 1;
        }
        let r = self.n(ni, N_CHILD);
        self.increment_for_code(r);
        Some(r)
    }

    fn read_offset(&mut self) -> Option<u32> {
        let fut = self.b.peek(8);
        if fut < 0 {
            return None;
        }
        let off = gb(self.olook, fut as usize);
        let l = u32::from(gb(self.olen, usize::from(off)));
        self.b.read(l);
        let o2 = self.b.read(6);
        if o2 < 0 {
            return None;
        }
        Some((u32::from(off) << 6) | o2 as u32)
    }
}

impl Dec for Lh1<'_> {
    fn read(&mut self, buf: &mut [u8]) -> usize {
        const RB: u32 = 4096;
        let mut n = 0usize;
        let Some(code) = self.read_code() else { return 0 };
        if code < 0x100 {
            sb(buf, n, code as u8);
            n += 1;
            sb(self.ring, self.rpos as usize, code as u8);
            self.rpos = (self.rpos + 1) % RB;
        } else {
            let Some(offset) = self.read_offset() else { return 0 };
            let count = code - 0x100 + 3;
            let start = self.rpos.wrapping_sub(offset).wrapping_add(RB - 1);
            for i in 0..count {
                let v = gb(self.ring, (start.wrapping_add(i) % RB) as usize);
                sb(buf, n, v);
                n += 1;
                sb(self.ring, self.rpos as usize, v);
                self.rpos = (self.rpos + 1) % RB;
            }
        }
        n
    }
}

// ---------------------------------------------------------------- -pm1-
const PM1_COPY: [(u32, u32); 15] = [
    (0, 6),
    (64, 8),
    (0, 6),
    (64, 9),
    (576, 11),
    (2624, 13),
    (64, 8),
    (576, 8),
    (576, 9),
    (576, 10),
    (2624, 8),
    (2624, 9),
    (2624, 10),
    (2624, 11),
    (2624, 12),
];
const PM1_BYTE: [(u32, u32); 6] = [(0, 4), (16, 4), (32, 5), (64, 6), (128, 6), (192, 6)];
#[rustfmt::skip]
const PM1_TREES: [[u8; 5]; 32] = [
    [0x12, 0x2d, 0xef, 0x1c, 0xab], [0x12, 0x23, 0xde, 0xab, 0xcf], [0x12, 0x2c, 0xd2, 0xab, 0xef], [0x12, 0xa2, 0xd2, 0xbc, 0xef],
    [0x12, 0xa2, 0xc2, 0xbd, 0xef], [0x12, 0xa2, 0xcd, 0xb1, 0xef], [0x12, 0xab, 0x12, 0xcd, 0xef], [0x12, 0xab, 0x1d, 0xc1, 0xef],
    [0x12, 0xab, 0xc1, 0xd1, 0xef], [0xa1, 0x12, 0x2c, 0xde, 0xbf], [0xa1, 0x1d, 0x1c, 0xb1, 0xef], [0xa1, 0x12, 0x2d, 0xef, 0xbc],
    [0xa1, 0x12, 0xb2, 0xde, 0xcf], [0xa1, 0x12, 0xbc, 0xd1, 0xef], [0xa1, 0x1c, 0xb1, 0xd1, 0xef], [0xa1, 0xb1, 0x12, 0xcd, 0xef],
    [0xa1, 0xb1, 0xc1, 0xd1, 0xef], [0x12, 0x1c, 0xde, 0xab, 0], [0x12, 0xa2, 0xcd, 0xbe, 0], [0x12, 0xab, 0xc1, 0xde, 0],
    [0xa1, 0x1d, 0x1c, 0xbe, 0], [0xa1, 0x12, 0xbc, 0xde, 0], [0xa1, 0x1c, 0xb1, 0xde, 0], [0xa1, 0xb1, 0xc1, 0xde, 0],
    [0x1d, 0x1c, 0xab, 0, 0], [0x1c, 0xa1, 0xbd, 0, 0], [0x12, 0xab, 0xcd, 0, 0], [0xa1, 0x1c, 0xbd, 0, 0],
    [0xa1, 0xb1, 0xcd, 0, 0], [0xa1, 0xbc, 0, 0, 0], [0xab, 0, 0, 0, 0], [0x00, 0, 0, 0, 0],
];

struct Pm1<'a> {
    b: Bits<'a>,
    opos: u32,
    tree: Option<usize>,
    ring: &'a mut [u8],
    rpos: u32,
    hist: Hist,
}

impl Pm1<'_> {
    const RB: u32 = 16384;

    fn outputted(&mut self, v: u8) {
        sb(self.ring, self.rpos as usize, v);
        self.rpos = (self.rpos + 1) % Self::RB;
        self.hist.update(v);
        self.opos = self.opos.wrapping_add(1);
    }

    fn copy_count(&mut self) -> i32 {
        let x = self.b.read(2);
        if x < 0 {
            return -1;
        } else if x < 3 {
            return x + 3;
        }
        let x = self.b.read(3);
        if x < 0 {
            return -1;
        } else if x < 5 {
            return x + 6;
        } else if x == 5 {
            let x = self.b.read(2);
            return if x < 0 { -1 } else { x + 11 };
        } else if x == 6 {
            let x = self.b.read(3);
            return if x < 0 { -1 } else { x + 15 };
        }
        let x = self.b.read(6);
        if x < 0 {
            -1
        } else if x < 62 {
            x + 23
        } else if x == 62 {
            let x = self.b.read(5);
            if x < 0 { -1 } else { x + 85 }
        } else {
            let x = self.b.read(7);
            if x < 0 { -1 } else { x + 117 }
        }
    }

    fn bit_after(&mut self, th: u32, def: i32) -> i32 {
        if self.opos >= th { self.b.bit() } else { def }
    }

    fn copy_type_range(&mut self) -> i32 {
        let x = self.b.bit();
        if x < 0 {
            -1
        } else if x == 0 {
            let x = self.bit_after(576, 0);
            if x < 0 {
                -1
            } else if x != 0 {
                4
            } else {
                self.bit_after(64, 0)
            }
        } else {
            let x = self.bit_after(64, 1);
            if x < 0 {
                return -1;
            } else if x == 0 {
                return 3;
            }
            let x = self.bit_after(2624, 1);
            if x < 0 {
                -1
            } else if x != 0 {
                2
            } else {
                5
            }
        }
    }

    fn copy_command(&mut self, buf: &mut [u8]) -> usize {
        let mut ri = self.copy_type_range();
        if ri < 0 {
            return 0;
        }
        let count = if ri < 2 {
            2
        } else {
            let c = self.copy_count();
            if c < 0 {
                return 0;
            }
            c
        };
        let p = self.opos;
        if ri == 3 {
            if p < 320 {
                ri = 6;
            }
        } else if ri == 4 {
            if p < 832 {
                ri = 7;
            } else if p < 1088 {
                ri = 8;
            } else if p < 1600 {
                ri = 9;
            }
        } else if ri == 5 {
            if p < 2880 {
                ri = 10;
            } else if p < 3136 {
                ri = 11;
            } else if p < 3648 {
                ri = 12;
            } else if p < 4672 {
                ri = 13;
            } else if p < 6720 {
                ri = 14;
            }
        }
        let hd = var_len(&mut self.b, &PM1_COPY, ri as usize);
        if hd < 0 || hd as u32 >= self.opos {
            return 0;
        }
        let mut ci = (self.rpos + Self::RB - hd as u32 - 1) % Self::RB;
        for i in 0..count as usize {
            let v = gb(self.ring, ci as usize);
            sb(buf, i, v);
            self.outputted(v);
            ci = (ci + 1) % Self::RB;
        }
        count as usize
    }

    fn byte_decode_index(&mut self) -> i32 {
        let row = self.tree.unwrap_or(31);
        let flat = |i: usize| PM1_TREES.get(i / 5).map_or(0, |r| r[i % 5]);
        let mut ptr = row * 5;
        if flat(ptr) == 0 {
            return 0;
        }
        for _ in 0..64 {
            let bit = self.b.bit();
            let child = if bit < 0 {
                return -1;
            } else if bit == 0 {
                (flat(ptr) >> 4) & 0x0f
            } else {
                flat(ptr) & 0x0f
            };
            if child >= 10 {
                return i32::from(child) - 10;
            }
            ptr += usize::from(child);
            if ptr >= 160 {
                return -1;
            }
        }
        -1 // C 는 0 칸에서 끝없이 돎 — 여기서는 실패
    }

    fn read_byte(&mut self) -> i32 {
        let idx = self.byte_decode_index();
        if idx < 0 {
            return -1;
        }
        let c = var_len(&mut self.b, &PM1_BYTE, idx as usize);
        if c < 0 {
            return -1;
        }
        i32::from(self.hist.find(c as u8))
    }

    fn block_count(&mut self) -> usize {
        let x = self.b.read(2);
        if x < 0 {
            return 0;
        } else if x < 3 {
            return x as usize + 1;
        }
        let x = self.b.read(3);
        if x < 0 {
            return 0;
        } else if x < 7 {
            return x as usize + 4;
        }
        let x = self.b.read(4);
        if x < 0 {
            0
        } else if x < 14 {
            x as usize + 11
        } else if x == 14 {
            let x = self.b.read(6);
            if x < 0 { 0 } else { x as usize + 25 }
        } else {
            let x = self.b.read(7);
            if x < 0 { 0 } else { x as usize + 89 }
        }
    }

    fn byte_block(&mut self, buf: &mut [u8]) -> usize {
        let bl = self.block_count();
        if bl == 0 {
            return 0;
        }
        for i in 0..bl {
            let v = self.read_byte();
            if v < 0 {
                return 0;
            }
            sb(buf, i, v as u8);
            self.outputted(v as u8);
        }
        if bl == 216 {
            return bl;
        }
        let r2 = match buf.get_mut(bl..) {
            Some(rest) => self.copy_command(rest),
            None => 0,
        };
        if r2 == 0 {
            return 0;
        }
        bl + r2
    }
}

impl Dec for Pm1<'_> {
    fn read(&mut self, buf: &mut [u8]) -> usize {
        if self.tree.is_none() {
            let idx = self.b.read(5);
            if idx < 0 {
                return 0;
            }
            self.tree = Some(idx as usize);
        }
        if self.b.bit() == 0 { self.copy_command(buf) } else { self.byte_block(buf) }
    }
}

// ---------------------------------------------------------------- -pm2-
const LEAF: u8 = 0x80;
const PM2_HIST: [(u32, u32); 8] = [(0, 3), (8, 3), (16, 4), (32, 5), (64, 5), (96, 5), (128, 6), (192, 6)];
const PM2_COPY: [(u32, u32); 6] = [(17, 3), (25, 3), (33, 5), (65, 6), (129, 7), (256, 0)];

fn tree_single(t: &mut [u8], code: u8) {
    t[0] = code | LEAF;
}

fn build_tree(tree: &mut [u8], lens: &[u8]) {
    let tl = tree.len() as u32;
    let (mut next, mut alloc) = (0u32, 1u32);
    let mut code_len = 0u32;
    loop {
        // expand_queue
        let new_nodes = (alloc - next) * 2;
        if alloc + new_nodes <= tl {
            let end = alloc;
            while next < end {
                sb(tree, next as usize, alloc as u8);
                alloc += 2;
                next += 1;
            }
        }
        code_len += 1;
        // add_codes_with_length
        let mut rem = false;
        for (i, &l) in lens.iter().enumerate() {
            if u32::from(l) == code_len {
                let node = if next >= alloc {
                    0
                } else {
                    next += 1;
                    next - 1
                };
                sb(tree, node as usize, (i as u8) | LEAF);
            } else if u32::from(l) > code_len {
                rem = true;
            }
        }
        if !rem {
            break;
        }
    }
}

fn read_tree(b: &mut Bits<'_>, tree: &[u8]) -> i32 {
    let mut code = tree[0];
    let mut guard = 0;
    while code & LEAF == 0 {
        let bit = b.bit();
        if bit < 0 || guard > 64 {
            return -1;
        }
        code = gb(tree, usize::from(code) + bit as usize); // 밖이면 0 (C 는 배열 밖 — 바른 나무에서는 안 옴)
        guard += 1;
    }
    i32::from(code & !LEAF)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pm2St {
    Unbuilt,
    B1,
    B2,
    B3,
    Cont,
}

struct Pm2<'a> {
    b: Bits<'a>,
    st: Pm2St,
    remain: usize,
    ring: &'a mut [u8],
    rpos: u32,
    hist: Hist,
    code_tree: [u8; 65],
    need_off: bool,
    off_tree: [u8; 17],
}

impl Pm2<'_> {
    const RB: u32 = 8192;

    fn read_code_tree(&mut self) -> bool {
        let num = self.b.read(5);
        let minl = self.b.read(3);
        if minl < 0 || num < 0 {
            return false;
        }
        if num > 29 {
            return false;
        }
        self.need_off = num >= 10 && !(num == 29 && minl == 0);
        if minl == 0 {
            tree_single(&mut self.code_tree, (num - 1) as u8);
            return true;
        }
        let lb = self.b.read(3);
        if lb < 0 {
            return false;
        }
        let mut lens = [0u8; 31];
        for l in lens.iter_mut().take(num as usize) {
            let v = self.b.read(lb as u32);
            if v < 0 {
                return false;
            }
            *l = if v == 0 { 0 } else { (minl + v - 1) as u8 };
        }
        build_tree(&mut self.code_tree, &lens[..num as usize]);
        true
    }

    fn read_off_tree(&mut self, nofs: usize) -> bool {
        if !self.need_off {
            return true;
        }
        let mut lens = [0u8; 8];
        let (mut nc, mut single) = (0, 0usize);
        for (off, l) in lens.iter_mut().enumerate().take(nofs) {
            let v = self.b.read(3);
            if v < 0 {
                return false;
            }
            *l = v as u8;
            if v != 0 {
                single = off;
                nc += 1;
            }
        }
        if nc == 1 {
            tree_single(&mut self.off_tree, single as u8);
            return true;
        }
        build_tree(&mut self.off_tree, &lens[..nofs]);
        true
    }

    fn rebuild(&mut self) {
        match self.st {
            Pm2St::Unbuilt => {
                self.read_code_tree();
                self.read_off_tree(5);
                self.st = Pm2St::B1;
                self.remain = 1024;
            }
            Pm2St::B1 => {
                self.read_off_tree(6);
                self.st = Pm2St::B2;
                self.remain = 1024;
            }
            Pm2St::B2 => {
                self.read_off_tree(7);
                self.st = Pm2St::B3;
                self.remain = 2048;
            }
            Pm2St::B3 => {
                if self.b.bit() == 1 {
                    self.read_code_tree();
                }
                self.read_off_tree(8);
                self.st = Pm2St::Cont;
                self.remain = 4096;
            }
            Pm2St::Cont => {
                if self.b.bit() == 1 {
                    self.read_code_tree();
                    self.read_off_tree(8);
                }
                self.remain = 4096;
            }
        }
    }

    fn out(&mut self, buf: &mut [u8], n: &mut usize, v: u8) {
        sb(self.ring, self.rpos as usize, v);
        self.rpos = (self.rpos + 1) % Self::RB;
        sb(buf, *n, v);
        *n += 1;
        self.hist.update(v);
        self.remain = self.remain.wrapping_sub(1);
        if self.remain == 0 {
            self.rebuild();
        }
    }

    fn get_count(&mut self, code: u32) -> i32 {
        if code < 15 {
            code as i32 + 2
        } else if (code - 15) as usize >= PM2_COPY.len() {
            -1
        } else {
            var_len(&mut self.b, &PM2_COPY, (code - 15) as usize)
        }
    }

    fn get_offset(&mut self, code: u32) -> i32 {
        let mut result = 0i32;
        let bits = if code == 0 {
            6
        } else if code < 20 {
            let v = read_tree(&mut self.b, &self.off_tree);
            if v < 0 {
                return -1;
            } else if v == 0 {
                6
            } else {
                let bits = v as u32 + 5;
                result = 1i32.checked_shl(bits).unwrap_or(0);
                bits
            }
        } else {
            return 0;
        };
        let v = self.b.read(bits);
        if v < 0 {
            return -1;
        }
        result.wrapping_add(v)
    }
}

impl Dec for Pm2<'_> {
    fn read(&mut self, buf: &mut [u8]) -> usize {
        if self.st == Pm2St::Unbuilt {
            self.b.bit();
            self.rebuild();
        }
        let mut n = 0usize;
        let code = read_tree(&mut self.b, &self.code_tree);
        if code < 0 {
            return 0;
        }
        let code = code as u32;
        if code < 8 {
            let off = var_len(&mut self.b, &PM2_HIST, code as usize);
            if off < 0 {
                return n;
            }
            let v = self.hist.find(off as u8);
            self.out(buf, &mut n, v);
        } else {
            let code = code - 8;
            let tc = self.get_count(code);
            let off = self.get_offset(code);
            if tc < 0 || off < 0 || tc > 256 {
                return n;
            }
            let start = (self.rpos + Self::RB - 1).wrapping_sub(off as u32);
            for i in 0..tc as u32 {
                let v = gb(self.ring, (start.wrapping_add(i) % Self::RB) as usize);
                self.out(buf, &mut n, v);
            }
        }
        n
    }
}

/// C `pm_decode` 의 lhasa 쪽: `inp` 를 풀어 `out` 앞 `usize` 바이트를 채운다
pub(super) fn decode(m: M, inp: &[u8], usize: u32, out: &mut [u8], bu: &mut Bufs<'_>) -> bool {
    let Bufs { ring, buf, nodes, leaf_nodes, groups, leader, off_lookup, off_len } = bu;
    let buf = &mut buf[..BUF];
    let mut dec_lzs;
    let mut dec_lz5;
    let mut dec_lh1;
    let mut dec_pm1;
    let mut dec_pm2;
    let d: &mut dyn Dec = match m {
        M::Lzs => {
            ring[..2048].fill(b' ');
            dec_lzs = Lzs { b: Bits::new(inp, false), ring: &mut ring[..2048], pos: 2048 - 17 };
            &mut dec_lzs
        }
        M::Lz5 => {
            lz5_fill(&mut ring[..4096]);
            dec_lz5 = Lz5 { src: Src { d: inp, pos: 0 }, ring: &mut ring[..4096], pos: 4096 - 18 };
            &mut dec_lz5
        }
        M::Lh1 => {
            nodes.fill(0);
            leaf_nodes.fill(0);
            groups.fill(0);
            leader.fill(0);
            off_lookup.fill(0);
            off_len.fill(0);
            ring[..4096].fill(b' ');
            dec_lh1 = Lh1 { b: Bits::new(inp, false), ring: &mut ring[..4096], rpos: 0, nd: nodes, leaf_nodes, groups, ngroups: 0, leader, olook: off_lookup, olen: off_len };
            dec_lh1.init_groups();
            dec_lh1.init_tree();
            dec_lh1.init_offset_table();
            &mut dec_lh1
        }
        M::Pm1 => {
            ring[..16384].fill(0);
            dec_pm1 = Pm1 { b: Bits::new(inp, true), opos: 0, tree: None, ring: &mut ring[..16384], rpos: 0, hist: Hist::new() };
            &mut dec_pm1
        }
        M::Pm2 => {
            ring[..8192].fill(b' ');
            dec_pm2 = Pm2 { b: Bits::new(inp, false), st: Pm2St::Unbuilt, remain: 0, ring: &mut ring[..8192], rpos: 0, hist: Hist::new(), code_tree: [LEAF; 65], need_off: false, off_tree: [LEAF; 17] };
            &mut dec_pm2
        }
    };
    let max = out.len() as u64;
    let mut n = 0u32;
    while n < usize {
        let k = d.read(buf);
        if k == 0 {
            return false;
        }
        let k = (k as u32).min(usize - n);
        if u64::from(n) + u64::from(k) > max {
            return false;
        }
        out[n as usize..(n + k) as usize].copy_from_slice(&buf[..k as usize]);
        n += k;
    }
    true
}
