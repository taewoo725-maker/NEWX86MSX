// made in Kim.T.W. 수정일 : 2026-11-28
//! `mp4play` 의 [`H264Dec`] 에 h264bsd 이식 해독기를 꽂는 어댑터 (9.0.23 `mp4play.c` 의 `h264bsdInit(dec, 1)` — 그림 순서 바꾸기 없이 바로 내보냄).

use super::decoder::*;
use super::macroblock_layer::MbStorage;
use crate::mp4play::{DecStatus, H264Dec};

pub struct H264bsd<'a> {
    dec: Decoder<'a>,
    last: Option<u32>,
}

impl<'a> H264bsd<'a> {
    /// 빌린 메모리: `mbs`·`group_map` = 그림 하나의 매크로블록 수 이상, `arena` = 그림 영역(`(참조 프레임 + 1)` 장 이상)
    pub fn new(mbs: &'a mut [MbStorage], group_map: &'a mut [u32], arena: &'a mut [u8]) -> Self {
        Self { dec: Decoder::new(mbs, group_map, arena, true), last: None }
    }
    /// 해독기를 버리고 빌린 메모리를 돌려받는다 (`mbs`, `group_map`, `arena`)
    pub fn into_parts(self) -> (&'a mut [MbStorage], &'a mut [u32], &'a mut [u8]) {
        self.dec.into_parts()
    }
}

impl H264Dec for H264bsd<'_> {
    fn init(&mut self) -> bool {
        true
    }

    fn decode(&mut self, data: &mut [u8]) -> (DecStatus, usize) {
        let mut used = 0u32;
        let r = self.dec.decode(data, 0, &mut used);
        let st = match r {
            H264BSD_PIC_RDY => DecStatus::PicRdy,
            H264BSD_HDRS_RDY => DecStatus::HdrsRdy,
            H264BSD_ERROR => DecStatus::Error,
            H264BSD_PARAM_SET_ERROR => DecStatus::ParamSetError,
            H264BSD_MEMALLOC_ERROR => DecStatus::MemAllocError,
            _ => DecStatus::Other,
        };
        (st, used as usize)
    }

    fn take_last_picture(&mut self) -> bool {
        let mut last = None;
        while let Some((d, ..)) = self.dec.next_output_picture() {
            last = Some(d);
        }
        if last.is_none() {
            return false;
        }
        self.last = last;
        true
    }

    fn picture(&self) -> &[u8] {
        match self.last {
            Some(d) => self.dec.picture(d),
            None => &[],
        }
    }

    fn mb_size(&self) -> (u32, u32) {
        (self.dec.pic_width(), self.dec.pic_height())
    }

    fn cropping(&self) -> Option<(u32, u32, u32, u32)> {
        self.dec.cropping()
    }
}
