// made in Kim.T.W. 수정일 : 2026-12-23
//! 영상 해독기 한 벌 [`AnyDec`] — Baseline(`h264bsd` 이식)과 Main/High(OpenH264 이식 [`crate::oh264`])를 [`H264Dec`] 하나로 묶는다.
//! 9.0.23 `mp4play.c` 는 `mp4p_open` 이 avcC 프로파일(`av[1] != 66`)로 둘 중 하나를 고르고 두 해독기가 같은 작업 영역(`arena`)을 번갈아 쓴다. 여기서도 같다:
//! AVI 의 MPEG-4 Part 2 (XviD, [`crate::mpeg4`])도 여기서 같은 그림 영역을 빌려 쓴다 ([`AnyDec::with_mpeg4`] 로 칸 정보 메모리를 주었을 때만).
//! 빌린 메모리([`AnyMem`])는 한 번에 한 해독기만 쓴다 — `init()`(Baseline)·`open_oh()`(Main/High)가 지금 해독기를 버려 메모리를 돌려받은 뒤 새 해독기를 만든다
//! (9.0.23 이 `h264bsdInit`·`oh264_open` 을 열 때마다 새로 부르는 것과 같다). 그림 영역(`arena`)은 Baseline 은 그대로, Main/High 는 `pix` 로 쓴다.
//!
//! OpenH264 의 그림 면은 줄 간격·둘레를 가진 해독기 안 버퍼라 [`H264Dec::oh_take`] 가 9.0.23 `oh_take` 처럼 짝수 폭 I420 로 `ybuf` 에 복사해 두고 [`H264Dec::picture`] 가 그것을 돌려준다.

use crate::h264::adapter::H264bsd;
use crate::h264::macroblock_layer::MbStorage;
use crate::mp4info;
use crate::mp4play::{DecStatus, H264Dec, MAXSMP};
use crate::mpeg4::{self, Mb, Mpeg4, Pred};
use crate::oh264::Oh264;
use crate::oh264::types::{MbInfo, Mem, MemSizes, NalUnit, PicMb, Pps, Sps};

/// Main/High 해독기 전용 메모리 (그림 영역 `pix` 는 [`AnyMem::arena`] 를 빌려 씀). 크기는 [`oh_sizes`]
pub struct OhMem<'a> {
    pub pic_mb: &'a mut [PicMb],
    pub mbs: &'a mut [MbInfo],
    pub coef: &'a mut [i16],
    pub dequant: &'a mut [u16],
    pub spss: &'a mut [Sps],
    pub ppss: &'a mut [Pps],
    pub nals: &'a mut [NalUnit],
    pub raw: &'a mut [u8],
}

/// [`AnyDec`] 이 빌리는 메모리 전부
pub struct AnyMem<'a> {
    /// Baseline: 그림 하나의 매크로블록 수 이상 (1080p = 8160)
    pub bsd_mbs: &'a mut [MbStorage],
    /// Baseline: 같은 수
    pub bsd_group_map: &'a mut [u32],
    /// 그림 영역: Baseline 은 `(참조 프레임 + 1)` 장, Main/High 는 `(참조 프레임 + 2)` 장 (둘레 포함, 1080p 는 한 장 3.4 MB)
    pub arena: &'a mut [u8],
    pub oh: OhMem<'a>,
    /// `oh_take` 가 그림을 복사해 두는 곳 (≥ [`mp4info::LIM_PICTURE_BYTES_MAX`])
    pub ybuf: &'a mut [u8],
}

/// 1080p(1920×1088)까지 받을 때 Main/High 해독기 영역의 크기. `pix`(참조 16장 몫 = 62 MB)는 참고값 — 실제 그림 영역은 `AnyMem::arena` 이고 모자라면 해독기가 메모리 부족으로 답한다.
pub const fn oh_sizes() -> MemSizes {
    let (mw, mh) = ((mp4info::LIM_MAX_WIDTH as usize).div_ceil(16), (mp4info::LIM_MAX_HEIGHT as usize).div_ceil(16));
    let z = MemSizes::for_max(mw, mh, 16, MAXSMP as usize + 4096);
    // 그림별 MB 정보는 "MB 수 × 장수" 를 1080p 10장 몫까지만 (참조 8 = 10장: 원본이 1080p 에서 열 수 있는 최대 — 원본은 64 MiB 힙에서 참조 9 부터 메모리 부족. 720p 는 16 참조 = 18장까지 들어감). 전부 잡으면 1080p×18장 = 23 MB
    MemSizes { pic_mb: mw * mh * 10, ..z }
}

