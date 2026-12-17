// made in Kim.T.W. 수정일 : 2026-11-28
//! gzip(.vgz 등) 풀기 (9.0.23 `kernel/zipx.c` 의 `gz_inflate` + `third_party/tinf/tinflate.c` 의 `tinf_uncompress` 이식). 호출 쪽이 준 버퍼에 직접 풀고 힙을 안 쓴다.
//!
//! 동작은 C 와 같다: 머리(고정 10바이트 + 선택 필드: 4 = 추가, 8 = 이름, 16 = 설명, 2 = 머리 CRC)를 건너뛰고, 끝 4바이트(풀린 크기)가 버퍼보다 크면 [`GzError::Big`],
//! 그 밖의 모든 오류(머리·허프만 표·데이터·버퍼 모자람)는 [`GzError::Bad`]. **CRC-32 는 검사하지 않는다**(C 도 안 함). 풀린 길이는 끝 4바이트가 아니라 실제로 푼 길이.

/// 오류 (9.0.23 `ZIPX_BAD`·`ZIPX_BIG`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GzError {
    /// 머리가 gzip 이 아니거나 압축 자료가 깨졌거나 버퍼가 모자람 (`ZIPX_BAD` = -1)
    Bad,
    /// 끝에 적힌 풀린 크기가 버퍼보다 큼 (`ZIPX_BIG` = -3)
    Big,
}

impl GzError {
    /// 9.0.23 의 `ZIPX_*` 수
    pub fn code(self) -> i32 {
        match self {
            GzError::Bad => -1,
            GzError::Big => -3,
        }
    }
}

fn rd16(b: &[u8]) -> u32 {
    u32::from(b[0]) | (u32::from(b[1]) << 8)
}

fn rd32(b: &[u8]) -> u32 {
    rd16(b) | (rd16(&b[2..]) << 16)
}

/// gzip 파일 통째(`src`)를 `dst` 앞에 풀고 풀린 길이를 돌려준다 (`gz_inflate`)
pub fn gunzip(src: &[u8], dst: &mut [u8]) -> Result<usize, GzError> {
    let slen = src.len() as u64;
    if slen < 18 || src[0] != 0x1F || src[1] != 0x8B || src[2] != 8 {
        return Err(GzError::Bad);
    }
    let flg = src[3];
    let mut p: u64 = 10;
    if flg & 4 != 0 {
        if p + 2 > slen {
            return Err(GzError::Bad);
        }
        p += 2 + u64::from(rd16(&src[p as usize..]));
    }
    if flg & 8 != 0 {
        while p < slen && src[p as usize] != 0 {
            p += 1;
        }
        p += 1;
    }
    if flg & 16 != 0 {
        while p < slen && src[p as usize] != 0 {
            p += 1;
        }
        p += 1;
    }
    if flg & 2 != 0 {
        p += 2;
    }
    if p + 8 > slen {
        return Err(GzError::Bad);
    }
    let isize = rd32(&src[src.len() - 4..]);
    if isize as usize > dst.len() {
        return Err(GzError::Big);
    }
    let body = &src[p as usize..src.len() - 8];
    uncompress(dst, body).map_err(|_| GzError::Bad)
}

/// 순수 deflate 줄기(zip 안 파일 등, gzip 머리 없음)를 `dst` 에 풀고 풀린 길이를 돌려준다 (`tinf_uncompress`). 깨졌거나 `dst` 가 모자라면 [`GzError::Bad`]
pub fn inflate(dst: &mut [u8], src: &[u8]) -> Result<usize, GzError> {
    uncompress(dst, src).map_err(|_| GzError::Bad)
}

// ---- tinf (`tinflate.c`) ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tinf {
    Data,
    Buf,
}

struct Tree {
    counts: [u16; 16],
    symbols: [u16; 288],
    max_sym: i32,
}

impl Tree {
    const fn new() -> Self {
        Self { counts: [0; 16], symbols: [0; 288], max_sym: 0 }
    }
}

struct Data<'a> {
    src: &'a [u8],
    sp: usize,
    tag: u32,
    bitcount: i32,
    overflow: bool,
}

