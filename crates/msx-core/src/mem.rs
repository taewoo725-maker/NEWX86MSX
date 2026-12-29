// made in Kim.T.W. 수정일 : 2026-12-07
//! 메모리 칸·슬롯 (단계 2a). 정답지: 9.0.23 `msx.c` 의 `update_page`·`update_all_pages`·`fast_refresh`,
//! `mem_read`/`mem_write` 의 FFFFh(확장 슬롯 레지스터) 처리.
//!
//! - 기계 메모리 전부(RAM·롬·카트리지·FFh 칸·버림 칸·스택 그림자 칸)는 **하나의 영역**(`&mut [u8]`, 부팅 때 한 번 잡음 — RT2)에
//!   8 KiB 블록으로 놓이고, 칸(8 KiB × 8)은 블록 **번호**를 가리킨다. 포인터가 없어 `unsafe` 가 없고,
//!   상태 불러오기 뒤 포인터를 다시 만들 필요도 없다(9.0.23 `msx_state_fixup` 의 포인터 고치기 불필요).
//! - 슬롯 표 = [기본 4][확장 4][칸 8] 의 (읽기 블록, 쓰기 블록). 빈 곳은 읽기 [`FF_BLOCK`], 쓰기 [`DISCARD_BLOCK`].
//! - 칸에 특수 장치(매퍼 레지스터·SCC·FDC …)가 있으면 그 칸은 빠른 길에서 빠진다 — 사슬 자체는 기계가 가진다.
//! - 스택 그림자: 슬롯 바꿈으로 스택(SP)이 있는 칸이 롬이 되면, 그 칸을 롬 내용의 사본으로 바꾸고 SP 둘레 256 B 만
//!   원래 RAM 내용으로 덮어 스택을 살린다. 다시 바뀔 때 그 둘레를 RAM 으로 되돌린다(9.0.23 4.0.34, 한글 롬 CALSLT 등).

/// 블록 크기 (8 KiB)
pub const BLOCK: usize = 8192;
/// 없는 곳 읽기 = 0xFF 블록
pub const FF_BLOCK: u16 = 0;
/// 쓰기 금지 = 버림 블록
pub const DISCARD_BLOCK: u16 = 1;
/// 스택 그림자 블록
pub const SHADOW_BLOCK: u16 = 2;
/// 기계가 쓸 수 있는 첫 블록 번호
pub const FIRST_FREE_BLOCK: u16 = 3;

/// 칸 하나의 특수 장치 상태 (기계가 슬롯이 바뀔 때 알려 줌 — 9.0.23 `md_build` 결과)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Claims {
    /// 읽기 사슬이 있음 (`rd_sp`)
    pub rd: bool,
    /// 쓰기 사슬이 있음 (`mwr_n > 0`)
    pub wr: bool,
    /// 쓰기 사슬에 Lode Runner 가 아닌 장치가 있음 (`md_wr_owned` — 스택 그림자 판단용)
    pub wr_owned: bool,
}

/// 메모리 지도.
#[derive(Debug)]
pub struct MemoryMap<'a> {
    arena: &'a mut [u8],
    /// 슬롯 표: [기본][확장][칸] → (읽기 블록, 쓰기 블록)
    pub slot_rd: [[[u16; 8]; 4]; 4],
    pub slot_wr: [[[u16; 8]; 4]; 4],
    /// 기본 슬롯 레지스터 (A8h)
    pub primary: u8,
    /// 확장 슬롯 레지스터 (기본 슬롯마다, FFFFh)
    pub subslot: [u8; 4],
    /// 기본 슬롯이 확장되어 있는가 (기종 설정)
    pub subslotted: [bool; 4],
    /// 지금 칸의 읽기·쓰기 블록
    rd: [u16; 8],
    wr: [u16; 8],
    /// 칸의 특수 장치 상태
    claims: [Claims; 8],
    /// 빠른 길 (특수 장치가 없는 칸)
    fast_rd: [bool; 8],
    fast_wr: [bool; 8],
    /// 디스크 롬 숨기기(가상 디스크) 중이면 읽기 빠른 길을 끔 — 9.0.23 `vhd_hide_fdc`
    pub hide_fdc: bool,
    // 스택 그림자: 걸린 칸+1 (0 = 없음), 원래 RAM 블록, 범위
    sh_blk: u8,
    sh_orig: u16,
    sh_lo: u16,
    sh_hi: u16,
    /// 상태 저장에 담을 블록 수 (0 = 영역 전부). 저장 직전에 [`MemoryMap::set_save_blocks`] 로 — 기계 상태가 아님
    save_blocks: usize,
}

