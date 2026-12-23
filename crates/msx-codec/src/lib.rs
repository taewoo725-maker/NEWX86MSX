// made in Kim.T.W. 수정일 : 2026-12-23
//! L3 영상·소리 코덱 — 순수 계산 (구조조정 P2 에서 msx-core 에서 기계적으로 떼어 냄, 동작은 그대로).
//!
//! msx-core 는 이 모듈들을 같은 이름으로 다시 내보낸다(`msx_core::mp4play` 등 — 셸·다른 크레이트의 길은 그대로).
//! 이 크레이트는 msx-core 에 의존하지 않는다. 핫 경로(V9990 영상 출력)는 [`msx_simd`] 의 안전한 커널을 부른다.
//!
//! - [`h264`] — H.264 Baseline (h264bsd 이식) · [`oh264`]·[`oh264_dec`] — H.264 Main/High (OpenH264 이식)와 두 해독기 묶음
//! - [`mpeg4`] — MPEG-4 Part 2 (XviD·DivX 4/5, xvidcore 이식) · [`ac3`] — AC3 소리 (liba52 이식)
//! - [`aac`] — AAC LC + SBR/PS (faad2 이식) · [`alac`] — Apple Lossless · [`mvflac`] — FLAC 프레임
//! - [`jpegdec`] — JPEG(MJPEG) 해독 · [`jpegw`] — 영상 녹화용 JPEG 부호기
//! - [`mp4info`]·[`avi`] — MP4/MOV·AVI 컨테이너 · [`mp4play`]·[`mp4conv`]·[`mp4audio`]·[`mmplay`] — 재생 엔진(영상·화면 변환·소리)
//! - [`gunzip`] — gzip 풀기 (tinf 이식)
#![no_std]
#![forbid(unsafe_code)]

pub mod aac;
pub mod ac3;
pub mod alac;
pub mod avi;
pub mod mkv;
pub mod gunzip;
pub mod h264;
pub mod hipic;
pub mod jpegdec;
pub mod jpegw;
pub mod mmplay;
pub mod mp4audio;
pub mod mp4conv;
pub mod mp4info;
pub mod mp4play;
pub mod mpeg4;
pub mod mvflac;
pub mod oh264;
pub mod oh264_dec;
