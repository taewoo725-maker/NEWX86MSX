// made in Kim.T.W. 수정일 : 2026-12-25
//! L3 MSX 에뮬 코어 — 순수 계산. 스레드·펌웨어·OS를 모른다 (기획안 §2-2, §8-4).
//!
//! - [`z80`] — Z80/R800 CPU (단계 1, 정답지 = 9.0.23 `src/z80.c`)
//! - [`sched`] — 시간표 (단계 2a, `src/sched.h`)
//! - [`irq`] — 인터럽트 선 (단계 2a, `src/irqline.h`)
//! - [`mem`] — 메모리 칸·슬롯·확장 슬롯·스택 그림자 (단계 2a, `msx.c` update_page 등)
//! - [`io`] — I/O 포트 사슬 (단계 2a, `msx.c` io_chain_build 등)
//! - [`machine`] — 기계 뼈대: 버스·줄 고리·R800 환산 (단계 2a, `msx.c` msx_run_frame_inner 등)
//! - [`vdp`] — VDP TMS9918A·V9938·V9958 (단계 2b·D3, `src/vdp.c` — V9968 확장 빼고)
//! - [`msx`] — MSX 기계: 기종 설정으로 만들기(영역·매퍼 RAM·카트리지 슬롯 배치), VDP·RTC·PSG·PPI·매퍼 포트, 소리 섞기 (단계 2b·S1c·D2)
//! - [`profile`] — 기종 설정 config.ini 해석 (D2, `src/profile.c`·`devcat.c`)
//! - [`cart`] — 카트리지 매퍼·자동 판별 (D1, `src/cart.c`·`mappers/*.inc`)
//! - [`rtc`] — RTC RP5C01 (D2, `msx.c` rtc_*)
//! - [`psg`] — AY-3-8910 소리 합성 (S1c, `src/psg.c`)
//! - [`scc`] — 코나미 SCC 소리 합성 (S1c, `src/scc.c`)
//! - [`sn76489`] — TI SN76489 (Joyrex PSG, F0h 쓰기 전용, `src/sn76489.c`)
//! - [`midi`]·[`pit`] — MSX-MIDI 인터페이스(8251·8253, E8h~EFh)와 8253 카운터 (`msx.c` midi_*·pit_*)
//! - [`rs232`] — RS-232C 카트리지(NMS1210: 8251·8253, 80h~87h, `msx.c` rs232_*)
//! - [`ym2608`] — YM2608 OPNA(FM+SSG+ADPCM), Makoto 카트리지 (`src/ym2608.c`, ymfm 이식)
#![no_std]
#![forbid(unsafe_code)]

pub mod capture;
pub mod cart;
pub mod basictxt;
pub mod dskimg;
pub mod fdc;
pub mod msxfat;
pub mod fdc765;
pub mod arcx;
pub mod vgmbuf;
pub mod y8960;
pub mod geo3d;
pub mod flash;
pub mod fw;
pub mod ide;
pub mod inspect;
pub mod io;
pub mod iosnd;
pub mod irq;
pub mod machine;
pub mod mb89352;
pub mod medit;
pub mod mem;
pub mod midi;
pub mod mididev;
pub mod mixer;
pub mod smf;
pub mod midiuart;
pub mod mmfind;
pub mod imgfat;
pub mod mmdisk;
pub mod mmusb;
pub mod mmthumb;
pub mod mmthumbcache;
pub mod mmthumbcol;
pub mod mmvid;
pub mod mmcart;
pub mod mmosd;
pub mod mmv9;
pub mod mmbar;
pub mod mmbar_font;
pub mod mmtext;
pub mod mvsnd;
pub mod netboot;
pub mod netcard;
pub mod tape;
pub mod msx;
pub mod pit;
pub mod persist;
pub mod printer;
pub mod profile;
pub mod romdb;
pub mod rs232;
pub mod rtc;
pub mod spcat;
pub mod spcart;
pub mod sched;
pub mod state;
pub mod state_c;
pub mod vidrec;
pub mod vfat;
pub mod vhd;
pub mod vhdvol;
pub mod wd33c93;
pub mod zipx;
pub mod z80;

// 구조조정 P2: 아래 모듈은 따로 크레이트로 떼어 냈다(기계적 이동, 동작 그대로). 같은 이름으로 다시 내보내
// `crate::psg`·`msx_core::mp4play` 같은 길이 msx-core 안과 셸·다른 크레이트에서 그대로 통한다.
/// 상태 저장 필드 방문 바탕은 [`state`] 가 다시 내보냄. `st_fields!` 는 여기서(`crate::st_fields!`·`msx_core::st_fields!`).
pub use msx_state::st_fields;
// 코덱 (msx-codec)
pub use msx_codec::{aac, ac3, alac, avi, gunzip, h264, hipic, jpegdec, jpegw, mmplay, mp4audio, mp4conv, mp4info, mp4play, mpeg4, mvflac, oh264, oh264_dec};
// MIDI 음원 합성 (msx-synth)
pub use msx_synth::{cm32p, cm64, gmsynth, gs, jv1080, la, level, mt32, mv30, sc55, sc88, sc8820, sc8850, sha256, xv3080};
// 화면 칩 (msx-video)
pub use msx_video::{v9990, vdp};
// 소리 칩 코어 (msx-audio)
pub use msx_audio::{engine, fmtchip, opl, opl4, opll, psg, rateconv, scc, sn76489, ym2608, ym64};

