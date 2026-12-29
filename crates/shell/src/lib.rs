// made in Kim.T.W. 수정일 : 2026-12-27
//! L5 새 껍데기 (S1). 펌웨어를 모르는 부분만 여기(호스트에서 시험) — 진입점·펌웨어 호출은 `main.rs` + `hal`.
//!
//! - [`screen`] — 화면 배치·그리기 (9.0.23 `kernel/fe.c` 의 `layout`·`draw_margins`·`fill_side_margins`·`pres_line`·`recompute_palette`)
//! - [`keymap`]·[`kbdmaps`] — PC 키 → MSX 키 행렬 (9.0.23 `kernel/keymap.c`·`kbdmaps.c`)
//! - [`keyed`] — 키 편집기의 순수한 부분(MSX·PC 키 이름, 지금 배치 — S2e-2, 9.0.23 `fe_keyed.inc`)
//! - [`lang`] — 화면 문구 표(한·영·일 + 9.0.23 추가 언어, 없으면 영어 — S2e-3, 표는 `tools/lang/mklang.py` 가 만듦)
//! - [`helpview`] — 도움말 창(주제 목록·본문 줄 바꿈·키 칩 — S2e-4, 9.0.23 `draw_help`·`help_render`)
//! - [`input`] — 누름 시간 규칙 (9.0.23 `kernel/input.c`)
//! - [`keys`] — 키보드 앞단: 바이트 해석·단축키·오른쪽 Alt·잃은 뗌, USB 보고 → 세트 1 (9.0.23 `fe.c`·`usbkbd.c`)
//! - [`menu`] — USB 카트리지 메뉴의 순수한 부분(목록 정리·경로·키 새 누름)
//! - [`font`]·[`overlay`] — 화면 글꼴(Galmuri11)과 창 겹쳐 그리기·목록 메뉴 (S2a)
//! - [`linemix`] — 세부 믹서 창(음원 칩의 소리 줄마다)
//! - [`mixwin`] — 믹서 창(F10 → Mixer, S2c — 9.0.23 믹서 값·키 규칙)
//! - [`settings`] — 설정 파일 `X86MSX-R\X86MSX.INI`(9.0.23 `x86msx.ini` 꼴, 시험용 표식 파일을 대신함 — S2b)
//! - [`stfile`] — 상태 파일의 껍데기 덩이 `RFHD`(기종·매체 경로, S2d — 9.0.23 `FEHD` 자리)·파일 이름·불러오기 목록
//! - [`diag`] — 진단 글(9.0.23 `LOG\DIAG.TXT` 꼴 — S2e-1, F10 "시스템 보기"·`LOG\DIAG.TXT`)
//! - [`perf`] — 구간별 시간·소리 끊김 순간 기록 (9.0.23 PF_*·SNDGLITCH)
//! - [`audio`] — 소리 출력 단계: 링 쓰기·지연·속도 맞춤 (9.0.23 `hda.c` `hda_write2`·`sndrs.h`·`sndlat.c`)
//! - [`sndsel`] — 소리 백엔드 고르기: HDA → USB audio → virtio-snd 차례, 전부 안 되면 "지원 안 함" 안내 (2026-11-29)
#![no_std]
#![forbid(unsafe_code)]

pub mod aboutwin;
pub mod act;
pub mod askwin;
pub mod audio;
pub mod autoctrl;
pub mod browse;
pub mod browse_ui;
pub mod camwin;
pub mod cartctl;
pub mod cartdb;
pub mod damage;
pub mod tiles;
pub mod usbahead;
pub mod defdirs;
pub mod diag;
pub mod dircache;
pub mod diskwin;
pub mod doneroute;
pub mod envrec;
pub mod expkeep;
pub mod fileman;
pub mod font;
pub mod fx;
pub mod gamedb;
pub mod gameinfo;
pub mod gamedbwin;
pub mod hardwin;
pub mod hddraw;
pub mod hdprobe;
pub mod helpview;
pub mod imgmake;
pub mod input;
pub mod inputcfg;
pub mod inputwin;
pub mod joyin;
pub mod kbdlay;
pub mod kbdmaps;
pub mod keyed;
pub mod keymap;
pub mod keys;
pub mod inspwin;
pub mod lang;
pub mod langwin;
pub mod machwin;
pub mod mediactl;
pub mod medit;
pub mod menu;
pub mod menubar;
pub mod midicfg;
pub mod midiguard;
pub mod midibudget;
pub mod midiload;
pub mod midifront;
pub mod midilist;
pub mod midimix;
pub mod midistat;
pub mod miditype;
pub mod linemix;
pub mod mixwin;
pub mod mousein;
pub mod netsaved;
pub mod netsetup;
pub mod netwin;
pub mod ovbar;
pub mod overlay;
pub mod pace;
pub mod perf;
pub mod pngdec;
pub mod prnfont;
pub mod printpage;
pub mod prnwin;
/// 프레임 프로파일러 (P0 — 시험판 전용, 제품판은 빈 함수)
pub mod prof;
pub mod propwin;
pub mod recent;
pub mod romload;
pub mod romsets;
pub mod romsha;
pub mod screen;
pub mod scsihd;
pub mod scrhelp;
pub mod scwin;
pub mod settings;
pub mod shortcuts;
pub mod slotwin;
pub mod sndsel;
pub mod spkfx;
pub mod sndsw;
pub mod sramfile;
pub mod statewin;
pub mod status;
pub mod stfile;
// 프로그램 안에서 CPU 로 직접 그리던 3D 시험 (지금은 구운 방 그림 `room3d` 를 쓴다 — 호스트 시험으로만 남김)
pub mod msxtext;
pub mod room3d;
pub mod sysdesk;
pub mod sysview;
pub mod tapewin;
/// 부팅 타이틀 그림: 불 꺼진 방에서 옛 모니터가 켜지고 MSX 로 넘어간다 (그림 계산만)
pub mod title;
pub mod toolwin;
pub mod typecache;
pub mod typepick;
pub mod ui;
mod ui_edit;
mod ui_mix;
mod ui_net;
pub mod uifont;
pub mod usbtools;
pub mod vhdform;
pub mod vidover;
pub mod vsync;
pub mod wificard;
pub mod wifiwin;
/// 화면 위 창 `Win` (구조조정 P4 — 옛 창 번호 2~41)
pub mod win;
pub mod wnote;