/// 상태 저장의 영역 기록: 쓴 블록까지만 적고, 불러올 때는 파일 길이가 영역 안이면 받고 남는 곳(지금 쓰던 곳까지)은 0 으로
struct ArenaLeaf<'m> {
    arena: &'m mut [u8],
    used: usize,
}

impl crate::state::Leaf for ArenaLeaf<'_> {
    fn kind(&self) -> u8 {
        1
    }
    fn count(&self) -> usize {
        self.used
    }
    fn fits(&self, n: usize) -> bool {
        n <= self.arena.len() && n.is_multiple_of(BLOCK)
    }
    fn elem(&self) -> usize {
        1
    }
    fn put(&self, out: &mut [u8]) {
        out.copy_from_slice(&self.arena[..self.used]);
    }
    fn get(&mut self, src: &[u8]) {
        self.arena[..src.len()].copy_from_slice(src);
        if src.len() < self.used {
            self.arena[src.len()..self.used].fill(0);
        }
    }
}

impl<'a> MemoryMap<'a> {
    /// 상태 저장에 담을 블록 수를 정한다 (실행 중 카트리지용 여유는 빈 곳이라 담지 않음)
    pub fn set_save_blocks(&mut self, blocks: usize) {
        self.save_blocks = blocks;
    }

    /// `arena`는 적어도 [`FIRST_FREE_BLOCK`]개 블록 이상이어야 한다. FFh·버림 블록을 채운다.
    pub fn new(arena: &'a mut [u8]) -> Self {
        assert!(arena.len() >= usize::from(FIRST_FREE_BLOCK) * BLOCK && arena.len().is_multiple_of(BLOCK));
        arena[..BLOCK].fill(0xFF);
        arena[BLOCK..2 * BLOCK].fill(0);
        Self {
            arena,
            slot_rd: [[[FF_BLOCK; 8]; 4]; 4],
            slot_wr: [[[DISCARD_BLOCK; 8]; 4]; 4],
            primary: 0,
            subslot: [0; 4],
            subslotted: [false; 4],
            rd: [FF_BLOCK; 8],
            wr: [DISCARD_BLOCK; 8],
            claims: [Claims::default(); 8],
            fast_rd: [true; 8],
            fast_wr: [true; 8],
            hide_fdc: false,
            sh_blk: 0,
            sh_orig: 0,
            sh_lo: 0,
            sh_hi: 0,
            save_blocks: 0,
        }
    }

    /// 영역의 블록 수
    pub fn blocks(&self) -> usize {
        self.arena.len() / BLOCK
    }

    /// 블록 내용 (설정·상태 저장·시험용)
    pub fn block(&self, b: u16) -> &[u8] {
        let s = usize::from(b) * BLOCK;
        &self.arena[s..s + BLOCK]
    }
    pub fn block_mut(&mut self, b: u16) -> &mut [u8] {
        let s = usize::from(b) * BLOCK;
        &mut self.arena[s..s + BLOCK]
    }

    /// 칸 `page`(0~3)의 (기본, 확장) 슬롯
    pub fn slot_of_page(&self, page: usize) -> (usize, usize) {
        let ps = usize::from(self.primary >> (page * 2) & 3);
        let ss = if self.subslotted[ps] { usize::from(self.subslot[ps] >> (page * 2) & 3) } else { 0 };
        (ps, ss)
    }

