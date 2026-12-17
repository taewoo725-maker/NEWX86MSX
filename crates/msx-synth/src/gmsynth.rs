// made in Kim.T.W. 수정일 : 2026-12-12
//! 소프트웨어 General-MIDI 음원, FM 방식 — 9.0.23 `src/gmsynth.c`·`gmsynth.h`·`gmsynth_tab.h` 를 옮긴 것.
//!
//! MSX-MIDI·SFG(YM2148)·Music Module 이 보낸 MIDI 바이트를 받아 48 kHz 스테레오 소리를 만든다. 정수만 쓴다 (실수 없음), 외부 파일 없음.
//! 방식 FM: 2연산자 FM 으로 GM 128 음색(16 가족 바탕 + 프로그램마다 조금씩) + 드럼 파트(기본 채널 10) 타악기 합성.
//!
//! - [`GmSynth`] — 인스턴스 하나 (C 의 `GmSynth`): 채널 16·목소리 56(48 + 유령 8)·MIDI 해석기(실행 상태·SysEx)·GS 효과(리버브·코러스).
//! - [`Gm5`] — 인스턴스 5개 + 음량 재기용 빈 인스턴스 하나 + 공유 상태 (C 의 전역 `gi[]`·`gm_guard_hits`·`gm_rev_pct`·`gm_cho_pct`·`cal_*`).
//!   음량 맞춤(`trim`)은 인스턴스끼리 차례를 기다리는 공유 상태라 [`Gm5::render`] 가 맡는다.
//!
//! 방식 SoundFont (`gmsynth_sf.rs`, C 의 `gm_load_sf2`·`gm_load_sf2_stream`): 사용자가 넣은 .sf2 를 [`Gm5::load_sf2`] (메모리에 통째로) 또는
//! [`Gm5::load_sf2_stream`] (아주 큰 파일 — 읽기 함수 + 캐시 풀) 로 칸 0(GM 음원)·1(GS 기계)에 올리고, [`Gm5::set_sf`] 로 인스턴스가 쓸 칸을 고른다.
//! 자료는 `'static` 조각으로 준다 (C 의 "data는 계속 살아 있어야 함"). SoundFont 가 없으면 FM 으로 떨어진다.
//!
//! 옮기지 않은 것: MT-32(mt32emu), SC-55(nukedsc55) 엔진. 방식 값은 그대로 두되 이 판에서는 SoundFont 가 있으면 SoundFont,
//! 없으면 FM 으로 떨어진다 (C 가 롬이 없을 때 하는 것과 같음).

// C 를 한 줄씩 옮긴 것이라 인덱스 반복·범위 비교를 그대로 둔다
#![allow(clippy::needless_range_loop, clippy::too_many_arguments, clippy::manual_range_contains)]

#[path = "gmsynth_tab.rs"]
mod tab;

#[path = "gmsynth_sf.rs"]
mod sf;

use msx_types::SAMPLE_RATE_HZ;
pub use sf::{GM_SF_MAX, GmRdFn, SC_N, SfData};
use sf::{sf_pitch, sf_sample};
use tab::{GM_CB, GM_POW2, GM_SIN};

/// 음원 방식 (`GM_OFF..GM_SC55`). 값은 C 의 enum 과 같다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum GmMode {
    Off = 0,
    Fm = 1,
    /// SoundFont (칸에 .sf2 가 올라 있을 때만, 없으면 FM 으로 떨어짐)
    Sf2 = 2,
    /// 지원하지 않음 (SoundFont 가 있으면 SoundFont, 없으면 FM 으로 떨어짐)
    Mt32 = 3,
    /// 지원하지 않음 (SoundFont 가 있으면 SoundFont, 없으면 FM 으로 떨어짐)
    Sc55 = 4,
}

/// 인스턴스 수 (= 단자에 꽂을 수 있는 기계 수 MIDI_DEV_MAX)
pub const GM_INST_MAX: usize = 5;
/// 기계 틀(MIDI 단자 목록)이 없을 때 쓰는 소프트웨어 음원 한 대 = 마지막 인스턴스 (turbo R GT 에는 내장 MIDI 음원이 없다 — 9.0.23 의 GT 기본 음원은 지움, 2026-12-12)
pub const GM_INST_SOLO: usize = 4;

/// 출력 표본률 (= msx_types::SAMPLE_RATE_HZ — 아래 const 단언으로 묶음). i32 식은 원본 C 그대로 SR, u32·u64 식은 SAMPLE_RATE_HZ
const SR: i32 = 48000;
const _: () = assert!(SR as u32 == SAMPLE_RATE_HZ);
const MAXV: usize = 48;
const GHOST: usize = 8;
const NV: usize = MAXV + GHOST;
const A4INC: u32 = 39_370_534;
const GM_LIM: i32 = 1 << 22;
const GM_CAL_TARGET: u32 = 4000;
const CAL_N: usize = 6000;

const RV_NC: usize = 8;
const RV_NA: usize = 4;
const RV_COMB: [u16; RV_NC] = [1214, 1293, 1390, 1476, 1548, 1622, 1694, 1760];
const RV_AP: [u16; RV_NA] = [605, 480, 371, 245];
const RV_SPREAD: usize = 25;
const CH_LEN: usize = 4096;

fn gcl(x: i32, m: i32) -> i32 {
    if x > m {
        m
    } else if x < -m {
        -m
    } else {
        x
    }
}

// ---------------------------------------------------------------- 공용

fn pow2_q16(cents: i32) -> u32 {
    let oct = if cents >= 0 { cents / 1200 } else { -((-cents + 1199) / 1200) };
    let fr = cents - oct * 1200;
    let v = GM_POW2[fr as usize];
    if oct >= 0 {
        if oct > 14 { 0xFFFF_FFFF } else { v << oct }
    } else if -oct > 31 {
        0
    } else {
        v >> -oct
    }
}

fn cents_inc(c: i32) -> u32 {
    let d = (c - 6900).clamp(-9000, 6000);
    ((u64::from(A4INC) * u64::from(pow2_q16(d))) >> 16) as u32
}

fn ms_samples(ms: u32) -> u32 {
    let n = ms.wrapping_mul(SAMPLE_RATE_HZ / 1000);
    if n != 0 { n } else { 1 }
}

fn sq7(v: i32) -> i32 {
    v * v
}

/// p −500(왼쪽) ~ +500(오른쪽) → 같은 힘 Q15
fn pan_gain(p: i32) -> (i32, i32) {
    let p = p.clamp(-500, 500);
    let k = ((p + 500) * 256 / 1000) as usize;
    let l = (i32::from(GM_SIN[256 - k]) * 2).min(32767);
    let r = (i32::from(GM_SIN[k]) * 2).min(32767);
    (l, r)
}

// ---------------------------------------------------------------- FM 음색

/// GM 16 가족 바탕 (비율 ×4, 변조 지수 1/8 라디안 단위, 되먹임, 엔벌로프 ms, 서스테인 0~255)
#[derive(Clone, Copy)]
struct FmPatch {
    cr: u8,
    mr: u8,
    idx: u8,
    fb: u8,
    ca: u16,
    cd: u16,
    cs: u8,
    crl: u16,
    ma: u16,
    md: u16,
    ms: u8,
    lvl: u8,
}

const fn fp(cr: u8, mr: u8, idx: u8, fb: u8, ca: u16, cd: u16, cs: u8, crl: u16, ma: u16, md: u16, ms: u8, lvl: u8) -> FmPatch {
    FmPatch { cr, mr, idx, fb, ca, cd, cs, crl, ma, md, ms, lvl }
}

const FAM: [FmPatch; 16] = [
    fp(4, 4, 14, 2, 2, 1800, 0, 300, 1, 700, 60, 200),     // 피아노
    fp(4, 14, 16, 0, 1, 1200, 0, 500, 1, 500, 20, 190),    // 반음 타악기
    fp(4, 8, 9, 3, 8, 80, 230, 120, 8, 100, 220, 150),     // 오르간
    fp(4, 4, 18, 3, 1, 1100, 0, 200, 1, 300, 30, 200),     // 기타
    fp(4, 4, 15, 4, 2, 700, 80, 120, 1, 250, 60, 230),     // 베이스
    fp(4, 4, 9, 4, 90, 400, 210, 350, 120, 500, 170, 170), // 현악
    fp(4, 4, 7, 2, 120, 500, 210, 400, 150, 600, 150, 160), // 합주·합창
    fp(4, 4, 13, 3, 30, 300, 200, 150, 60, 300, 170, 180), // 금관
    fp(4, 8, 11, 3, 20, 300, 210, 120, 20, 300, 180, 170), // 리드
    fp(4, 4, 4, 1, 35, 200, 220, 150, 30, 200, 120, 180),  // 파이프
    fp(4, 4, 14, 4, 5, 300, 220, 100, 5, 300, 200, 160),   // 신스 리드
    fp(4, 8, 8, 3, 300, 900, 200, 700, 400, 900, 160, 150), // 신스 패드
    fp(4, 11, 12, 4, 100, 1500, 120, 900, 100, 1500, 100, 140), // 신스 효과
    fp(4, 12, 15, 2, 2, 900, 0, 300, 1, 400, 40, 190),     // 민속
    fp(4, 10, 20, 1, 1, 500, 0, 200, 1, 200, 0, 200),      // 타악기
    fp(4, 13, 30, 7, 20, 1000, 60, 400, 20, 1000, 80, 130), // 효과음
];

