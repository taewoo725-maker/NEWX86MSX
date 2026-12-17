// made in Kim.T.W. 수정일 : 2026-12-16
//! MIDI 기기 소리 크기 맞춤 표 — GAIN 0 dB(기기 음량 100)에서 모든 기기가 같은 크기로 들리게 하는 값이 **이 한 곳에만** 있다.
//!
//! Nuked-SC55-P256 의 `LevelMatchDb()`·`GainFactor()` 와 같은 생각: 기준은 SC-55mkII(우리 기본 SC-55), 모델마다 같은 곡들을
//! 껍데기와 같은 길(음원 껍데기 → 48 kHz ±32767)로 끝까지 울려 RMS(dBFS)를 재고, 기준과의 차이(dB)를 더한다.
//! 값은 2026-12-13 PC 시험으로 잰 것 (곡: SC55-Polyphonie-Test · doom e1m1 · Last Christmas · Jingle Bells · ExtTrial, 모델마다 곡 평균).
//! GM 이 아닌 MT-32·CM-32L·CM-64·MV-30 은 같은 곡을 그 기기의 파트·채널에 옮겨 (MT-32 = 선율 8 채널 → 2~9, 리듬 10, 음색은 GM→MT-32 표 /
//! MV-30 = 선율 7 채널 → 1~7, 리듬 10, 처음 음색 그대로) 같은 채널만 고른 원곡을 SC-55mkII 로 울린 것과 견줬다.
//!
//! 곱하는 곳은 msx-core 기계 틀의 섞기(`mix_dev_to`) 한 곳: 음원 합성(렌더 해시)은 그대로이고, 기기 음량(0~100 = GAIN dB)은 이 값 위에 곱한다.
//! 그래서 설정 파일(`x86msx.ini`)에 저장된 기기 음량은 뜻이 그대로다 — "이 기기의 맞춘 크기에서 몇 dB" (예: 70 = −3.1 dB).
//! 곱한 결과는 기기마다 ±32767 에서 자른다(포화, 감기지 않음).

/// 크기 맞춤 대상 기기 (GS 롬 모델은 [`crate::gs::GsSynth::level_kind`] 가 모델 이름으로 고른다)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LevelKind {
    /// 기준 (0 dB)
    Sc55Mk2,
    Sc55,
    Sc155,
    Sc55St,
    ScB55,
    Scc1a,
    Sc88,
    Xpgs,
    Sc88Pro,
    VeGsPro,
    Sc880,
    Sk88Pro,
    Sc8820,
    Sc8850,
    Jv1080,
    Xv3080,
    Mv30,
    Mt32,
    Cm32l,
    Cm64,
    /// 소프트웨어 GM 음원 FM 방식
    GmFm,
    /// 소프트웨어 GM 음원 SoundFont 방식
    GmSf,
}

/// 1 배 (Q12)
pub const LEVEL_ONE: i32 = 1 << 12;