    // ---------------------------------------------------- 빠른 길
    /// 빠른 길로 읽을 수 있으면 값 (특수 장치·FFFFh·디스크 숨기기가 아닐 때). 9.0.23 `mem_read` 첫 줄과 같은 조건.
    #[inline(always)]
    pub fn read_fast(&self, a: u16) -> Option<u8> {
        let b = usize::from(a >> 13);
        if self.fast_rd[b] && a != 0xFFFF {
            Some(self.arena[usize::from(self.rd[b]) * BLOCK + usize::from(a & 0x1FFF)])
        } else {
            None
        }
    }
    /// 칸 표로 읽기 (느린 길의 마지막 단계)
    #[inline(always)]
    pub fn read_table(&self, a: u16) -> u8 {
        self.arena[usize::from(self.rd[usize::from(a >> 13)]) * BLOCK + usize::from(a & 0x1FFF)]
    }
    /// 이 칸에 읽기 사슬이 있는가
    #[inline(always)]
    pub fn rd_special(&self, a: u16) -> bool {
        self.claims[usize::from(a >> 13)].rd
    }
    /// 이 칸에 쓰기 사슬이 있는가
    #[inline(always)]
    pub fn wr_special(&self, a: u16) -> bool {
        self.claims[usize::from(a >> 13)].wr
    }
    /// 칸 표로 쓰기 (사슬이 받지 않았을 때)
    #[inline(always)]
    pub fn write_table(&mut self, a: u16, v: u8) {
        let i = usize::from(self.wr[usize::from(a >> 13)]) * BLOCK + usize::from(a & 0x1FFF);
        self.arena[i] = v;
    }
    /// 빠른 길로 쓸 수 있으면 쓰고 true (특수 장치·FFFFh 가 아닐 때)
    #[inline(always)]
    pub fn write_fast(&mut self, a: u16, v: u8) -> bool {
        let b = usize::from(a >> 13);
        if self.fast_wr[b] && a != 0xFFFF {
            self.write_table(a, v);
            true
        } else {
            false
        }
    }

    /// FFFFh 읽기: 그 기본 슬롯이 확장되어 있으면 확장 슬롯 레지스터의 반전 (`None` = 확장 아님 → 칸 표)
    pub fn read_ffff_subslot(&self) -> Option<u8> {
        let ps = usize::from(self.primary >> 6);
        self.subslotted[ps].then(|| !self.subslot[ps])
    }
    /// FFFFh 쓰기: 확장되어 있으면 레지스터에 쓰고 true (그다음 `update_all_pages` 필요)
    pub fn write_ffff_subslot(&mut self, v: u8) -> bool {
        let ps = usize::from(self.primary >> 6);
        if self.subslotted[ps] {
            self.subslot[ps] = v;
            true
        } else {
            false
        }
    }

    /// 이어진 블록 `first..first+n` 을 한 조각으로 (읽기만)
    pub fn region(&self, first: u16, n: usize) -> &[u8] {
        let s = usize::from(first) * BLOCK;
        &self.arena[s..s + n * BLOCK]
    }

    /// 이어진 블록 `first..first+n` 을 한 조각으로 (카트리지 롬 버퍼 — 플래시·RAM 쓰기)
    pub fn region_mut(&mut self, first: u16, n: usize) -> &mut [u8] {
        let s = usize::from(first) * BLOCK;
        &mut self.arena[s..s + n * BLOCK]
    }

    /// 블록 사이 복사 (블록 `src` 의 `so` 부터 `len` 바이트 → 블록 `dst` 의 `doff`)
    pub fn copy_bytes(&mut self, src: u16, so: usize, dst: u16, doff: usize, len: usize) {
        let s = usize::from(src) * BLOCK + so;
        let d = usize::from(dst) * BLOCK + doff;
        self.arena.copy_within(s..s + len, d);
    }

    // ---------------------------------------------------- 칸 갱신
    fn copy_range(&mut self, from: u16, to: u16, lo: u16, hi: u16) {
        let (lo, hi) = (usize::from(lo), usize::from(hi));
        let src = usize::from(from) * BLOCK;
        let dst = usize::from(to) * BLOCK;
        self.arena.copy_within(src + lo..src + hi, dst + lo);
    }