fn build_fixed(lt: &mut Tree, dt: &mut Tree) {
    lt.counts = [0; 16];
    lt.counts[7] = 24;
    lt.counts[8] = 152;
    lt.counts[9] = 112;
    for (i, s) in lt.symbols[..24].iter_mut().enumerate() {
        *s = 256 + i as u16;
    }
    for (i, s) in lt.symbols[24..168].iter_mut().enumerate() {
        *s = i as u16;
    }
    for (i, s) in lt.symbols[168..176].iter_mut().enumerate() {
        *s = 280 + i as u16;
    }
    for (i, s) in lt.symbols[176..288].iter_mut().enumerate() {
        *s = 144 + i as u16;
    }
    lt.max_sym = 285;
    dt.counts = [0; 16];
    dt.counts[5] = 32;
    for (i, s) in dt.symbols[..32].iter_mut().enumerate() {
        *s = i as u16;
    }
    dt.max_sym = 29;
}

fn build_tree(t: &mut Tree, lengths: &[u8]) -> Result<(), Tinf> {
    let mut offs = [0u16; 16];
    t.counts = [0; 16];
    t.max_sym = -1;
    for (i, &l) in lengths.iter().enumerate() {
        if l != 0 {
            t.max_sym = i as i32;
            t.counts[usize::from(l)] += 1;
        }
    }
    let (mut available, mut num_codes) = (1u32, 0u32);
    for i in 0..16 {
        let used = u32::from(t.counts[i]);
        if used > available {
            return Err(Tinf::Data);
        }
        available = 2 * (available - used);
        offs[i] = num_codes as u16;
        num_codes += used;
    }
    if (num_codes > 1 && available > 0) || (num_codes == 1 && t.counts[1] != 1) {
        return Err(Tinf::Data);
    }
    for (i, &l) in lengths.iter().enumerate() {
        if l != 0 {
            t.symbols[usize::from(offs[usize::from(l)])] = i as u16;
            offs[usize::from(l)] += 1;
        }
    }
    if num_codes == 1 {
        t.counts[1] = 2;
        t.symbols[1] = (t.max_sym + 1) as u16;
    }
    Ok(())
}

