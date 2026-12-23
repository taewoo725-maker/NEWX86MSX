// made in Kim.T.W. 수정일 : 2026-12-23
//! 9.0.23 의 Main/High 프로파일 H.264 해독기 = Cisco OpenH264 (BSD-2) 디코더 이식. 설계 문서 = `ARCH.md` (이 폴더).
//!
//! 순수 Rust(no_std, unsafe 금지, 외부 크레이트 없음). C 원본(`third_party/openh264/decoder` + `common` + 껍데기 `src/h264oh.cpp`)과
//! **비트까지 같은 그림**을 내는 것이 목표. 호출 쪽(`mp4play`)은 `Oh264::decode_nal` 로 NAL 하나씩 넣고 그림이 나오면 `picture()` 로 읽는다.
//!
//! 모듈 (파일 하나 = 구현 담당 하나. 자세한 경계·서명·시험 방법은 ARCH.md):
//! - [`bits`] 비트 읽개·[`basis`] 공용 표 (둘 다 설계자 완료) · [`errors`]·[`tables`] 기계 생성 (원본 상수) · [`types`] 공용 자료구조
//! - [`params`] NAL·SPS·PPS·슬라이스 머리 구문 · [`cabac`] CABAC 엔진·MB 구문 · [`cavlc`] CAVLC 잔차·인터 구문
//! - [`mb`] MB 해독 구동·이웃 캐시·인트라 모드 구문 · [`intra`] 인트라 예측·IDCT·복원 · [`inter`] 움직임 벡터 예측·보간·가중 예측
//! - [`deblock`] 루프 필터·그림 둘레 늘이기 · [`refs`] 그림 대기열·참조 목록·표시 · [`reorder`] 출력 순서(welsDecoderExt)
//! - [`dcore`] 접근 단위·슬라이스 해독 구동·`WelsDecodeBs`

pub mod basis;
pub mod bits;
pub mod cabac;
pub mod cavlc;
pub mod dcore;
pub mod deblock;
pub mod errors;
pub mod inter;
pub mod intra;
pub mod mb;
pub mod params;
pub mod refs;
pub mod reorder;
pub mod tables;
pub mod types;

use errors::*;
pub use types::{Dec, Mem, MemSizes};

/// 해독기가 내놓은 그림 하나 (원본 `Oh264Pic`, h264oh.h). `y`·`u`·`v` 는 해독기 안 버퍼를 가리키므로 **다음 `decode_nal`/`flush` 전에 복사**할 것.
/// `y` 는 자른 뒤의 (0,0) 부터 시작 (줄 간격 `sy`), `u`·`v` 도 마찬가지 (`suv`). 보이는 크기 = `w`×`h` (색차 `(w+1)/2`×`(h+1)/2`).
#[derive(Clone, Copy)]
pub struct Oh264Pic<'p> {
    pub y: &'p [u8],
    pub u: &'p [u8],
    pub v: &'p [u8],
    pub w: i32,
    pub h: i32,
    pub sy: i32,
    pub suv: i32,
    /// `decode_nal` 에 준 `ts` (원본 `uiOutYuvTimeStamp`)
    pub ts: u32,
}

/// 해독기 본체 (원본 `src/h264oh.cpp` 의 `oh264_*` 와 `CWelsDecoder`(thread count 1 경로)).
pub struct Oh264<'a> {
    pub(crate) dec: Dec<'a>,
    /// 마지막으로 내놓은 그림 (`take()` 가 채운 `SBufferInfo`)
    pub(crate) last: types::BufInfo,
    has_last: bool,
}

impl<'a> Oh264<'a> {
    /// `oh264_open` 의 짝: 빌린 메모리로 해독기를 만들고 초기화한다 (`WelsCreateDecoder` + `Initialize`: AVC, `ERROR_CON_DISABLE`, 스레드 수 1).
    /// 크기는 [`MemSizes::for_max`] 이상으로 줄 것.
    pub fn new(mem: Mem<'a>) -> Self {
        let mut dec = Dec::new(mem);
        dec.init_defaults();
        Self { dec, last: types::BufInfo::default(), has_last: false }
    }

    /// `H264Dec::init` 대응. 지금은 항상 성공 (메모리는 `new` 에서 받음). 담당(core)이 필요하면 초기화 실패를 돌려줄 수 있다.
    pub fn init(&mut self) -> bool {
        true
    }

