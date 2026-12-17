// made in Kim.T.W. 수정일 : 2026-12-13
//! 코어가 모자랄 때 무거운 MIDI 롬 음원을 몇 개까지 켤지 정하는 표 기준 규칙 (제안서 5단계의 4).
//!
//! 지금 구조에서는 모든 MIDI 음원이 일꾼 코어 **한 개**에서 한 프레임 안에 차례로 계산된다. 일꾼이 하나도 없으면 메인 코어(MSX 를 돌리는 코어)로 넘어가
//! MSX 가 멈출 수 있으므로(CLAUDE.md 1·3번) 무거운 롬 음원은 켜지 않는다. 일꾼이 있어도 합계가 한도를 넘지 않을 때까지만 켠다.
//! 비용은 이 PC(Core Ultra 7 265)에서 인터프리터로 잰 값을 한 코어의 % 로 어림한 것이라 느린 PC 에서는 틀릴 수 있다 — 실측 방식은 따로 얹는다.

/// `MidiLoad::start` 의 롬 코드 (`midicfg::rom_codes`): 3 MT-32, 4 SC 계열, 6 CM-32P(CM-64). 2·5 는 SoundFont(가벼움)라 그대로 둔다.
pub const CODE_MT32: u8 = 3;
pub const CODE_SC: u8 = 4;
pub const CODE_CM32P: u8 = 6;

/// 일꾼 한 코어에 올릴 합계 한도 (한 코어의 %)
pub const CAPACITY: u32 = 80;

/// `Sc55Set`(0 자동 · 1 mkII · 2 원판 · 3 SC-88 · 4 SC-88Pro · 5 SC-8850 · 14 JV-1080 · 15 XV-3080 · 16 MV-30) 별 비용 (한 코어의 %)
pub const fn sc_cost(sc_set: u8) -> u32 {
    match sc_set {
        3 => 20,
        4 => 25,
        5 => 35,
        14 => 16, // JV-1080: SH-1 + XP 하나, 1 초 소리에 약 158 ms (2026-12-13 PC 시험) — SC-55 와 비슷
        15 => 30, // XV-3080: SH-2 + XP 둘, 1 초 소리에 약 250 ms (2026-12-13 PC 시험) — SC-8850 에 가까움
        16 => 5,  // MV-30: 80C196 + LP·TVF·RCC, 1 초 소리에 약 35 ms (2026-12-13 PC 시험) — 가벼움
        _ => 13, // SC-55·mkII (자동은 SC-55 계열을 먼저 보므로 같은 값)
    }
}

/// MT-32 의 비용
pub const MT32_COST: u32 = 15;
/// CM-32P 가 더하는 비용
pub const CM32P_COST: u32 = 10;

/// 쓸 수 있는 일꾼 수 `workers` 에서 `codes` 중 켤 수 있는 것만 남긴다. 반환: (남긴 코드, 뺀 코드 목록).
/// 차례: SC 계열 → MT-32 → CM-32P (CM-32P 는 MT-32 가 켜질 때만). 못 들어가는 것은 그 자리만 0 으로 비운다.
pub fn plan(codes: [u8; 5], sc_set: u8, workers: usize) -> ([u8; 5], [u8; 3]) {
    let mut out = codes;
    let mut dropped = [0u8; 3];
    let mut nd = 0;
    let mut used = 0u32;
    let cap = if workers == 0 { 0 } else { CAPACITY };
    let mut mt_kept = false;
    for code in [CODE_SC, CODE_MT32, CODE_CM32P] {
        let Some(i) = codes.iter().position(|&c| c == code) else { continue };
        let cost = match code {
            CODE_SC => sc_cost(sc_set),
            CODE_MT32 => MT32_COST,
            _ => CM32P_COST,
        };
        // 가벼운 롬 음원(MV-30)은 midiguard 와 같게 일꾼이 없어도 켠다 — 두 판단이 어긋나 "꽂음" 알림 뒤 FM 소리가 나던 것 (2026-12-13 점검 8번)
        let light = code == CODE_SC && crate::midiguard::light_set(sc_set);
        let fits = light || (used + cost <= cap && (code != CODE_CM32P || mt_kept));
        if fits {
            used += cost;
            mt_kept |= code == CODE_MT32;
        } else {
            out[i] = 0;
            dropped[nd] = code;
            nd += 1;
        }
    }
    (out, dropped)
}

/// 시작 때(일꾼을 띄우기 전) 쓸 일꾼 수 어림: 켜진 코어 수에서 메인 1 + USB 예약 1 을 뺀 나머지 모두 (`boot_pool` 과 같은 셈 — 2026-12-13 상한 3 을 없앰, USB 가 있다고 보고 보수적으로)
pub fn estimate_workers(cpus_enabled: Option<usize>) -> usize {
    cpus_enabled.map_or(0, |n| n.saturating_sub(2))
}