    /// 칸 하나(16 KiB, page 0~3)를 슬롯 표대로 다시 가리킨다. `claims(칸, 기본, 확장)`는 기계가 특수 장치 사슬을 다시 만들고 상태를 돌려준다.
    /// 9.0.23 `update_page`: 스택 그림자가 걸린 칸을 따로 바꾸면 먼저 되돌린다.
    pub fn update_page(&mut self, page: usize, claims: &mut impl FnMut(usize, usize, usize) -> Claims) {
        if self.sh_blk != 0 && usize::from(self.sh_blk - 1) / 2 == page {
            self.copy_range(SHADOW_BLOCK, self.sh_orig, self.sh_lo, self.sh_hi);
            self.sh_blk = 0;
        }
        let (ps, ss) = self.slot_of_page(page);
        for b in page * 2..page * 2 + 2 {
            self.rd[b] = self.slot_rd[ps][ss][b];
            self.wr[b] = self.slot_wr[ps][ss][b];
            self.claims[b] = claims(b, ps, ss);
        }
    }

    /// 모든 칸을 다시 가리킨다(슬롯 레지스터가 바뀐 뒤). `sp` = 지금 CPU 의 SP (스택 그림자 판단).
    /// 9.0.23 `update_all_pages` 와 같은 순서·조건.
    pub fn update_all_pages(&mut self, sp: u16, claims: &mut impl FnMut(usize, usize, usize) -> Claims) {
        let mut ow = self.wr;
        if self.sh_blk != 0 {
            let sb = usize::from(self.sh_blk - 1);
            self.copy_range(SHADOW_BLOCK, self.sh_orig, self.sh_lo, self.sh_hi);
            ow[sb] = self.sh_orig;
            self.sh_blk = 0;
        }
        for p in 0..4 {
            self.update_page(p, claims);
        }
        let sb = usize::from(sp >> 13);
        if self.wr[sb] == DISCARD_BLOCK
            && ow[sb] != DISCARD_BLOCK
            && ow[sb] != SHADOW_BLOCK
            && !self.claims[sb].rd
            && !self.claims[sb].wr_owned
        {
            let off = sp & 0x1FFF;
            let lo = off.saturating_sub(128);
            let hi = (off + 128).min(BLOCK as u16);
            // 롬 내용 전체 사본 → SP 둘레만 원래 RAM 내용
            let rom = usize::from(self.rd[sb]) * BLOCK;
            let sh = usize::from(SHADOW_BLOCK) * BLOCK;
            self.arena.copy_within(rom..rom + BLOCK, sh);
            self.copy_range(ow[sb], SHADOW_BLOCK, lo, hi);
            self.sh_lo = lo;
            self.sh_hi = hi;
            self.sh_orig = ow[sb];
            self.sh_blk = sb as u8 + 1;
            self.rd[sb] = SHADOW_BLOCK;
            self.wr[sb] = SHADOW_BLOCK;
        }
        self.fast_refresh();
    }

    /// 빠른 길 표 갱신 (9.0.23 `fast_refresh`). 프레임마다 한 번 더 부른다.
    pub fn fast_refresh(&mut self) {
        for b in 0..8 {
            self.fast_rd[b] = !self.claims[b].rd && !self.hide_fdc;
            self.fast_wr[b] = !self.claims[b].wr;
        }
    }

    /// 스택 그림자 상태: (칸, 원래 블록) — 시험·진단용
    pub fn shadow(&self) -> Option<(usize, u16)> {
        (self.sh_blk != 0).then(|| (usize::from(self.sh_blk - 1), self.sh_orig))
    }
}

impl crate::state::Field for Claims {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; rd, wr, wr_owned);
        v.leave();
    }
}

impl<'a> crate::state::Field for MemoryMap<'a> {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        let used = match self.save_blocks {
            0 => self.arena.len(),
            n => (n * BLOCK).min(self.arena.len()),
        };
        v.leaf("arena", &mut ArenaLeaf { arena: &mut self.arena[..], used });
        crate::st_fields!(v, self; slot_rd, slot_wr, primary, subslot, subslotted, rd, wr);
        crate::state::each(&mut self.claims, v, "claims");
        crate::st_fields!(v, self; fast_rd, fast_wr, hide_fdc, sh_blk, sh_orig, sh_lo, sh_hi);
        v.leave();
    }
}