impl Data<'_> {
    fn refill(&mut self, num: i32) {
        while self.bitcount < num {
            if self.sp != self.src.len() {
                self.tag |= u32::from(self.src[self.sp]) << self.bitcount;
                self.sp += 1;
            } else {
                self.overflow = true;
            }
            self.bitcount += 8;
        }
    }

    fn getbits(&mut self, num: i32) -> u32 {
        self.refill(num);
        let bits = self.tag & ((1u32 << num) - 1);
        self.tag >>= num;
        self.bitcount -= num;
        bits
    }

    fn getbits_base(&mut self, num: i32, base: i32) -> i32 {
        base + if num != 0 { self.getbits(num) as i32 } else { 0 }
    }

    fn decode_symbol(&mut self, t: &Tree) -> i32 {
        let (mut base, mut offs) = (0i32, 0i32);
        let mut len = 1usize;
        loop {
            offs = 2 * offs + self.getbits(1) as i32;
            if len > 15 {
                return 0; // 검증된 표에서는 오지 않음 (C 는 assert)
            }
            if offs < i32::from(t.counts[len]) {
                break;
            }
            base += i32::from(t.counts[len]);
            offs -= i32::from(t.counts[len]);
            len += 1;
        }
        i32::from(t.symbols[((base + offs) as usize).min(287)])
    }

    fn decode_trees(&mut self, lt: &mut Tree, dt: &mut Tree) -> Result<(), Tinf> {
        const CLCIDX: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
        let mut lengths = [0u8; 288 + 32];
        let hlit = self.getbits_base(5, 257) as u32;
        let hdist = self.getbits_base(5, 1) as u32;
        let hclen = self.getbits_base(4, 4) as u32;
        if hlit > 286 || hdist > 30 {
            return Err(Tinf::Data);
        }
        for i in 0..hclen as usize {
            let clen = self.getbits(3);
            lengths[CLCIDX[i]] = clen as u8;
        }
        build_tree(lt, &lengths[..19])?;
        if lt.max_sym == -1 {
            return Err(Tinf::Data);
        }
        let mut num = 0u32;
        while num < hlit + hdist {
            let mut sym = self.decode_symbol(lt);
            if sym > lt.max_sym {
                return Err(Tinf::Data);
            }
            let length: u32;
            match sym {
                16 => {
                    if num == 0 {
                        return Err(Tinf::Data);
                    }
                    sym = i32::from(lengths[num as usize - 1]);
                    length = self.getbits_base(2, 3) as u32;
                }
                17 => {
                    sym = 0;
                    length = self.getbits_base(3, 3) as u32;
                }
                18 => {
                    sym = 0;
                    length = self.getbits_base(7, 11) as u32;
                }
                _ => length = 1,
            }
            if length > hlit + hdist - num {
                return Err(Tinf::Data);
            }
            for _ in 0..length {
                lengths[num as usize] = sym as u8;
                num += 1;
            }
        }
        if lengths[256] == 0 {
            return Err(Tinf::Data);
        }
        build_tree(lt, &lengths[..hlit as usize])?;
        build_tree(dt, &lengths[hlit as usize..(hlit + hdist) as usize])?;
        Ok(())
    }

    fn block_data(&mut self, lt: &Tree, dt: &Tree, dest: &mut [u8], dp: &mut usize) -> Result<(), Tinf> {
        const LENGTH_BITS: [u8; 30] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0, 127];
        const LENGTH_BASE: [u16; 30] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258, 0];
        const DIST_BITS: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
        const DIST_BASE: [u16; 30] = [
            1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
        ];
        loop {
            let mut sym = self.decode_symbol(lt);
            if self.overflow {
                return Err(Tinf::Data);
            }
            if sym < 256 {
                if *dp == dest.len() {
                    return Err(Tinf::Buf);
                }
                dest[*dp] = sym as u8;
                *dp += 1;
            } else {
                if sym == 256 {
                    return Ok(());
                }
                if sym > lt.max_sym || sym - 257 > 28 || dt.max_sym == -1 {
                    return Err(Tinf::Data);
                }
                sym -= 257;
                let length = self.getbits_base(i32::from(LENGTH_BITS[sym as usize]), i32::from(LENGTH_BASE[sym as usize])) as usize;
                let dist = self.decode_symbol(dt);
                if dist > dt.max_sym || dist > 29 {
                    return Err(Tinf::Data);
                }
                let offs = self.getbits_base(i32::from(DIST_BITS[dist as usize]), i32::from(DIST_BASE[dist as usize])) as usize;
                if offs > *dp {
                    return Err(Tinf::Data);
                }
                if dest.len() - *dp < length {
                    return Err(Tinf::Buf);
                }
                for i in 0..length {
                    dest[*dp + i] = dest[*dp + i - offs];
                }
                *dp += length;
            }
        }
    }

    fn uncompressed_block(&mut self, dest: &mut [u8], dp: &mut usize) -> Result<(), Tinf> {
        if self.src.len() - self.sp < 4 {
            return Err(Tinf::Data);
        }
        let length = rd16(&self.src[self.sp..]);
        let invlength = rd16(&self.src[self.sp + 2..]);
        if length != (!invlength & 0xFFFF) {
            return Err(Tinf::Data);
        }
        self.sp += 4;
        let length = length as usize;
        if self.src.len() - self.sp < length {
            return Err(Tinf::Data);
        }
        if dest.len() - *dp < length {
            return Err(Tinf::Buf);
        }
        dest[*dp..*dp + length].copy_from_slice(&self.src[self.sp..self.sp + length]);
        *dp += length;
        self.sp += length;
        self.tag = 0;
        self.bitcount = 0;
        Ok(())
    }
}

/// `tinf_uncompress`: 순수 deflate 줄기를 `dest` 에 풀고 길이를 돌려줌
fn uncompress(dest: &mut [u8], source: &[u8]) -> Result<usize, Tinf> {
    let mut d = Data { src: source, sp: 0, tag: 0, bitcount: 0, overflow: false };
    let mut dp = 0usize;
    let mut lt = Tree::new();
    let mut dt = Tree::new();
    loop {
        let bfinal = d.getbits(1);
        let btype = d.getbits(2);
        match btype {
            0 => d.uncompressed_block(dest, &mut dp)?,
            1 => {
                build_fixed(&mut lt, &mut dt);
                d.block_data(&lt, &dt, dest, &mut dp)?;
            }
            2 => {
                d.decode_trees(&mut lt, &mut dt)?;
                d.block_data(&lt, &dt, dest, &mut dp)?;
            }
            _ => return Err(Tinf::Data),
        }
        if bfinal != 0 {
            break;
        }
    }
    if d.overflow {
        return Err(Tinf::Data);
    }
    Ok(dp)
}