/// 가족 바탕을 프로그램마다 조금 바꾼 것 (C 의 `make_patches`, 컴파일 때 계산)
const fn make_patches() -> [FmPatch; 128] {
    let mut out = [FAM[0]; 128];
    let mut p = 0usize;
    while p < 128 {
        let mut q = FAM[p >> 3];
        let k = (p & 7) as i32;
        let t = q.idx as i32 + (k & 3) * 2 - 3;
        q.idx = if t > 1 { t as u8 } else { 1 };
        if k & 4 != 0 {
            q.mr = if q.mr == 4 { 8 } else { q.mr + 4 };
            q.fb = if q.fb < 6 { q.fb + 1 } else { q.fb };
        }
        match p {
            8..=14 => q.mr = if p == 11 { 16 } else { 14 },
            16..=18 => {
                q.mr = 8;
                q.idx = 6;
            }
            19 | 20 => {
                q.mr = 4;
                q.idx = 5;
                q.ca = 40;
            }
            24 | 25 => q.mr = 12,
            29 | 30 => {
                q.fb = 6;
                q.idx = 24;
                q.cd = 2000;
                q.cs = 120;
            }
            32..=34 => {
                q.mr = 4;
                q.idx = 12;
            }
            38 | 39 => {
                q.fb = 6;
                q.idx = 20;
            }
            40..=44 => q.ca = 80,
            45 => {
                q.ca = 1;
                q.cd = 400;
                q.cs = 0;
            }
            46 => {
                q.ca = 1;
                q.cd = 1500;
                q.cs = 0;
                q.mr = 8;
            }
            47 => {
                q.ca = 1;
                q.cd = 600;
                q.cs = 0;
                q.mr = 6;
                q.idx = 25;
            }
            52..=54 => {
                q.mr = 4;
                q.idx = 4;
                q.fb = 1;
            }
            55 => {
                q.ca = 1;
                q.cd = 600;
                q.cs = 0;
                q.idx = 30;
                q.fb = 7;
            }
            71 => q.mr = 8,
            73..=79 => {
                q.idx = 3;
                q.fb = 1;
            }
            80 => {
                q.mr = 8;
                q.idx = 12;
                q.fb = 6;
            }
            81 => {
                q.mr = 4;
                q.idx = 14;
                q.fb = 4;
            }
            112..=119 => q.cd = 400,
            _ => {}
        }
        out[p] = q;
        p += 1;
    }
    out
}
const PROG_PATCH: [FmPatch; 128] = make_patches();

// ---------------------------------------------------------------- 채널·목소리

#[derive(Clone, Copy)]
struct Chan {
    prog: u8,
    bank: u8,
    vol: u8,
    expr: u8,
    pan: u8,
    sustain: u8,
    modw: u8,
    rpn_l: u8,
    rpn_h: u8,
    bend: i32,
    bend_range: i32,
    rev: u8,
    cho: u8,
    nrpn_l: u8,
    nrpn_h: u8,
    use_nrpn: u8,
    vrate: u8,
    vdepth: u8,
    cutoff: u8,
    reso: u8,
    att: u8,
    dec: u8,
    rel: u8,
    level: u8,
    tune: i16,
    lph: u32,
}

impl Chan {
    const ZERO: Chan = Chan {
        prog: 0,
        bank: 0,
        vol: 0,
        expr: 0,
        pan: 0,
        sustain: 0,
        modw: 0,
        rpn_l: 0,
        rpn_h: 0,
        bend: 0,
        bend_range: 0,
        rev: 0,
        cho: 0,
        nrpn_l: 0,
        nrpn_h: 0,
        use_nrpn: 0,
        vrate: 0,
        vdepth: 0,
        cutoff: 0,
        reso: 0,
        att: 0,
        dec: 0,
        rel: 0,
        level: 0,
        tune: 0,
        lph: 0,
    };
}

#[derive(Clone, Copy)]
struct Voice {
    on: u8,
    chn: u8,
    key: u8,
    vel: u8,
    kind: u8, // 0 FM, 1 타악기, 2 SoundFont
    released: u8,
    held: u8,
    age: u32,
    fade_q: i32,
    fade_dec: i32,
    gl: i32,
    gr: i32,
    cents: i32,
    // FM
    pi: u8, // PROG_PATCH 번호
    pc: u32,
    pm: u32,
    ic: u32,
    im: u32,
    fb1: i32,
    fb2: i32,
    envc: i32,
    envm: i32,
    stc: u8,
    stm: u8,
    ac: i32,
    dc: i32,
    rc: i32,
    sc: i32,
    am_: i32,
    dm: i32,
    sm: i32,
    // 타악기
    dph: u32,
    dinc: u32,
    dinc_end: u32,
    dsw: i32,
    nz: u32,
    nprev: i32,
    tenv: i32,
    tdec: i32,
    nenv: i32,
    ndec: i32,
    hp: i32,
    // SoundFont — 표본 p 는 (smp_stream ? 풀 : 파일)[smp_base + p × 2] (C 의 `smp` 포인터 대신)
    smp_base: u32,
    smp_stream: u8,
    smp_slot: u8, // 표본을 읽는 칸
    sc_idx: u16, // 큰 파일 방식: 쓰는 캐시 칸
    pos: u32,
    frac: u32,
    inc: u32,
    end: u32,
    ls: u32,
    le: u32,
    srate: u32,
    sinc: u32, // 표본률/48000 Q16
    loop_: u8,
    est: u8, // 0 지연 1 어택 2 유지 3 디케이 4 서스테인 5 릴리스
    ecnt: u32,
    delay_n: u32,
    att_n: u32,
    hold_n: u32,
    att_inc: u32, // 32767/att_n Q15 (나눗셈 없이)
    ecb: i32,     // 감쇠 센티벨 Q8
    dec_rate: i32,
    sus_cb: i32,
    rel_rate: i32,
    eamp: i32,
    excl: i16,
    // 공통
    base: i32,
    vpan: i16,
    gsend_r: i16, // SoundFont 의 리버브·코러스 보내기 (1/1000)
    gsend_c: i16,
    dsend_r: u8,
    dsend_c: u8,
    rg: i32,
    cgl: i32,
    cgr: i32,
    // 저역 거르개 (Chamberlin SVF): 계수 Q15, 상태. f_f 0 = 끔
    f_f: i32,
    f_q: i32,
    f_lo: i32,
    f_bd: i32,
    fc_base: i32, // SoundFont 거르개 (센트·센티벨)
    q_base: i32,
}

impl Voice {
    const ZERO: Voice = Voice {
        on: 0,
        chn: 0,
        key: 0,
        vel: 0,
        kind: 0,
        released: 0,
        held: 0,
        age: 0,
        fade_q: 0,
        fade_dec: 0,
        gl: 0,
        gr: 0,
        cents: 0,
        pi: 0,
        pc: 0,
        pm: 0,
        ic: 0,
        im: 0,
        fb1: 0,
        fb2: 0,
        envc: 0,
        envm: 0,
        stc: 0,
        stm: 0,
        ac: 0,
        dc: 0,
        rc: 0,
        sc: 0,
        am_: 0,
        dm: 0,
        sm: 0,
        dph: 0,
        dinc: 0,
        dinc_end: 0,
        dsw: 0,
        nz: 0,
        nprev: 0,
        tenv: 0,
        tdec: 0,
        nenv: 0,
        ndec: 0,
        hp: 0,
        smp_base: 0,
        smp_stream: 0,
        smp_slot: 0,
        sc_idx: 0,
        pos: 0,
        frac: 0,
        inc: 0,
        end: 0,
        ls: 0,
        le: 0,
        srate: 0,
        sinc: 0,
        loop_: 0,
        est: 0,
        ecnt: 0,
        delay_n: 0,
        att_n: 0,
        hold_n: 0,
        att_inc: 0,
        ecb: 0,
        dec_rate: 0,
        sus_cb: 0,
        rel_rate: 0,
        eamp: 0,
        excl: 0,
        base: 0,
        vpan: 0,
        gsend_r: 0,
        gsend_c: 0,
        dsend_r: 0,
        dsend_c: 0,
        rg: 0,
        cgl: 0,
        cgr: 0,
        f_f: 0,
        f_q: 0,
        f_lo: 0,
        f_bd: 0,
        fc_base: 0,
        q_base: 0,
    };
}

/// 효과 (인스턴스마다): GS 리버브(Freeverb 꼴: 빗살 8 + 올패스 4, 좌우) · 코러스(흔들리는 지연, 좌우)
#[allow(dead_code)] // cmac 은 GS 값 기록용
struct GmFx {
    cb: [[[i32; 1800]; RV_NC]; 2],
    ci: [[u16; RV_NC]; 2],
    cf: [[i32; RV_NC]; 2],
    ab: [[[i32; 640]; RV_NA]; 2],
    ai: [[u16; RV_NA]; 2],
    chb: [[i32; CH_LEN]; 2],
    chw: u16,
    chph: u32,
    rfb: i32,
    rdamp: i32,
    rwet: i32,
    cwet: i32,
    cfb: i32,
    cbase: i32,
    cdep: i32,
    crev: i32,
    cinc: u32,
    rmac: u8,
    rlev: u8,
    rtime: u8,
    cmac: u8,
    clev: u8,
    cfbk: u8,
    cdly: u8,
    crate_: u8,
    cdepth: u8,
    c2r: u8,
    idle: u32,
}

impl GmFx {
    const fn new() -> GmFx {
        GmFx {
            cb: [[[0; 1800]; RV_NC]; 2],
            ci: [[0; RV_NC]; 2],
            cf: [[0; RV_NC]; 2],
            ab: [[[0; 640]; RV_NA]; 2],
            ai: [[0; RV_NA]; 2],
            chb: [[0; CH_LEN]; 2],
            chw: 0,
            chph: 0,
            rfb: 0,
            rdamp: 0,
            rwet: 0,
            cwet: 0,
            cfb: 0,
            cbase: 0,
            cdep: 0,
            crev: 0,
            cinc: 0,
            rmac: 0,
            rlev: 0,
            rtime: 0,
            cmac: 0,
            clev: 0,
            cfbk: 0,
            cdly: 0,
            crate_: 0,
            cdepth: 0,
            c2r: 0,
            idle: 0,
        }
    }

    /// 버퍼만 비움 (C `fx_flush` 의 memset 넷)
    fn flush_bufs(&mut self) {
        for a in self.cb.iter_mut() {
            for b in a.iter_mut() {
                b.fill(0);
            }
        }
        for a in self.cf.iter_mut() {
            a.fill(0);
        }
        for a in self.ab.iter_mut() {
            for b in a.iter_mut() {
                b.fill(0);
            }
        }
        for a in self.chb.iter_mut() {
            a.fill(0);
        }
    }

    /// 전부 0 (C `memset(f, 0, sizeof *f)`) — 큰 임시값을 만들지 않고 제자리에서
    fn zero(&mut self) {
        self.flush_bufs();
        for a in self.ci.iter_mut() {
            a.fill(0);
        }
        for a in self.ai.iter_mut() {
            a.fill(0);
        }
        self.chw = 0;
        self.chph = 0;
        self.rfb = 0;
        self.rdamp = 0;
        self.rwet = 0;
        self.cwet = 0;
        self.cfb = 0;
        self.cbase = 0;
        self.cdep = 0;
        self.crev = 0;
        self.cinc = 0;
        self.rmac = 0;
        self.rlev = 0;
        self.rtime = 0;
        self.cmac = 0;
        self.clev = 0;
        self.cfbk = 0;
        self.cdly = 0;
        self.crate_ = 0;
        self.cdepth = 0;
        self.c2r = 0;
        self.idle = 0;
    }
}

