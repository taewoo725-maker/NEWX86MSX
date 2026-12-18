// made in Kim.T.W. 수정일 : 2026-12-17
//! Realtek ALC298 뒤의 스피커 앰프(2개·4개) 켜고 끄기 — LG 그램·삼성 갤럭시북.
//!
//! 값은 리눅스 커널 `sound/hda/codecs/realtek/alc269.c` 의 `alc298_samsung_v2_*` 에서 옮김 (GPL-2.0-or-later).
//! 코덱 노드 0x20 의 COEF 로 앰프를 고르고(0x22) 값 한 쌍을 (0x23, 0x25) 에 쓴 뒤 0x26 ← 0xB011 로 보낸다.

/// 앰프 번호 (앞의 2개짜리 기종은 0x38·0x39 만)
const NIDS: [u16; 4] = [0x38, 0x39, 0x3C, 0x3D];

/// 앰프 `k` 에서 짝마다 다른 값: (0x201B·0x201D, 0x201F, 0x2021)
const fn side(k: usize) -> (u16, u16, u16) {
    if k.is_multiple_of(2) { (0x0001, 0x00FE, 0x0000) } else { (0x0002, 0x00FD, 0x0001) }
}

fn pack(f: &mut dyn FnMut(u16, u16), a: u16, b: u16) {
    f(0x23, a);
    f(0x25, b);
    f(0x26, 0xB011);
}

/// 앰프 `n` 개 끄기. `f(COEF 번호, 값)`
pub fn off(n: usize, f: &mut dyn FnMut(u16, u16)) {
    for &nid in NIDS.iter().take(n) {
        f(0x22, nid);
        pack(f, 0x23FF, 0x0000);
        pack(f, 0x203A, 0x0080);
    }
}

/// 앰프 `n` 개 켜기: 끄기(상하지 않게) → 앰프마다 설정 → 켜기
pub fn on(n: usize, f: &mut dyn FnMut(u16, u16)) {
    off(n, f);
    for (k, &nid) in NIDS.iter().take(n).enumerate() {
        let (ch, inv, sel) = side(k);
        f(0x22, nid);
        for (a, b) in [(0x23E1, 0x0000), (0x2012, 0x006F), (0x2014, 0x0000), (0x201B, ch), (0x201D, ch), (0x201F, inv), (0x2021, sel)] {
            pack(f, a, b);
        }
        for (a, b) in [(0x2022, 0x0010), (0x203D, 0x0005), (0x203F, 0x0003), (0x2050, 0x002C), (0x2076, 0x000E), (0x207C, 0x004A), (0x2081, 0x0003)] {
            pack(f, a, b);
        }
        // 0x38·0x39 와 0x3C·0x3D 는 끝의 값이 다르다
        if k < 2 {
            for (a, b) in [(0x2399, 0x0003), (0x23A4, 0x00B5), (0x23A5, 0x0001), (0x23BA, 0x0094)] {
                pack(f, a, b);
            }
        } else {
            pack(f, 0x23BA, 0x008D);
        }
        f(0x89, 0x0000);
    }
    for &nid in NIDS.iter().take(n) {
        f(0x22, nid);
        pack(f, 0x203A, 0x0081);
        pack(f, 0x23FF, 0x0001);
    }
}

