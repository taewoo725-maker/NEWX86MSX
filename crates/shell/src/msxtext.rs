// made in Kim.T.W. 수정일 : 2026-12-26
//! MSX 글자 화면(SCREEN 0 의 40·80 칸, SCREEN 1)을 글로 읽어 낸다 — 시험판이 부팅 때 MSX 화면에 뜬 글(오류 안내 등)을 LOG 에 남기려고.
//! 그림 화면(SCREEN 2 이상)은 읽지 않는다.

/// 글자 화면의 칸 수와 이름표 자리: `(칸, 줄, VRAM 주소)`. 글자 화면이 아니면 `None`
pub fn layout(reg: &[u8; 64]) -> Option<(usize, usize, usize)> {
    let (m1, m2, m3) = (reg[1] & 0x10 != 0, reg[1] & 0x08 != 0, reg[0] & 0x02 != 0);
    let (m4, m5) = (reg[0] & 0x04 != 0, reg[0] & 0x08 != 0);
    match (m1, m2, m3, m4, m5) {
        (true, false, false, false, false) => Some((40, 24, usize::from(reg[2] & 0x7F) << 10)),
        (true, false, false, true, false) => Some((80, 24, usize::from(reg[2] & 0x7C) << 10)),
        (false, false, false, false, false) => Some((32, 24, usize::from(reg[2] & 0x7F) << 10)),
        _ => None,
    }
}

/// 화면 글의 지문 (바뀌었는지 보는 데 씀). 글자 화면이 아니면 0
pub fn stamp(reg: &[u8; 64], vram: &[u8]) -> u32 {
    let Some((cols, rows, base)) = layout(reg) else {
        return 0;
    };
    let mut h = 0x811C_9DC5u32 ^ cols as u32;
    for i in 0..cols * rows {
        h = (h ^ u32::from(vram.get(base + i).copied().unwrap_or(0))).wrapping_mul(0x0100_0193);
    }
    h | 1
}

/// 빈 줄이 아닌 줄마다 `emit(줄 번호, 글)` 을 부른다 (뒤쪽 빈칸은 뗌, 글자가 아닌 것은 `.`). 부른 줄 수를 돌려줌
pub fn rows(reg: &[u8; 64], vram: &[u8], emit: &mut dyn FnMut(usize, &str)) -> usize {
    let Some((cols, rows, base)) = layout(reg) else {
        return 0;
    };
    let mut n = 0;
    for r in 0..rows {
        let mut line = [b' '; 80];
        for (c, d) in line[..cols].iter_mut().enumerate() {
            let v = vram.get(base + r * cols + c).copied().unwrap_or(0);
            *d = match v {
                0 | 0x20 | 0xFF => b' ',
                0x21..=0x7E => v,
                _ => b'.',
            };
        }
        let len = line[..cols].iter().rposition(|&b| b != b' ').map_or(0, |p| p + 1);
        if len > 0 && line[..len].iter().any(|&b| b != b'.') {
            emit(r, core::str::from_utf8(&line[..len]).unwrap_or(""));
            n += 1;
        }
    }
    n
}