#[allow(clippy::large_enum_variant)] // 해독기를 값으로 들고 있는다 (이 크레이트는 alloc 이 없음)
enum Cur<'a> {
    None,
    Bsd(H264bsd<'a>),
    Oh(Oh264<'a>),
    M4(Mpeg4<'a>),
}

/// Baseline·Main/High 를 한 몸으로 (위 설명)
pub struct AnyDec<'a> {
    // 해독기가 안 쓰고 있을 때 메모리 (쓰는 동안은 `None`)
    bsd_mbs: Option<&'a mut [MbStorage]>,
    bsd_gm: Option<&'a mut [u32]>,
    arena: Option<&'a mut [u8]>,
    oh: Option<OhMem<'a>>,
    m4: Option<(&'a mut [Mb], &'a mut [Pred])>,
    cur: Cur<'a>,
    /// `oh_take` 의 복사 자리
    ybuf: &'a mut [u8],
    /// 마지막 `oh_take` 가 복사한 I420 바이트 수
    ylen: usize,
}

impl<'a> AnyDec<'a> {
    pub fn new(m: AnyMem<'a>) -> Self {
        Self { bsd_mbs: Some(m.bsd_mbs), bsd_gm: Some(m.bsd_group_map), arena: Some(m.arena), oh: Some(m.oh), m4: None, cur: Cur::None, ybuf: m.ybuf, ylen: 0 }
    }

    /// MPEG-4 Part 2 해독에 쓸 칸 정보 메모리: `mbs` 는 칸 수의 두 배, `pred` 는 칸 수 (1080p = 8160 칸)
    pub fn with_mpeg4(mut self, mbs: &'a mut [Mb], pred: &'a mut [Pred]) -> Self {
        self.m4 = Some((mbs, pred));
        self
    }

    /// 지금 해독기를 버리고 빌린 메모리를 되찾는다
    fn release(&mut self) {
        match core::mem::replace(&mut self.cur, Cur::None) {
            Cur::None => {}
            Cur::Bsd(b) => {
                let (mbs, gm, arena) = b.into_parts();
                self.bsd_mbs = Some(mbs);
                self.bsd_gm = Some(gm);
                self.arena = Some(arena);
            }
            Cur::M4(d) => {
                let m = d.into_mem();
                self.arena = Some(m.pix);
                self.m4 = Some((m.mbs, m.pred));
            }
            Cur::Oh(mut o) => {
                let d = &mut o.dec;
                self.arena = Some(core::mem::take(&mut d.pix));
                self.oh = Some(OhMem {
                    pic_mb: core::mem::take(&mut d.pic_mb),
                    mbs: core::mem::take(&mut d.mbs),
                    coef: core::mem::take(&mut d.coef),
                    dequant: core::mem::take(&mut d.dequant),
                    spss: core::mem::take(&mut d.spss),
                    ppss: core::mem::take(&mut d.ppss),
                    nals: core::mem::take(&mut d.nals),
                    raw: core::mem::take(&mut d.raw),
                });
            }
        }
    }
}

impl H264Dec for AnyDec<'_> {
    fn init(&mut self) -> bool {
        self.release();
        let (Some(mbs), Some(gm), Some(arena)) = (self.bsd_mbs.take(), self.bsd_gm.take(), self.arena.take()) else {
            return false;
        };
        self.cur = Cur::Bsd(H264bsd::new(mbs, gm, arena));
        true
    }

    fn decode(&mut self, data: &mut [u8]) -> (DecStatus, usize) {
        match &mut self.cur {
            Cur::Bsd(b) => b.decode(data),
            _ => (DecStatus::Error, 0),
        }
    }

    fn take_last_picture(&mut self) -> bool {
        match &mut self.cur {
            Cur::Bsd(b) => b.take_last_picture(),
            _ => false,
        }
    }

    fn picture(&self) -> &[u8] {
        match &self.cur {
            Cur::Bsd(b) => b.picture(),
            Cur::Oh(_) | Cur::M4(_) => &self.ybuf[..self.ylen],
            Cur::None => &[],
        }
    }

    fn mb_size(&self) -> (u32, u32) {
        match &self.cur {
            Cur::Bsd(b) => b.mb_size(),
            _ => (0, 0),
        }
    }

    fn cropping(&self) -> Option<(u32, u32, u32, u32)> {
        match &self.cur {
            Cur::Bsd(b) => b.cropping(),
            _ => None,
        }
    }

    fn open_oh(&mut self) -> bool {
        self.release();
        let (Some(arena), Some(m)) = (self.arena.take(), self.oh.take()) else {
            return false;
        };
        // 이전 시퀀스의 흔적을 작은 영역에서 지운다 (큰 영역은 해독기가 쓰기 전에 채운다)
        m.spss.fill(Sps::default());
        m.ppss.fill(Pps::default());
        m.nals.fill(NalUnit::default());
        let mut o = Oh264::new(Mem { pix: arena, pic_mb: m.pic_mb, mbs: m.mbs, coef: m.coef, dequant: m.dequant, spss: m.spss, ppss: m.ppss, nals: m.nals, raw: m.raw });
        let ok = o.init();
        self.cur = Cur::Oh(o);
        self.ylen = 0;
        if !ok {
            self.release();
        }
        ok
    }

    fn close_oh(&mut self) {
        if matches!(self.cur, Cur::Oh(_) | Cur::M4(_)) {
            self.release();
        }
    }

    fn open_m4v(&mut self, xvid: bool) -> bool {
        self.release();
        let Some((mbs, pred)) = self.m4.take() else { return false };
        let Some(pix) = self.arena.take() else {
            self.m4 = Some((mbs, pred));
            return false;
        };
        self.cur = Cur::M4(Mpeg4::new(mpeg4::Mem { pix, mbs, pred }, xvid));
        self.ylen = 0;
        true
    }

    fn decode_m4v(&mut self, data: &[u8]) -> bool {
        match &mut self.cur {
            Cur::M4(d) => d.decode(data),
            _ => false,
        }
    }

    fn m4v_lags(&self) -> bool {
        matches!(&self.cur, Cur::M4(d) if d.lags())
    }

    fn decode_nal(&mut self, nal: &[u8], ts: u32) -> i32 {
        match &mut self.cur {
            Cur::Oh(o) => o.decode_nal(nal, ts),
            _ => -1,
        }
    }

    fn flush_pic(&mut self) -> bool {
        match &mut self.cur {
            Cur::Oh(o) => o.flush(),
            Cur::M4(d) => d.flush(),
            _ => false,
        }
    }

    fn restart_oh(&mut self) {
        match &mut self.cur {
            Cur::Oh(o) => o.restart(),
            Cur::M4(d) => d.restart(),
            _ => {}
        }
    }

    fn oh_ts(&self) -> u32 {
        match &self.cur {
            Cur::Oh(o) => o.picture().map_or(0, |p| p.ts),
            _ => 0,
        }
    }

    fn oh_take(&mut self) -> Option<(u32, u32, u32, u32)> {
        let ([py, pu, pv], (sy, suv), (w, h)) = match &self.cur {
            Cur::Oh(o) => {
                let p = o.picture()?;
                ([p.y, p.u, p.v], (p.sy.max(0) as usize, p.suv.max(0) as usize), (p.w.max(0) as u32, p.h.max(0) as u32))
            }
            Cur::M4(d) => {
                let p = d.picture()?;
                (p.planes, (p.stride, p.stride / 2), (p.w as u32, p.h as u32))
            }
            _ => return None,
        };
        let (mw, mh) = ((w + 1) & !1, (h + 1) & !1);
        if !mp4info::lim_size_ok(mw, mh) {
            return None;
        }
        let (mw_u, mh_u, wu, hu) = (mw as usize, mh as usize, w as usize, h as usize);
        let total = mw_u * mh_u * 3 / 2;
        if self.ybuf.len() < total {
            return None;
        }
        let (d, rest) = self.ybuf.split_at_mut(mw_u * mh_u);
        let (du, dv) = rest.split_at_mut((mw_u / 2) * (mh_u / 2));
        for y in 0..mh_u {
            let s = y.min(hu - 1);
            let row = &mut d[y * mw_u..(y + 1) * mw_u];
            if let Some(src) = py.get(s * sy..s * sy + wu) {
                row[..wu].copy_from_slice(src);
            }
            if mw_u > wu {
                row[wu] = row[wu - 1];
            }
        }
        let (cw, ch, cmw) = (wu.div_ceil(2), hu.div_ceil(2), mw_u / 2);
        for y in 0..mh_u / 2 {
            let s = y.min(ch - 1);
            if let Some(src) = pu.get(s * suv..s * suv + cw) {
                du[y * cmw..y * cmw + cw].copy_from_slice(src);
            }
            if let Some(src) = pv.get(s * suv..s * suv + cw) {
                dv[y * cmw..y * cmw + cw].copy_from_slice(src);
            }
        }
        self.ylen = total;
        Some((mw, mh, w, h))
    }
}