    /// `oh264_decode(nal, len, ts, &pic)`: 시작 코드(`00 00 00 01`)가 붙은 NAL 하나를 넣는다.
    /// 반환: `1` = 그림이 나옴 (`picture()` 로 읽음), `0` = 안 나옴, `-1` = 오류 (원본: 상태에 `dsNoParamSets | dsOutOfMemory | dsInvalidArgument` 가 있을 때만).
    /// `nal` 은 에뮬레이션 방지 바이트를 지우는 쪽이 원본에서 입력을 읽기만 하므로 `&[u8]` (h264bsd 와 달리 제자리 수정 없음).
    pub fn decode_nal(&mut self, nal: &[u8], ts: u32) -> i32 {
        self.has_last = false;
        let mut info = types::BufInfo { in_bs_time_stamp: u64::from(ts), ..Default::default() };
        let st = self.dec.decode_frame_no_delay(nal, &mut info);
        if self.take(&info) {
            return 1;
        }
        if st & (DS_NO_PARAM_SETS | DS_OUT_OF_MEMORY | DS_INVALID_ARGUMENT) != 0 {
            -1
        } else {
            0
        }
    }

    /// `oh264_flush(&pic)`: 해독기 안에 남은 그림 하나를 꺼냄 (`true` = 있음, `picture()` 로 읽음).
    pub fn flush(&mut self) -> bool {
        self.has_last = false;
        let mut info = types::BufInfo::default();
        self.dec.flush_frame(&mut info);
        self.take(&info)
    }

    /// 건너뛰기: 쥐고 있던 그림을 모두 버리고 다음 I 그림에서 새로 시작 ([`Dec::restart`])
    pub fn restart(&mut self) {
        self.has_last = false;
        self.dec.restart();
    }

    /// 원본 `take()`: `iBufferStatus == 1` 이고 Y 가 있으면 마지막 그림으로 기억
    fn take(&mut self, info: &types::BufInfo) -> bool {
        if info.status != 1 || info.dst[0] == 0 {
            return false;
        }
        self.last = *info;
        self.has_last = true;
        true
    }

    /// 방금 `decode_nal`(1 반환)/`flush`(true 반환)가 내놓은 그림
    pub fn picture(&self) -> Option<Oh264Pic<'_>> {
        if !self.has_last {
            return None;
        }
        let l = &self.last;
        let pix: &[u8] = self.dec.pix;
        let w = l.width.max(0) as usize;
        let h = l.height.max(0) as usize;
        let (sy, suv) = (l.stride[0].max(0) as usize, l.stride[1].max(0) as usize);
        let plane = |off: usize, stride: usize, rows: usize, cols: usize| -> &[u8] {
            let end = if rows == 0 { off } else { off + (rows - 1) * stride + cols };
            pix.get(off..end.min(pix.len())).unwrap_or(&[])
        };
        Some(Oh264Pic {
            y: plane(l.dst[0], sy, h, w),
            u: plane(l.dst[1], suv, h.div_ceil(2), w.div_ceil(2)),
            v: plane(l.dst[2], suv, h.div_ceil(2), w.div_ceil(2)),
            w: l.width,
            h: l.height,
            sy: l.stride[0],
            suv: l.stride[1],
            ts: l.out_yuv_time_stamp as u32,
        })
    }
}

/// 얇은 `H264Dec` 호환 (`mp4play::Player` 가 Baseline 과 같은 틀로 부를 때). **한계**: 이 틀은 "NAL 한 개 → 그림 한 개 즉시" 를 가정하지만 OpenH264 는 그림이 늦게 나오고
/// 그림 면이 줄 간격·둘레를 가진 별도 버퍼라 `picture()` 의 "연속 I420" 를 줄 수 없다 → `picture()` 는 빈 조각. 실제 연결은 ARCH.md §8 의 확장 방안(`decode_nal`/`flush`/`Oh264::picture`)을 쓸 것.
impl crate::mp4play::H264Dec for Oh264<'_> {
    fn init(&mut self) -> bool {
        Oh264::init(self)
    }

    /// `data` 는 시작 코드 붙은 NAL 하나 (제자리 수정 없음). 돌려주는 `usize` = 전부 씀
    fn decode(&mut self, data: &mut [u8]) -> (crate::mp4play::DecStatus, usize) {
        use crate::mp4play::DecStatus;
        let r = self.decode_nal(data, 0);
        let st = match r {
            1 => DecStatus::PicRdy,
            -1 => DecStatus::Error,
            _ => DecStatus::Other,
        };
        (st, data.len())
    }

    fn take_last_picture(&mut self) -> bool {
        self.has_last
    }

    fn picture(&self) -> &[u8] {
        &[]
    }

    fn mb_size(&self) -> (u32, u32) {
        ((self.last.width.max(0) as u32).div_ceil(16), (self.last.height.max(0) as u32).div_ceil(16))
    }

    fn cropping(&self) -> Option<(u32, u32, u32, u32)> {
        None
    }
}