/// 인스턴스 하나 (단자에 꽂힌 소프트웨어 기계마다 하나). 크기가 크므로 (약 170 KiB) 스택에 만들지 말고 `static`·상자에 둘 것.
pub struct GmSynth {
    ch: [Chan; 16],
    v: [Voice; NV],
    age: u32,
    mode: GmMode,
    rs: u8,
    dat: [u8; 2],
    ndat: u8,
    need: u8,
    sysex: u8,
    sx: [u8; 16],
    sxn: usize,
    gs: u8,
    /// 쓰는 SoundFont 칸 (0 GM · 1 GS)
    sfslot: u8,
    /// 큰 파일 방식에서 샘플 캐시가 밀려날 때 이 인스턴스의 목소리를 바로 끌지 (음량 재기용 빈 인스턴스는 C 처럼 안 끔)
    sf_self_evict: bool,
    master: u8,
    drum: u16,
    lv_sum: u64,
    lv_n: u32,
    trim: u16,
    cal: u8,
    lfo_cnt: u32,
    dlev: [u8; 128],
    dpan: [u8; 128],
    dpit: [u8; 128],
    drev: [u8; 128],
    dcho: [u8; 128],
    fx: GmFx,
    /// 공간 음향 세기 % (`gm_fx_set`, C 의 전역 `gm_rev_pct`·`gm_cho_pct`·`gm_len_pct` 의 사본 — [`Gm5::fx_set`] 이 모든 인스턴스에 맞춤)
    rev_pct: i32,
    cho_pct: i32,
    len_pct: i32,
    /// 폭주 방지가 값을 묶거나 비운 횟수 (이 인스턴스 몫)
    guard_hits: u32,
}

impl Default for GmSynth {
    fn default() -> Self {
        Self::new()
    }
}

fn bend_cents(c: &Chan) -> i32 {
    c.bend * c.bend_range / 8192 + i32::from(c.tune)
}

fn vibrato(c: &Chan) -> i32 {
    let dep = i32::from(c.modw) * 50 / 127 + if c.vdepth > 64 { (i32::from(c.vdepth) - 64) * 50 / 63 } else { 0 };
    if dep != 0 { dep * i32::from(GM_SIN[((c.lph >> 22) & 1023) as usize]) / 16383 } else { 0 }
}

fn fm_pitch(x: &mut Voice, c: &Chan) {
    let cc = x.cents + bend_cents(c) + vibrato(c);
    let base = u64::from(cents_inc(cc));
    let p = &PROG_PATCH[usize::from(x.pi)];
    x.ic = ((base * u64::from(p.cr)) >> 2) as u32;
    x.im = ((base * u64::from(p.mr)) >> 2) as u32;
}

fn vel_base(vel: i32) -> i32 {
    (32767i64 * i64::from(sq7(vel)) / 16129) as i32
}

/// 목소리 이득을 채널 값(음량·표현·파트 레벨·좌우·보내기)으로 다시 셈
fn voice_gains(x: &mut Voice, c: &Chan) {
    let g = (i64::from(x.base) * i64::from(sq7(i32::from(c.vol))) / 16129 * i64::from(sq7(i32::from(c.expr))) / 16129 * i64::from(sq7(i32::from(c.level))) / 16129) as i32;
    let (l, r) = pan_gain(i32::from(x.vpan) + (i32::from(c.pan) - 64) * 500 / 64);
    x.gl = ((i64::from(g) * i64::from(l)) >> 15) as i32;
    x.gr = ((i64::from(g) * i64::from(r)) >> 15) as i32;
    let mut sr_ = i32::from(c.rev) * 1000 / 127 + i32::from(x.gsend_r);
    let mut sc_ = i32::from(c.cho) * 1000 / 127 + i32::from(x.gsend_c);
    if sr_ > 1000 {
        sr_ = 1000;
    }
    if sc_ > 1000 {
        sc_ = 1000;
    }
    sr_ = sr_ * i32::from(x.dsend_r) / 127;
    sc_ = sc_ * i32::from(x.dsend_c) / 127;
    x.rg = (i64::from(g) * i64::from(sr_) / 1000) as i32;
    x.cgl = (i64::from(x.gl) * i64::from(sc_) / 1000) as i32;
    x.cgr = (i64::from(x.gr) * i64::from(sc_) / 1000) as i32;
}

/// base = 채널 값 빼고 이득
fn set_pan(x: &mut Voice, c: &Chan, p: i32, base: i32) {
    x.base = base;
    x.vpan = p as i16;
    if x.dsend_r == 0 && x.dsend_c == 0 {
        x.dsend_r = 127;
        x.dsend_c = 127;
    }
    voice_gains(x, c);
}

// ---------------------------------------------------------------- 표본 만들기

fn fm_sample(x: &mut Voice) -> i32 {
    let p = &PROG_PATCH[usize::from(x.pi)];
    match x.stc {
        0 => {
            x.envc += x.ac;
            if x.envc >= 65536 {
                x.envc = 65536;
                x.stc = 1;
            }
        }
        1 => {
            x.envc -= ((i64::from(x.envc - x.sc) * i64::from(x.dc)) >> 16) as i32 + 1;
            if x.envc <= x.sc {
                x.envc = x.sc;
                x.stc = 2;
            }
        }
        2 => {}
        _ => {
            x.envc -= ((i64::from(x.envc) * i64::from(x.rc)) >> 16) as i32 + 1;
            if x.envc <= 16 {
                x.on = 0;
                return 0;
            }
        }
    }
    match x.stm {
        0 => {
            x.envm += x.am_;
            if x.envm >= 65536 {
                x.envm = 65536;
                x.stm = 1;
            }
        }
        1 => {
            x.envm -= ((i64::from(x.envm - x.sm) * i64::from(x.dm)) >> 16) as i32;
            if x.envm <= x.sm {
                x.envm = x.sm;
                x.stm = 2;
            }
        }
        2 => {}
        _ => {
            x.envm -= ((i64::from(x.envm) * i64::from(x.rc)) >> 16) as i32;
            if x.envm < 0 {
                x.envm = 0;
            }
        }
    }
    if p.cs == 0 && x.stc == 2 && x.envc < 16 {
        x.on = 0;
        return 0;
    }
    let fbv: i32 = if p.fb != 0 { (x.fb1 + x.fb2) >> (12 - u32::from(p.fb)) } else { 0 };
    x.pm = x.pm.wrapping_add(x.im);
    let mo = i32::from(GM_SIN[(((x.pm >> 22).wrapping_add(fbv as u32)) & 1023) as usize]);
    x.fb2 = x.fb1;
    x.fb1 = mo;
    let modv = (((i64::from(mo) * i64::from(x.envm)) >> 16) as i32 * i32::from(p.idx)) >> 9;
    x.pc = x.pc.wrapping_add(x.ic);
    let car = i32::from(GM_SIN[(((x.pc >> 22).wrapping_add(modv as u32)) & 1023) as usize]);
    ((i64::from(car) * i64::from(x.envc)) >> 16) as i32
}

fn drum_sample(x: &mut Voice) -> i32 {
    let mut out = 0i32;
    if x.tenv > 64 {
        x.dph = x.dph.wrapping_add(x.dinc);
        if x.dsw != 0 && x.dinc > x.dinc_end {
            let d = x.dinc - x.dinc_end;
            x.dinc -= if (x.dsw as u32) < d { x.dsw as u32 } else { d };
        }
        out += (i32::from(GM_SIN[(x.dph >> 22) as usize]) * (x.tenv >> 8)) >> 8;
        x.tenv -= ((i64::from(x.tenv) * i64::from(x.tdec)) >> 16) as i32 + 1;
    }
    if x.nenv > 64 {
        x.nz = x.nz.wrapping_mul(1_103_515_245).wrapping_add(12345);
        let n = (x.nz >> 17) as i32 - 16384;
        let mut h = if x.hp != 0 { n - x.nprev } else { n };
        if x.hp == 2 {
            h = n - x.nprev - (x.nprev >> 1);
        }
        x.nprev = n;
        if x.hp != 0 {
            h >>= 1;
        }
        out += (h * (x.nenv >> 8)) >> 8;
        x.nenv -= ((i64::from(x.nenv) * i64::from(x.ndec)) >> 16) as i32 + 1;
    }
    if x.tenv <= 64 && x.nenv <= 64 {
        x.on = 0;
    }
    out
}

fn isqrt64(mut x: u64) -> u32 {
    let mut r = 0u64;
    let mut b = 1u64 << 62;
    while b > x {
        b >>= 2;
    }
    while b != 0 {
        if x >= r + b {
            x -= r + b;
            r = (r >> 1) + b;
        } else {
            r >>= 1;
        }
        b >>= 2;
    }
    r as u32
}

impl GmSynth {
    /// 처음 상태 (C 의 정적 초기값): 방식 꺼짐, 마스터 음량 127, 드럼 = 채널 10, 음량 맞춤 192 (아직 안 잼). `reset` 이나 `set_mode` 전까지 채널 값은 0.
    pub const fn new() -> GmSynth {
        Self::make(true)
    }

    /// 음량 재기용 빈 인스턴스는 `self_evict` = false
    const fn make(self_evict: bool) -> GmSynth {
        GmSynth {
            ch: [Chan::ZERO; 16],
            v: [Voice::ZERO; NV],
            age: 0,
            mode: GmMode::Off,
            rs: 0,
            dat: [0; 2],
            ndat: 0,
            need: 0,
            sysex: 0,
            sx: [0; 16],
            sxn: 0,
            gs: 0,
            sfslot: 0,
            sf_self_evict: self_evict,
            master: 127,
            drum: 1 << 9,
            lv_sum: 0,
            lv_n: 0,
            trim: 192,
            cal: 0,
            lfo_cnt: 0,
            dlev: [0; 128],
            dpan: [0; 128],
            dpit: [0; 128],
            drev: [0; 128],
            dcho: [0; 128],
            fx: GmFx::new(),
            rev_pct: 100,
            cho_pct: 100,
            len_pct: 100,
            guard_hits: 0,
        }
    }

    // ------------------------------------------------------------ 효과