/// 모델마다 더하는 dB × 10 (기준 SC-55mkII = 0). 곡 다섯(Polyphonie·e1m1·Last Christmas·Jingle Bells·ExtTrial)에서 잰 "기준 RMS − 기기 RMS" 의
/// **가운데값** (Polyphonie 는 목소리 수 시험이라 SC-55mkII 만 6 dB 작고, ExtTrial 은 모델마다 5 dB 넘게 갈려 평균 대신 가운데값). 주석 = 곡마다 잰 값 (dB)
pub const fn level_db10(k: LevelKind) -> i32 {
    use LevelKind as K;
    match k {
        K::Sc55Mk2 => 0, // 기준
        K::Sc55 => -21, // 곡별 −6.1/−2.9/−2.1/−1.8/−0.0
        K::Sc155 => -21, // −6.1/−2.9/−2.1/−1.7/−0.0
        K::Sc55St => -22, // −6.1/−2.8/−2.2/−1.7/−0.1
        K::ScB55 => -22, // −6.1/−2.8/−2.2/−1.8/−0.0
        K::Scc1a => -22, // −6.1/−2.8/−2.2/−1.8/+0.0
        K::Sc88 => -25, // 2026-12-15 웨이브 롬을 풀어 읽게 고친 뒤: 88emu 2.2.30 에서 SC-88 이 SC-88Pro 보다 +0.1 dB 라 같은 값 (껍데기 `>> 8`)
        K::Xpgs => -25, // 2026-12-15: 88emu 에서 SC-88 과 0.0 dB 차이
        K::Sc88Pro => -25, // −7.3/−2.3/−2.3/−2.5/−5.2
        K::VeGsPro => -23, // −7.2/−2.2/−2.2/−2.3/−5.0
        K::Sc880 => -24, // −7.3/−2.3/−2.3/−2.4/−5.2
        K::Sk88Pro => -25, // −7.3/−2.3/−2.3/−2.5/−5.2
        K::Sc8820 => -16, // −6.3/−1.0/−1.6/−1.1/−4.8
        K::Sc8850 => -4, // −7.2/+1.0/−0.4/+2.1/−2.8
        K::Jv1080 => 40, // −0.8/+4.0/+2.9/+5.6/+5.3 (껍데기 1 배 기준, 예전 GAIN_Q8 384 = +3.5 dB 를 옮김)
        K::Xv3080 => 21, // −9.3/+2.1/+2.1/+2.9/−1.8 (껍데기 1 배 기준, 예전 GAIN_Q8 320 = +1.9 dB 를 옮김)
        K::Mv30 => 0, // MV-30 꼴 곡: −3.8/−5.1/+0.2/+0.0/+1.6
        K::Mt32 => -59, // MT-32 꼴 곡: −12.1/−4.3/−11.5/−5.9/−5.5
        K::Cm32l => -58, // MT-32 꼴 곡: −13.5/−4.5/−11.9/−5.8/−5.7
        K::Cm64 => -58, // CM-32L 과 같음 (MT-32 꼴 곡은 CM-32P 채널 11~16 을 안 씀 — CM-32P 는 실기의 LA·PCM 섞음 비율 그대로)
        K::GmFm => -86, // −11.2/−16.1/−8.6/−4.4/−7.1
        K::GmSf => -77, // TimGM6mb.sf2: −7.7/−12.5/−8.9/−5.5/−7.2
    }
}

/// 크기 맞춤 배수 (Q12, [`LEVEL_ONE`] = 1 배) = 10^(dB/20), 반올림. 섞는 곳이 표본마다 곱한다
pub const fn level_q12(k: LevelKind) -> i32 {
    q12_of_db10(level_db10(k))
}

/// dB × 10 → Q12 배수 (0.1 dB 단위 표: −12.0 ~ +12.0 dB 밖은 끝값). `const` 라 거듭제곱 대신 0.1 dB 배를 곱해 간다
pub const fn q12_of_db10(db10: i32) -> i32 {
    // 10^(0.1/20) 을 Q30 으로
    const STEP_UP: i64 = 1_086_175_168; // 1.011579454 × 2^30
    let n = if db10 > 120 {
        120
    } else if db10 < -120 {
        -120
    } else {
        db10
    };
    let mut v: i64 = 1 << 30;
    let mut i = 0;
    let m = if n < 0 { -n } else { n };
    while i < m {
        v = if n > 0 { (v * STEP_UP) >> 30 } else { (v << 30) / STEP_UP };
        i += 1;
    }
    ((v + (1 << 17)) >> 18) as i32
}

/// 표본 하나에 배수 `q`(Q12)를 곱하고 ±32767 에서 자른다
#[inline]
pub const fn apply(x: i32, q: i32) -> i32 {
    let y = (x as i64 * q as i64 + (1 << 11)) >> 12;
    if y > 32767 {
        32767
    } else if y < -32767 {
        -32767
    } else {
        y as i32
    }
}

/// GS 롬 모델 이름(`GsSynth::model_name`)과 초기형 여부 → 대상. 모르는 이름은 기준(1 배)
pub fn kind_of_gs(name: &str, mk1: bool) -> LevelKind {
    use LevelKind as K;
    match name {
        "SC-55" if mk1 => K::Sc55,
        "SC-55" | "SC-55mkII" => K::Sc55Mk2,
        "SC-155" => K::Sc155,
        "SC-55ST" => K::Sc55St,
        "SC-B55" => K::ScB55,
        "SCC-1A" => K::Scc1a,
        "SC-88" => K::Sc88,
        "XPGS" => K::Xpgs,
        "SC-88Pro" => K::Sc88Pro,
        "VE-GS Pro" => K::VeGsPro,
        "SC-880" => K::Sc880,
        "SK-88Pro" => K::Sk88Pro,
        "SC-8820" => K::Sc8820,
        "SC-8850" => K::Sc8850,
        "JV-1080" => K::Jv1080,
        "XV-3080" => K::Xv3080,
        "MV-30" => K::Mv30,
        _ => K::Sc55Mk2,
    }
}