    /// GS 값 → 계수
    fn fx_params(&mut self) {
        const ROOM: [u8; 8] = [50, 60, 70, 80, 88, 75, 45, 45];
        const DAMP: [u8; 8] = [60, 50, 50, 40, 30, 10, 50, 50];
        let len_pct = self.len_pct;
        let f = &mut self.fx;
        let m = usize::from(f.rmac & 7);
        let mut rt = i32::from(f.rtime) * len_pct / 100;
        if rt > 127 {
            rt = 127;
        }
        let mut r = i32::from(ROOM[m]) * (64 + rt) / 128;
        if r > 99 {
            r = 99;
        }
        f.rfb = 22938 + 9175 * r / 100;
        if f.rfb > 32440 {
            f.rfb = 32440;
        }
        f.rdamp = 13107 * i32::from(DAMP[m]) / 100;
        f.rwet = i32::from(f.rlev) * 516;
        f.cwet = i32::from(f.clev) * 400;
        f.cfb = i32::from(f.cfbk) * 128;
        f.crev = i32::from(f.c2r) * 258;
        f.cbase = (SR / 1000) * (4 * 256 + i32::from(f.cdly) * 26);
        f.cdep = (SR / 1000) * i32::from(f.cdepth) * 26;
        if f.cbase + f.cdep > ((CH_LEN as i32) - 4) << 8 {
            f.cdep = (((CH_LEN as i32) - 4) << 8) - f.cbase;
        }
        let cr = if f.crate_ != 0 { u64::from(f.crate_) } else { 1 };
        f.cinc = (cr * 122 * 4_294_967u64 / 1000 / u64::from(SAMPLE_RATE_HZ) * 1000) as u32;
    }

    fn fx_reset(&mut self) {
        self.fx.zero();
        let f = &mut self.fx;
        f.rmac = 4;
        f.rlev = 40;
        f.rtime = 64;
        f.cmac = 2;
        f.clev = 64;
        f.cfbk = 8;
        f.cdly = 80;
        f.crate_ = 3;
        f.cdepth = 19;
        f.c2r = 0;
        self.fx_params();
    }

    /// GS 코러스 매크로 0~7
    fn fx_macro_chorus(&mut self, m: i32) {
        const FB: [u8; 8] = [0, 5, 8, 16, 64, 112, 0, 80];
        const DL: [u8; 8] = [112, 80, 80, 64, 127, 127, 127, 127];
        const RT: [u8; 8] = [3, 9, 3, 9, 2, 1, 0, 0];
        const DP: [u8; 8] = [5, 19, 19, 16, 24, 5, 127, 127];
        let m = (m & 7) as usize;
        let f = &mut self.fx;
        f.cmac = m as u8;
        f.cfbk = FB[m];
        f.cdly = DL[m];
        f.crate_ = RT[m];
        f.cdepth = if m >= 6 { 0 } else { DP[m] };
        self.fx_params();
    }

    /// 표본 하나: 리버브 입력(모노)·코러스 입력(좌우) → 효과 출력
    fn fx_run(&mut self, rin: i32, cl: i32, cr: i32) -> (i32, i32) {
        let mut rin = gcl(rin, GM_LIM);
        let cl = gcl(cl, GM_LIM);
        let cr = gcl(cr, GM_LIM);
        let f = &mut self.fx;
        if rin == 0 && cl == 0 && cr == 0 {
            if f.idle > SAMPLE_RATE_HZ * 8 {
                return (0, 0);
            }
            f.idle += 1;
        } else {
            f.idle = 0;
        }
        let mut col = 0i32;
        let mut cor = 0i32;
        if f.clev != 0 {
            f.chph = f.chph.wrapping_add(f.cinc);
            let ph = f.chph;
            for s2 in 0..2usize {
                let p2 = ph.wrapping_add(if s2 == 1 { 0x4000_0000 } else { 0 });
                let mut tri = (p2 >> 16) as i32;
                tri = if tri < 32768 { tri } else { 65535 - tri };
                let d = f.cbase + ((i64::from(f.cdep) * i64::from(tri)) >> 15) as i32;
                let di = d >> 8;
                let fr = d & 255;
                let mask = CH_LEN as i32 - 1;
                let a = f.chb[s2][((i32::from(f.chw) - di) & mask) as usize];
                let b = f.chb[s2][((i32::from(f.chw) - di - 1) & mask) as usize];
                let y = a + ((i64::from(b - a) * i64::from(fr)) >> 8) as i32;
                let w = (if s2 == 1 { cr } else { cl }) + ((i64::from(y) * i64::from(f.cfb)) >> 15) as i32;
                f.chb[s2][usize::from(f.chw)] = gcl(w, GM_LIM << 2);
                if s2 == 1 {
                    cor = y;
                } else {
                    col = y;
                }
            }
            f.chw = (f.chw + 1) & (CH_LEN as u16 - 1);
            rin += ((i64::from(col + cor) * i64::from(f.crev)) >> 16) as i32;
            col = ((i64::from(col) * i64::from(f.cwet)) >> 15) as i32;
            cor = ((i64::from(cor) * i64::from(f.cwet)) >> 15) as i32;
        }
        let mut rl = 0i32;
        let mut rr = 0i32;
        if f.rlev != 0 {
            let inp = ((i64::from(rin) * 492) >> 15) as i32;
            for s2 in 0..2usize {
                let mut acc = 0i32;
                for k in 0..RV_NC {
                    let len = usize::from(RV_COMB[k]) + if s2 == 1 { RV_SPREAD } else { 0 };
                    let ix = usize::from(f.ci[s2][k]);
                    let y = f.cb[s2][k][ix];
                    f.cf[s2][k] = ((i64::from(y) * i64::from(32768 - f.rdamp) + i64::from(f.cf[s2][k]) * i64::from(f.rdamp)) >> 15) as i32;
                    let w = inp + ((i64::from(f.cf[s2][k]) * i64::from(f.rfb)) >> 15) as i32;
                    f.cb[s2][k][ix] = gcl(w, GM_LIM << 2);
                    let nx = ix + 1;
                    f.ci[s2][k] = if nx >= len { 0 } else { nx as u16 };
                    acc += y;
                }
                for k in 0..RV_NA {
                    let len = usize::from(RV_AP[k]) + if s2 == 1 { RV_SPREAD } else { 0 };
                    let ix = usize::from(f.ai[s2][k]);
                    let b = f.ab[s2][k][ix];
                    let w = acc + (b >> 1);
                    f.ab[s2][k][ix] = gcl(w, GM_LIM << 2);
                    acc = b - acc;
                    let nx = ix + 1;
                    f.ai[s2][k] = if nx >= len { 0 } else { nx as u16 };
                }
                if s2 == 1 {
                    rr = acc;
                } else {
                    rl = acc;
                }
            }
            rl = ((i64::from(rl) * i64::from(f.rwet)) >> 15) as i32;
            rr = ((i64::from(rr) * i64::from(f.rwet)) >> 15) as i32;
        }
        let ol = col + rl;
        let orr = cor + rr;
        if ol > GM_LIM || ol < -GM_LIM || orr > GM_LIM || orr < -GM_LIM {
            f.flush_bufs();
            self.guard_hits = self.guard_hits.wrapping_add(1);
            return (0, 0);
        }
        (ol, orr)
    }

    // ------------------------------------------------------------ 목소리 고르기·켜기

    fn alloc_voice(&mut self) -> usize {
        for i in 0..MAXV {
            if self.v[i].on == 0 {
                return i;
            }
        }
        let mut best: Option<usize> = None;
        for i in 0..MAXV {
            if self.v[i].released != 0 && best.is_none_or(|b| self.v[i].age < self.v[b].age) {
                best = Some(i);
            }
        }
        if best.is_none() {
            for i in 0..MAXV {
                if best.is_none_or(|b| self.v[i].age < self.v[b].age) {
                    best = Some(i);
                }
            }
        }
        let b = best.unwrap_or(0);
        if self.v[b].on != 0 {
            // 소리 나는 목소리를 뺏을 땐 유령으로 옮겨 4 ms 동안 줄임 (바로 끊으면 '틱')
            for g in MAXV..NV {
                if self.v[g].on == 0 {
                    let mut gv = self.v[b];
                    gv.chn = 255;
                    gv.key = 255;
                    gv.released = 1;
                    gv.held = 0;
                    gv.fade_q = 32767;
                    gv.fade_dec = 32768 * 1000 / (SR * 4);
                    self.v[g] = gv;
                    break;
                }
            }
        }
        b
    }

    fn chan_gains(&mut self, c: usize) {
        for i in 0..MAXV {
            if self.v[i].on != 0 && usize::from(self.v[i].chn) == c {
                voice_gains(&mut self.v[i], &self.ch[c]);
            }
        }
    }

    fn fm_note_on(&mut self, c: usize, key: i32, vel: i32) {
        let xi = self.alloc_voice();
        let mut x = Voice::ZERO;
        self.age = self.age.wrapping_add(1);
        x.on = 1;
        x.chn = c as u8;
        x.key = key as u8;
        x.vel = vel as u8;
        x.kind = 0;
        x.age = self.age;
        x.pi = self.ch[c].prog & 127;
        x.cents = key * 100;
        fm_pitch(&mut x, &self.ch[c]);
        let p = &PROG_PATCH[usize::from(x.pi)];
        x.ac = 65536 / ms_samples(if p.ca != 0 { u32::from(p.ca) } else { 1 }) as i32 + 1;
        x.dc = 65536 / ms_samples(u32::from(p.cd) / 3 + 1) as i32 + 1;
        x.rc = 65536 / ms_samples(u32::from(p.crl) / 3 + 1) as i32 + 1;
        x.sc = i32::from(p.cs) * 257;
        x.am_ = 65536 / ms_samples(if p.ma != 0 { u32::from(p.ma) } else { 1 }) as i32 + 1;
        x.dm = 65536 / ms_samples(u32::from(p.md) / 3 + 1) as i32 + 1;
        x.sm = i32::from(p.ms) * 257;
        set_pan(&mut x, &self.ch[c], 0, vel_base(vel) * i32::from(p.lvl) / 255);
        self.v[xi] = x;
    }

    /// 타악기: 사인 음높이 미끄럼 + 잡음
    #[allow(unused_assignments)] // C 처럼 기본값을 먼저 두고 악기마다 덮어씀
    fn drum_on(&mut self, c: usize, key: i32, vel: i32) {
        let xi = self.alloc_voice();
        let mut x = Voice::ZERO;
        self.age = self.age.wrapping_add(1);
        x.on = 1;
        x.chn = c as u8;
        x.key = key as u8;
        x.vel = vel as u8;
        x.kind = 1;
        x.age = self.age;
        x.nz = 0x12345u32.wrapping_add((key as u32).wrapping_mul(7919));
        let (mut f0, mut f1, mut sweep, mut td, mut nd, mut nl, mut tl, mut hp, mut pan) = (200i32, 200i32, 30i32, 150i32, 60i32, 60i32, 200i32, 0i32, 0i32);
        match key {
            35 | 36 => {
                f0 = 160;
                f1 = 45;
                sweep = 50;
                td = 350;
                nd = 8;
                nl = 60;
                tl = 255;
            }
            37 => {
                f0 = 900;
                f1 = 700;
                sweep = 5;
                td = 40;
                nd = 30;
                nl = 120;
                tl = 120;
                hp = 1;
            }
            38 | 40 => {
                f0 = 240;
                f1 = 180;
                sweep = 15;
                td = 120;
                nd = 200;
                nl = 210;
                tl = 150;
                hp = 1;
            }
            39 => {
                tl = 0;
                nd = 140;
                nl = 220;
                hp = 1;
            }
            41 | 43 | 45 | 47 | 48 | 50 => {
                f0 = 70 + (key - 41) * 18;
                f1 = f0 * 3 / 4;
                sweep = 120;
                td = 380;
                nd = 20;
                nl = 40;
                tl = 230;
                pan = (key - 45) * 60;
            }
            42 => {
                tl = 0;
                nd = 45;
                nl = 170;
                hp = 2;
                pan = 150;
            }
            44 => {
                tl = 0;
                nd = 70;
                nl = 150;
                hp = 2;
                pan = 150;
            }
            46 => {
                tl = 0;
                nd = 450;
                nl = 160;
                hp = 2;
                pan = 150;
            }
            49 | 57 => {
                tl = 0;
                nd = 1400;
                nl = 170;
                hp = 2;
                pan = if key == 49 { -200 } else { 200 };
            }
            51 | 59 => {
                f0 = 3200;
                f1 = 3200;
                td = 600;
                tl = 40;
                nd = 700;
                nl = 110;
                hp = 2;
                pan = -150;
            }
            52 => {
                tl = 0;
                nd = 1000;
                nl = 180;
                hp = 1;
            }
            53 => {
                f0 = 950;
                f1 = 950;
                td = 500;
                tl = 140;
                nd = 300;
                nl = 60;
                hp = 2;
            }
            54 => {
                tl = 0;
                nd = 160;
                nl = 150;
                hp = 2;
                pan = 200;
            }
            55 => {
                tl = 0;
                nd = 700;
                nl = 160;
                hp = 2;
            }
            56 => {
                f0 = 560;
                f1 = 560;
                td = 220;
                tl = 180;
                nd = 10;
                nl = 20;
            }
            75 => {
                f0 = 2500;
                f1 = 2500;
                td = 60;
                tl = 200;
                nd = 5;
                nl = 10;
            }
            76 | 77 => {
                f0 = if key == 76 { 1300 } else { 1000 };
                f1 = f0;
                td = 80;
                tl = 200;
                nd = 10;
                nl = 30;
            }
            80 | 81 => {
                f0 = 5000;
                f1 = 5000;
                td = if key == 80 { 80 } else { 600 };
                tl = 120;
                nd = 5;
                nl = 10;
            }
            _ => {
                f0 = 120 + key * 12;
                f1 = f0 * 4 / 5;
                td = 150;
                nd = 80;
                nl = 90;
                tl = 150;
                hp = 1;
            }
        }
        let kk = (key & 127) as usize;
        if self.dpit[kk] != 64 {
            let m = u64::from(pow2_q16((i32::from(self.dpit[kk]) - 64) * 100));
            f0 = ((f0 as u64 * m) >> 16) as i32;
            f1 = ((f1 as u64 * m) >> 16) as i32;
        }
        x.dinc = ((f0 as u64) * 0x1_0000_0000u64 / u64::from(SAMPLE_RATE_HZ)) as u32;
        x.dinc_end = ((f1 as u64) * 0x1_0000_0000u64 / u64::from(SAMPLE_RATE_HZ)) as u32;
        x.dsw = (x.dinc.wrapping_sub(x.dinc_end) / ms_samples(sweep as u32)) as i32;
        if f0 <= f1 {
            x.dsw = 0;
        }
        x.tenv = tl * 256;
        x.tdec = 65536 / ms_samples(td as u32 / 3 + 1) as i32 + 1;
        x.nenv = nl * 256;
        x.ndec = 65536 / ms_samples(nd as u32 / 3 + 1) as i32 + 1;
        x.hp = hp;
        x.dsend_r = self.drev[kk];
        x.dsend_c = self.dcho[kk];
        if x.dsend_r == 0 && x.dsend_c == 0 {
            x.dsend_r = 1;
        }
        if self.dpan[kk] != 64 {
            pan = if self.dpan[kk] != 0 { (i32::from(self.dpan[kk]) - 64) * 500 / 63 } else { (x.nz % 1001) as i32 - 500 };
        }
        let base = (i64::from(vel_base(vel)) * i64::from(sq7(i32::from(self.dlev[kk]))) / 16129) as i32;
        set_pan(&mut x, &self.ch[c], pan, base);
        x.released = 1; // 타악기는 놓기를 기다리지 않음
        self.v[xi] = x;
        if key == 42 || key == 44 || key == 46 {
            // 하이햇은 서로 끊음
            for i in 0..MAXV {
                let y = &mut self.v[i];
                if i != xi && y.on != 0 && y.kind == 1 && usize::from(y.chn) == c && (y.key == 42 || y.key == 44 || y.key == 46) {
                    y.nenv >>= 4;
                    y.tenv >>= 4;
                }
            }
        }
    }

    fn note_off(&mut self, c: usize, key: i32) {
        for i in 0..MAXV {
            let x = &mut self.v[i];
            if x.on == 0 || usize::from(x.chn) != c || i32::from(x.key) != key || x.released != 0 || x.kind == 1 {
                continue;
            }
            if self.ch[c].sustain != 0 {
                x.held = 1;
                continue;
            }
            x.released = 1;
            if x.kind == 0 {
                x.stc = 3;
                x.stm = 3;
            } else if x.kind == 2 {
                if x.est == 1 {
                    // 어택 중: 지금 크기를 센티벨로
                    let a = if x.att_n != 0 { x.eamp >> 15 } else { 32767 };
                    let mut cb = 0usize;
                    while cb < 1440 && i32::from(GM_CB[cb]) > a {
                        cb += 1;
                    }
                    x.ecb = (cb as i32) << 8;
                }
                x.est = 5;
            }
        }
    }

    fn note_on(&mut self, c: usize, key: i32, vel: i32, sf: Option<&mut SfData>) {
        if vel == 0 {
            self.note_off(c, key);
            return;
        }
        // 같은 음이 울리고 있으면 놓음 (다시 치기)
        for i in 0..MAXV {
            let x = &self.v[i];
            if x.on != 0 && usize::from(x.chn) == c && i32::from(x.key) == key && x.released == 0 && x.kind != 1 {
                let s = self.ch[c].sustain;
                self.ch[c].sustain = 0;
                self.note_off(c, key);
                self.ch[c].sustain = s;
                break;
            }
        }
        if self.mode == GmMode::Sf2
            && let Some(sf) = sf
            && sf.is_loaded()
        {
            self.sf_note_on(sf, c, key, vel);
        } else if (self.drum >> c) & 1 != 0 {
            self.drum_on(c, key, vel);
        } else {
            self.fm_note_on(c, key, vel);
        }
    }

    /// c < 0 은 모든 채널
    fn all_off(&mut self, c: i32, hard: bool) {
        for i in 0..MAXV {
            if self.v[i].on != 0 && (c < 0 || i32::from(self.v[i].chn) == c) {
                if hard {
                    self.v[i].on = 0;
                } else {
                    let k = i32::from(self.v[i].key);
                    self.v[i].held = 0;
                    let chn = usize::from(self.v[i].chn);
                    let s = self.ch[chn].sustain;
                    self.ch[chn].sustain = 0;
                    self.note_off(chn, k);
                    self.ch[chn].sustain = s;
                }
            }
        }
    }

    fn reset_chan(&mut self, c: usize) {
        let k = &mut self.ch[c];
        k.vol = 100;
        k.expr = 127;
        k.pan = 64;
        k.sustain = 0;
        k.modw = 0;
        k.bend = 0;
        k.bend_range = 200;
        k.rpn_l = 127;
        k.rpn_h = 127;
        k.nrpn_l = 127;
        k.nrpn_h = 127;
        k.use_nrpn = 0;
        k.rev = 28;
        k.cho = 0;
        k.vrate = 64;
        k.vdepth = 64;
        k.cutoff = 64;
        k.reso = 64;
        k.att = 64;
        k.dec = 64;
        k.rel = 64;
    }

    fn reset_part(&mut self, c: usize) {
        self.reset_chan(c);
        self.ch[c].level = 127;
        self.ch[c].tune = 0;
    }

    /// 모든 음 끄고 채널 초기값 (C `gm_reset`)
    pub fn reset(&mut self) {
        self.v.fill(Voice::ZERO);
        for c in 0..16 {
            self.reset_part(c);
            self.ch[c].prog = 0;
            self.ch[c].bank = 0;
        }
        self.rs = 0;
        self.ndat = 0;
        self.need = 0;
        self.sysex = 0;
        self.sxn = 0;
        self.drum = 1 << 9;
        self.master = 127;
        self.dlev.fill(127);
        self.dpan.fill(64);
        self.dpit.fill(64);
        self.drev.fill(127);
        self.dcho.fill(127);
        self.fx_reset();
    }

    /// `sf_ok` = 이 인스턴스의 칸에 SoundFont 가 올라 있음. MT-32·SC-55 도 롬이 없어 SoundFont(없으면 FM)로 떨어진다.
    fn set_mode_sf(&mut self, m: GmMode, sf_ok: bool) {
        let m = match m {
            GmMode::Off => GmMode::Off,
            GmMode::Fm => GmMode::Fm,
            _ if sf_ok => GmMode::Sf2,
            _ => GmMode::Fm,
        };
        if m != self.mode {
            self.mode = m;
            self.cal = 0;
            self.lv_sum = 0;
            self.lv_n = 0;
            self.reset();
        }
    }

    /// GS 기계 여부 (리듬 파트·파트 설정 SysEx 를 받음). C 의 `gmi_set_sf(i, 0, gs)` — 바뀌면 음량을 다시 재고 `reset`.
    pub fn set_gs(&mut self, gs: bool) {
        self.set_sf(0, gs);
    }

    /// C 의 `gmi_set_sf(i, slot, gs)`: 쓸 SoundFont 칸(범위 밖은 0)과 GS 기계 여부. 바뀌면 음량을 다시 재고 `reset`.
    pub fn set_sf(&mut self, slot: usize, gs: bool) {
        let ns = if slot < GM_SF_MAX { slot as u8 } else { 0 };
        if self.sfslot != ns || self.gs != u8::from(gs) {
            self.sfslot = ns;
            self.gs = u8::from(gs);
            self.cal = 0;
            self.reset();
        }
    }

    fn retune(&mut self, c: usize) {
        for i in 0..MAXV {
            if self.v[i].on == 0 || usize::from(self.v[i].chn) != c {
                continue;
            }
            if self.v[i].kind == 0 {
                fm_pitch(&mut self.v[i], &self.ch[c]);
            } else if self.v[i].kind == 2 {
                sf_pitch(&mut self.v[i], &self.ch[c]);
            }
        }
    }

    /// GS NRPN — 파트(01 xx)·드럼 악기(18·1A·1C·1D·1E rr)
    fn nrpn(&mut self, c: usize, h: i32, l: i32, val: i32) {
        if h == 0x01 {
            match l {
                0x08 => self.ch[c].vrate = val as u8,
                0x09 => self.ch[c].vdepth = val as u8,
                0x20 => {
                    self.ch[c].cutoff = val as u8;
                    self.refilter(c);
                }
                0x21 => {
                    self.ch[c].reso = val as u8;
                    self.refilter(c);
                }
                0x63 => self.ch[c].att = val as u8,
                0x64 => self.ch[c].dec = val as u8,
                0x66 => self.ch[c].rel = val as u8,
                _ => {}
            }
            return;
        }
        if (self.drum >> c) & 1 == 0 && h != 0x18 && h != 0x1A && h != 0x1C && h != 0x1D && h != 0x1E {
            return;
        }
        let l = (l & 127) as usize;
        match h {
            0x18 => self.dpit[l] = val as u8,
            0x1A => self.dlev[l] = val as u8,
            0x1C => self.dpan[l] = val as u8,
            0x1D => self.drev[l] = val as u8,
            0x1E => self.dcho[l] = val as u8,
            _ => {}
        }
    }

    fn control(&mut self, c: usize, n: i32, val: i32) {
        match n {
            0 => self.ch[c].bank = val as u8,
            1 => {
                self.ch[c].modw = val as u8;
                if val == 0 {
                    self.retune(c);
                }
            }
            6 => {
                let k = &mut self.ch[c];
                if k.use_nrpn != 0 {
                    let (h, l) = (i32::from(k.nrpn_h), i32::from(k.nrpn_l));
                    self.nrpn(c, h, l, val);
                    return;
                }
                if k.rpn_h == 0 && k.rpn_l == 0 {
                    k.bend_range = val * 100;
                } else if k.rpn_h == 0 && k.rpn_l == 2 {
                    k.tune = (i32::from(k.tune) % 100 + (val - 64) * 100) as i16;
                    self.retune(c);
                } else if k.rpn_h == 0 && k.rpn_l == 1 {
                    k.tune = (i32::from(k.tune) / 100 * 100 + (val - 64) * 100 / 64) as i16;
                    self.retune(c);
                }
            }
            38 => {
                let k = &mut self.ch[c];
                if k.use_nrpn == 0 && k.rpn_h == 0 && k.rpn_l == 0 {
                    k.bend_range = k.bend_range / 100 * 100 + val;
                }
            }
            7 => {
                self.ch[c].vol = val as u8;
                self.chan_gains(c);
            }
            10 => {
                self.ch[c].pan = val as u8;
                self.chan_gains(c);
            }
            11 => {
                self.ch[c].expr = val as u8;
                self.chan_gains(c);
            }
            91 => {
                self.ch[c].rev = val as u8;
                self.chan_gains(c);
            }
            93 => {
                self.ch[c].cho = val as u8;
                self.chan_gains(c);
            }
            98 => {
                self.ch[c].nrpn_l = val as u8;
                self.ch[c].use_nrpn = 1;
            }
            99 => {
                self.ch[c].nrpn_h = val as u8;
                self.ch[c].use_nrpn = 1;
            }
            64 => {
                self.ch[c].sustain = u8::from(val >= 64);
                if self.ch[c].sustain == 0 {
                    for i in 0..MAXV {
                        if self.v[i].on != 0 && usize::from(self.v[i].chn) == c && self.v[i].held != 0 {
                            self.v[i].held = 0;
                            let key = i32::from(self.v[i].key);
                            self.note_off(c, key);
                        }
                    }
                }
            }
            100 => {
                self.ch[c].rpn_l = val as u8;
                self.ch[c].use_nrpn = 0;
            }
            101 => {
                self.ch[c].rpn_h = val as u8;
                self.ch[c].use_nrpn = 0;
            }
            120 => self.all_off(c as i32, true),
            121 => {
                self.reset_chan(c);
                self.retune(c);
            }
            123..=127 => self.all_off(c as i32, false),
            _ => {}
        }
    }

    fn message(&mut self, st: u8, a: u8, b: u8, sf: Option<&mut SfData>) {
        let c = usize::from(st & 15);
        match st & 0xF0 {
            0x80 => self.note_off(c, i32::from(a)),
            0x90 => self.note_on(c, i32::from(a), i32::from(b), sf),
            0xB0 => self.control(c, i32::from(a), i32::from(b)),
            0xC0 => self.ch[c].prog = a,
            0xE0 => {
                self.ch[c].bend = (i32::from(a) | i32::from(b) << 7) - 8192;
                self.retune(c);
            }
            _ => {}
        }
    }

    /// 끝난 SysEx (`sx[..sxn]`) 해석
    fn sysex_done(&mut self) {
        let sx = self.sx;
        let sxn = self.sxn;
        if (sxn >= 4 && sx[0] == 0x7E && sx[2] == 0x09 && sx[3] == 0x01) || (sxn >= 8 && sx[0] == 0x41 && sx[3] == 0x12 && sx[4] == 0x40 && sx[5] == 0x00 && sx[6] == 0x7F) {
            // GM 켜기 F0 7E 7F 09 01 F7, GS 리셋 F0 41 10 42 12 40 00 7F 00 41 F7
            self.reset();
        } else if sxn >= 6 && sx[0] == 0x7F && sx[2] == 0x04 && sx[3] == 0x01 {
            self.master = sx[5] & 0x7F; // 유니버설 마스터 음량 F0 7F id 04 01 ll mm F7
        } else if sxn >= 8 && sx[0] == 0x41 && sx[2] == 0x42 && sx[3] == 0x12 && sx[4] == 0x40 {
            // Roland GS DT1 (주소 40 xx yy)
            if sx[5] == 0x00 && sx[6] == 0x04 {
                self.master = sx[7] & 0x7F;
            } else if sx[5] == 0x00 && sx[6] == 0x05 {
                for c in 0..16 {
                    self.ch[c].tune = ((i32::from(sx[7]) - 64) * 100) as i16;
                    self.retune(c);
                }
            } else if sx[5] == 0x01 && (0x30..=0x3F).contains(&sx[6]) {
                let val = sx[7] & 0x7F;
                match sx[6] {
                    0x30 => {
                        self.fx.rmac = val & 7;
                        self.fx.rtime = 64;
                    }
                    0x33 => self.fx.rlev = val,
                    0x34 => self.fx.rtime = val,
                    0x38 => self.fx_macro_chorus(i32::from(val)),
                    0x3A => self.fx.clev = val,
                    0x3B => self.fx.cfbk = val,
                    0x3C => self.fx.cdly = val,
                    0x3D => self.fx.crate_ = val,
                    0x3E => self.fx.cdepth = val,
                    0x3F => self.fx.c2r = val,
                    _ => {}
                }
                self.fx_params();
            } else if self.gs != 0 && (sx[5] & 0xF0) == 0x10 && sx[6] != 0x15 {
                // 파트 설정 40 1x yy
                let part = usize::from(sx[5] & 0x0F);
                let c = if part == 0 {
                    9
                } else if part <= 9 {
                    part - 1
                } else {
                    part
                };
                let val = sx[7] & 0x7F;
                match sx[6] {
                    0x00 => {
                        self.ch[c].bank = val;
                        if sxn >= 10 {
                            self.ch[c].prog = sx[8] & 0x7F;
                        }
                    }
                    0x16 => {
                        let k = &mut self.ch[c];
                        k.tune = (i32::from(k.tune) % 100 + (i32::from(val) - 64) * 100) as i16;
                        self.retune(c);
                    }
                    0x19 => {
                        self.ch[c].level = val;
                        self.chan_gains(c);
                    }
                    0x1C => {
                        self.ch[c].pan = if val != 0 { val } else { 64 };
                        self.chan_gains(c);
                    }
                    0x21 => {
                        self.ch[c].cho = val;
                        self.chan_gains(c);
                    }
                    0x22 => {
                        self.ch[c].rev = val;
                        self.chan_gains(c);
                    }
                    0x30 => self.ch[c].vrate = val,
                    0x31 => self.ch[c].vdepth = val,
                    0x32 => self.ch[c].cutoff = val,
                    0x33 => self.ch[c].reso = val,
                    0x34 => self.ch[c].att = val,
                    0x35 => self.ch[c].dec = val,
                    0x36 => self.ch[c].rel = val,
                    _ => {}
                }
            } else if self.gs != 0 && (sx[5] & 0xF0) == 0x10 && sx[6] == 0x15 {
                // 파트 x 리듬 파트 40 1x 15: 0 = 보통, 1·2 = 드럼
                let part = usize::from(sx[5] & 0x0F);
                let chn = if part == 0 {
                    9
                } else if part <= 9 {
                    part - 1
                } else {
                    part
                };
                self.all_off(chn as i32, true);
                if sx[7] != 0 {
                    self.drum |= 1u16 << chn;
                } else {
                    self.drum &= !(1u16 << chn);
                }
            }
        }
    }

    /// `midi` + 이 인스턴스의 SoundFont 칸 (`Gm5` 가 줌)
    fn midi_sf(&mut self, b: u8, sf: Option<&mut SfData>) {
        if b >= 0xF8 {
            return; // 실시간 메시지
        }
        if self.sysex != 0 {
            if b == 0xF7 || b & 0x80 != 0 {
                self.sysex = 0;
                self.sysex_done();
                if b == 0xF7 {
                    return;
                }
            } else {
                if self.sxn < self.sx.len() {
                    self.sx[self.sxn] = b;
                    self.sxn += 1;
                }
                return;
            }
        }
        if b & 0x80 != 0 {
            if b == 0xF0 {
                self.sysex = 1;
                self.sxn = 0;
                self.rs = 0;
                return;
            }
            if b >= 0xF0 {
                self.rs = 0;
                self.need = if b == 0xF2 {
                    2
                } else if b == 0xF1 || b == 0xF3 {
                    1
                } else {
                    0
                };
                self.ndat = 0;
                return;
            }
            self.rs = b;
            self.ndat = 0;
            self.need = if (b & 0xF0) == 0xC0 || (b & 0xF0) == 0xD0 { 1 } else { 2 };
            return;
        }
        if self.rs == 0 {
            // 시스템 공통 자료는 버림
            if self.need != 0 {
                self.ndat += 1;
                if self.ndat >= self.need {
                    self.need = 0;
                    self.ndat = 0;
                }
            }
            return;
        }
        self.dat[usize::from(self.ndat)] = b;
        self.ndat += 1;
        if self.ndat >= self.need {
            let (rs, a, d1) = (self.rs, self.dat[0], if self.need > 1 { self.dat[1] } else { 0 });
            self.message(rs, a, d1, sf);
            self.ndat = 0;
        }
    }

    // ------------------------------------------------------------ 그리기

    /// n 표본을 l·r 에 씀 (±32767 안팎). 음량 맞춤은 하지 않음 (그건 [`Gm5::render`]) — 현재 `trim` 은 곱한다.
    /// 방식이 꺼져 있으면 0. n = `l.len().min(r.len())`.
    fn render_raw(&mut self, l: &mut [i32], r: &mut [i32], sf: Option<&[SfData; GM_SF_MAX]>) {
        let n = l.len().min(r.len());
        for i in 0..n {
            l[i] = 0;
            r[i] = 0;
        }
        if self.mode == GmMode::Off {
            return;
        }
        for i in 0..n {
            self.lfo_cnt = self.lfo_cnt.wrapping_add(1);
            if self.lfo_cnt >= 64 {
                // 비브라토: 64표본마다, 채널마다 5.6 Hz (GS 비브라토 빠르기로 바뀜)
                self.lfo_cnt = 0;
                for k in 0..16 {
                    let q = &mut self.ch[k];
                    let inc = if q.vrate == 64 { 64u32 * 501_079 } else { ((64u64 * 501_079u64 * u64::from(pow2_q16((i32::from(q.vrate) - 64) * 1200 / 32))) >> 16) as u32 };
                    q.lph = q.lph.wrapping_add(inc);
                    if q.modw != 0 || q.vdepth > 64 {
                        self.retune(k);
                    }
                }
            }
            let (mut al, mut ar, mut rin, mut cl, mut cr) = (0i32, 0i32, 0i32, 0i32, 0i32);
            for k in 0..NV {
                let x = &mut self.v[k];
                if x.on == 0 {
                    continue;
                }
                let mut s = match x.kind {
                    0 => fm_sample(x),
                    1 => drum_sample(x),
                    _ => sf_sample(x, sf),
                };
                if x.fade_dec != 0 {
                    x.fade_q -= x.fade_dec;
                    if x.fade_q <= 0 {
                        x.on = 0;
                        continue;
                    }
                    s = ((i64::from(s) * i64::from(x.fade_q)) >> 15) as i32;
                }
                if x.f_f != 0 {
                    // 저역 거르개 (Chamberlin)
                    x.f_lo += ((i64::from(x.f_f) * i64::from(x.f_bd)) >> 15) as i32;
                    let hi = s - x.f_lo - ((i64::from(x.f_q) * i64::from(x.f_bd)) >> 15) as i32;
                    x.f_bd += ((i64::from(x.f_f) * i64::from(hi)) >> 15) as i32;
                    if x.f_lo > GM_LIM || x.f_lo < -GM_LIM || x.f_bd > GM_LIM || x.f_bd < -GM_LIM {
                        x.f_lo = 0;
                        x.f_bd = 0;
                        x.on = 0;
                        self.guard_hits = self.guard_hits.wrapping_add(1);
                        continue;
                    }
                    s = x.f_lo;
                }
                s = gcl(s, GM_LIM);
                al += ((i64::from(s) * i64::from(x.gl)) >> 15) as i32;
                ar += ((i64::from(s) * i64::from(x.gr)) >> 15) as i32;
                if x.rg != 0 {
                    rin += ((i64::from(s) * i64::from(x.rg)) >> 15) as i32;
                }
                if (x.cgl | x.cgr) != 0 {
                    cl += ((i64::from(s) * i64::from(x.cgl)) >> 15) as i32;
                    cr += ((i64::from(s) * i64::from(x.cgr)) >> 15) as i32;
                }
            }
            if self.rev_pct != 100 {
                rin = (i64::from(rin) * i64::from(self.rev_pct) / 100) as i32;
            }
            if self.cho_pct != 100 {
                cl = (i64::from(cl) * i64::from(self.cho_pct) / 100) as i32;
                cr = (i64::from(cr) * i64::from(self.cho_pct) / 100) as i32;
            }
            let (el, er) = self.fx_run(rin, cl, cr);
            al += el;
            ar += er;
            al = gcl(al, GM_LIM);
            ar = gcl(ar, GM_LIM);
            if self.trim != 256 {
                al = ((i64::from(al) * i64::from(self.trim)) >> 8) as i32;
                ar = ((i64::from(ar) * i64::from(self.trim)) >> 8) as i32;
            }
            l[i] = if self.master >= 127 { al } else { (i64::from(al) * i64::from(self.master) / 127) as i32 };
            r[i] = if self.master >= 127 { ar } else { (i64::from(ar) * i64::from(self.master) / 127) as i32 };
        }
    }

    fn render_sf(&mut self, l: &mut [i32], r: &mut [i32], sf: Option<&[SfData; GM_SF_MAX]>) {
        self.render_raw(l, r, sf);
        let n = l.len().min(r.len());
        if n > 0 && self.mode != GmMode::Off {
            // 소리 나는 동안 평균 크기 (진단용)
            let mut e = 0u64;
            for &s in &l[..n] {
                let d = i64::from(s);
                e = e.wrapping_add((d * d) as u64);
            }
            if e / n as u64 >= 900 {
                self.lv_sum = self.lv_sum.wrapping_add(e);
                self.lv_n += n as u32;
                if self.lv_n > 4_800_000 {
                    self.lv_sum /= 2;
                    self.lv_n /= 2;
                }
            }
        }
    }

    /// 울리는 목소리 수 (유령은 안 셈)
    pub fn voices(&self) -> usize {
        self.v[..MAXV].iter().filter(|x| x.on != 0).count()
    }

    /// 전면창 채널 막대: 채널마다 울리는 목소리의 가장 큰 세기 0~127 — 떼어 사라지는 중인 소리(드럼은 바로 이 상태)는 반 (읽기만, 2026-12-12)
    pub fn chan_levels(&self) -> [u8; 16] {
        let mut o = [0u8; 16];
        for x in self.v[..MAXV].iter().filter(|x| x.on != 0) {
            let c = usize::from(x.chn & 15);
            let v = x.vel.min(127);
            o[c] = o[c].max(if x.released != 0 { v / 2 } else { v });
        }
        o
    }

    /// 소리 나는 동안 평균 크기 (RMS, PSG 3음 화음 음량 13 ≈ 3600)
    pub fn level(&self) -> i32 {
        if self.lv_n != 0 { isqrt64(self.lv_sum / u64::from(self.lv_n)) as i32 } else { 0 }
    }

    /// 음량 맞춤 값 (Q8, 256 = 그대로)
    pub fn trim(&self) -> i32 {
        i32::from(self.trim)
    }

    /// 드럼 파트 채널 비트
    pub fn drums(&self) -> u16 {
        self.drum
    }

    /// 마스터 음량 0~127
    pub fn master(&self) -> u8 {
        self.master
    }

    /// 이 인스턴스의 폭주 방지 횟수
    pub fn guard_hits(&self) -> u32 {
        self.guard_hits
    }
}

/// 인스턴스 5개 + 음량 재기용 빈 인스턴스 + 공유 상태. C 의 정적 `gi[GM_INST_MAX + 1]`·`gm_guard_hits`·`gm_rev_pct`·`cal_*` 에 해당.
/// SoundFont 칸 둘(`SfData`, 칸마다 샘플 캐시 표 약 20 KiB)도 가진다. 약 1.1 MiB 라서 스택에 만들지 말고 `static`·상자에 둘 것 (`Gm5::new` 는 `const fn`).
pub struct Gm5 {
    inst: [GmSynth; GM_INST_MAX],
    cal_inst: GmSynth,
    sfd: [SfData; GM_SF_MAX],
    cal_for: Option<usize>,
    cal_beat: u32,
    cal_sum: u64,
    cl: [i32; CAL_N],
    cr: [i32; CAL_N],
}

// 상태가 1 MiB 를 넘어 `{:?}` 로 찍지 않는다 (`Msx` 의 Debug 가 이 칸을 지나가게만)
impl core::fmt::Debug for Gm5 {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Gm5")
    }
}

impl Default for Gm5 {
    fn default() -> Self {
        Self::new()
    }
}

impl Gm5 {
    pub const fn new() -> Gm5 {
        Gm5 {
            inst: [GmSynth::new(), GmSynth::new(), GmSynth::new(), GmSynth::new(), GmSynth::new()],
            cal_inst: GmSynth::make(false),
            sfd: [SfData::with_slot(0), SfData::with_slot(1)],
            cal_for: None,
            cal_beat: 0,
            cal_sum: 0,
            cl: [0; CAL_N],
            cr: [0; CAL_N],
        }
    }

    /// `gm_use(i)`: 범위 밖은 0
    fn sel(i: usize) -> usize {
        if i < GM_INST_MAX { i } else { 0 }
    }

    pub fn reset(&mut self, i: usize) {
        self.inst[Self::sel(i)].reset();
    }

    /// 방식 바꾸기. SoundFont 방식은 이 인스턴스의 칸에 SoundFont 가 올라 있을 때만 (없으면 FM) — MT-32·SC-55 도 같은 곳으로 떨어진다.
    pub fn set_mode(&mut self, i: usize, m: GmMode) {
        let i = Self::sel(i);
        let ok = self.sfd[usize::from(self.inst[i].sfslot)].is_loaded();
        self.inst[i].set_mode_sf(m, ok);
    }

    /// 범위 밖은 꺼짐
    pub fn mode(&self, i: usize) -> GmMode {
        if i < GM_INST_MAX { self.inst[i].mode } else { GmMode::Off }
    }

    pub fn set_gs(&mut self, i: usize, gs: bool) {
        if i < GM_INST_MAX {
            self.inst[i].set_gs(gs);
        }
    }

    /// C 의 `gmi_set_sf(i, slot, gs)`: 인스턴스 i 가 쓸 SoundFont 칸(0 GM · 1 GS, 범위 밖은 0)과 GS 기계 여부
    pub fn set_sf(&mut self, i: usize, slot: usize, gs: bool) {
        if i < GM_INST_MAX {
            self.inst[i].set_sf(slot, gs);
        }
    }

    /// 모든 인스턴스의 음량 맞춤을 다시 재게 함 (C `cal_all_dirty`)
    fn cal_all_dirty(&mut self) {
        for g in self.inst.iter_mut() {
            g.cal = 0;
        }
        self.cal_inst.cal = 0;
        self.cal_for = None;
    }

    /// 칸 `slot` 을 쓰는 모든 인스턴스의 SoundFont 목소리 끔 (C `sf_kill_voices`)
    fn sf_kill_voices(&mut self, slot: usize) {
        for g in self.inst.iter_mut() {
            if usize::from(g.sfslot) == slot {
                g.sf_kill_all();
            }
        }
    }

    /// 큰 파일 방식에서 캐시 칸이 밀려났으면, 칸 `slot` 을 쓰는 다른 인스턴스(`except` 빼고)의 그 샘플을 쓰는 목소리를 끔
    fn sf_apply_evictions(&mut self, slot: usize, except: usize) {
        if let Some(ev) = GmSynth::take_evictions(&mut self.sfd[slot]) {
            for (q, g) in self.inst.iter_mut().enumerate() {
                if q != except && usize::from(g.sfslot) == slot {
                    g.sf_kill_evicted(slot as u8, &ev);
                }
            }
        }
    }

    /// SoundFont 를 칸 `slot` 에 올림 — 파일 전체가 메모리에 있음 (C `gm_load_sf2`). 0 성공 (프리셋 수 > 0), -1 형식 오류.
    /// `data` 는 쓰는 동안 계속 살아 있어야 한다. 올리면 그 칸을 쓰는 인스턴스의 SoundFont 목소리가 꺼지고 음량을 다시 잰다.
    pub fn load_sf2(&mut self, slot: usize, data: &'static [u8]) -> i32 {
        let slot = if slot < GM_SF_MAX { slot } else { 0 };
        self.cal_all_dirty();
        let r = self.sfd[slot].load_mem(data);
        self.sf_kill_voices(slot);
        r
    }

    /// 아주 큰 SoundFont (수백 MB) 를 칸 `slot` 에 올림 (C `gm_load_sf2_stream`) — 악기 목록(pdta)만 `pool` 앞쪽에 읽고, 샘플은 소리 낼 때
    /// `rd` 로 파일에서 읽어 `pool` 나머지에 담아 둔다 (가장 오래 전에 읽은 것부터 밀어냄). `fsize` = 파일 크기, `pool` 은 pdta + 1 MiB 이상.
    /// 0 성공, -1 형식 오류·풀 부족 (실패하면 `pool` 은 돌려받지 못함).
    pub fn load_sf2_stream(&mut self, slot: usize, rd: GmRdFn, ctx: usize, fsize: u32, pool: &'static mut [u8]) -> i32 {
        let slot = if slot < GM_SF_MAX { slot } else { 0 };
        self.cal_all_dirty();
        self.sf_kill_voices(slot);
        self.sfd[slot].load_stream(rd, ctx, fsize, pool)
    }

    /// 칸 `slot` 의 SoundFont 를 내림 (C `gm_unload_sf2`). 그 칸을 쓰던 인스턴스는 방식이 SoundFont 로 남아 있어도 FM 으로 울린다.
    pub fn unload_sf2(&mut self, slot: usize) {
        let slot = if slot < GM_SF_MAX { slot } else { 0 };
        self.cal_all_dirty();
        self.sf_kill_voices(slot);
        self.sfd[slot].unload();
    }

    /// 칸 `slot` 에 불러온 SoundFont 의 프리셋 수 (0 = 없음, C `gm_sf2_presets`)
    pub fn sf2_presets(&self, slot: usize) -> usize {
        self.sfd[if slot < GM_SF_MAX { slot } else { 0 }].presets()
    }

    pub fn midi(&mut self, i: usize, b: u8) {
        let i = Self::sel(i);
        let slot = usize::from(self.inst[i].sfslot);
        self.inst[i].midi_sf(b, Some(&mut self.sfd[slot]));
        self.sf_apply_evictions(slot, i);
    }

    /// 범위 밖은 0
    pub fn voices(&self, i: usize) -> usize {
        if i < GM_INST_MAX { self.inst[i].voices() } else { self.inst[0].voices() }
    }

    pub fn level(&self, i: usize) -> i32 {
        if i < GM_INST_MAX { self.inst[i].level() } else { 0 }
    }

    /// 인스턴스 `i` 의 채널 막대 ([`GmSynth::chan_levels`], 범위 밖은 0)
    pub fn chan_levels(&self, i: usize) -> [u8; 16] {
        if i < GM_INST_MAX { self.inst[i].chan_levels() } else { [0; 16] }
    }

    pub fn trim(&self, i: usize) -> i32 {
        if i < GM_INST_MAX { self.inst[i].trim() } else { 256 }
    }

    pub fn drums(&self, i: usize) -> u16 {
        if i < GM_INST_MAX { self.inst[i].drum } else { 0 }
    }

    pub fn master(&self, i: usize) -> u8 {
        if i < GM_INST_MAX { self.inst[i].master } else { 0 }
    }

    /// 어느 인스턴스든 켜져 있음
    pub fn any_on(&self) -> bool {
        self.inst.iter().any(|g| g.mode != GmMode::Off)
    }

    /// 폭주 방지가 값을 묶거나 비운 횟수 (모든 인스턴스 합, C 의 `gm_guard_hits`)
    pub fn guard_hits(&self) -> u32 {
        self.inst.iter().fold(self.cal_inst.guard_hits, |a, g| a.wrapping_add(g.guard_hits))
    }

    /// 공간 음향: 리버브·코러스 세기·잔향 길이 % (0~200, 100 = 곡 그대로)
    pub fn fx_set(&mut self, rev: i32, cho: i32, len: i32) {
        let (rev, cho, len) = (rev.clamp(0, 200), cho.clamp(0, 200), len.clamp(0, 200));
        for g in self.inst.iter_mut().chain(core::iter::once(&mut self.cal_inst)) {
            g.rev_pct = rev;
            g.cho_pct = cho;
            g.len_pct = len;
            g.fx_params();
        }
    }

    /// i 번 인스턴스가 n 표본을 l·r 에 씀 (n = `l.len().min(r.len())`). FM 방식이고 아직 음량을 안 쟀으면 한 박씩 잼 (C `gmi_render`).
    pub fn render(&mut self, i: usize, l: &mut [i32], r: &mut [i32]) {
        let i = Self::sel(i);
        if matches!(self.inst[i].mode, GmMode::Fm | GmMode::Sf2) && self.inst[i].cal == 0 {
            self.cal_run(i);
        }
        self.inst[i].render_sf(l, r, Some(&self.sfd));
    }

    /// 음량 맞춤 — 빈 인스턴스에 같은 설정(방식·GS)을 주고 표준 구절(피아노·현 화음, 베이스, 드럼 8박)을 울려 RMS 를 재고,
    /// GM_CAL_TARGET 이 되도록 trim 을 정함. 프레임마다 한 박씩, 한 번에 인스턴스 하나만.
    fn cal_run(&mut self, src: usize) {
        if let Some(cf) = self.cal_for
            && cf != src
        {
            return; // 다른 인스턴스를 재는 중 — 차례를 기다림
        }
        let slot = usize::from(self.inst[src].sfslot);
        let c = &mut self.cal_inst;
        if self.cal_for.is_none() {
            self.cal_for = Some(src);
            self.cal_beat = 0;
            self.cal_sum = 0;
            c.mode = self.inst[src].mode;
            c.gs = self.inst[src].gs;
            c.sfslot = self.inst[src].sfslot;
            c.trim = 256;
            c.cal = 1;
            c.reset();
            const PG: [u8; 15] = [0xB0, 91, 0, 0xB1, 91, 0, 0xB2, 91, 0, 0xC0, 0, 0xC1, 48, 0xC2, 33];
            for b in PG {
                c.midi_sf(b, Some(&mut self.sfd[slot]));
            }
        }
        const ON: [u8; 27] = [0x90, 60, 100, 0x90, 64, 100, 0x90, 67, 100, 0x91, 55, 90, 0x91, 59, 90, 0x91, 62, 90, 0x92, 36, 100, 0x99, 36, 110, 0x99, 42, 80];
        const SN: [u8; 3] = [0x99, 38, 110];
        const OF: [u8; 21] = [0x80, 60, 0, 0x80, 64, 0, 0x80, 67, 0, 0x81, 55, 0, 0x81, 59, 0, 0x81, 62, 0, 0x82, 36, 0];
        for b in ON {
            c.midi_sf(b, Some(&mut self.sfd[slot]));
        }
        if self.cal_beat & 1 != 0 {
            for b in SN {
                c.midi_sf(b, Some(&mut self.sfd[slot]));
            }
        }
        c.render_raw(&mut self.cl, &mut self.cr, Some(&self.sfd));
        let mut m = 0i64;
        let mut e = 0u64;
        for k in 0..CAL_N {
            m += i64::from(self.cl[k]);
        }
        m /= CAL_N as i64;
        for k in 0..CAL_N {
            let d = i64::from(self.cl[k]) - m;
            e = e.wrapping_add((d * d) as u64);
        }
        self.cal_sum = self.cal_sum.wrapping_add(e / CAL_N as u64);
        for b in OF {
            c.midi_sf(b, Some(&mut self.sfd[slot]));
        }
        self.cal_beat += 1;
        if self.cal_beat >= 8 {
            let rms = isqrt64(self.cal_sum / 8);
            let mut t = 256u32;
            if rms >= 100 {
                let q = (u64::from(GM_CAL_TARGET) * 256 / u64::from(rms)) as u32;
                t = q.clamp(51, 1024);
            }
            c.reset();
            self.inst[src].trim = t as u16;
            self.inst[src].cal = 1;
            self.cal_for = None;
        }
        self.sf_apply_evictions(slot, GM_INST_MAX);
    }
}

