// made in Kim.T.W. 수정일 : 2026-12-07
//! 화면에 올린 32×32 칸의 지문. 창을 통째로 다시 그려도 **실제로 바뀐 칸만** 화면에 올린다 (MSX 화면 위의 팝업·파일 고르기 창).
//!
//! - 지문은 "지금 화면에 보이는 것" 이다. 이 길 밖에서 화면에 올리면(MSX 화면·화면을 덮는 창 …) 올린 횟수가 달라지므로 모두 잊는다.
//! - 칸은 통째로 올린다 — 올린 것과 지문이 어긋나지 않게.
//! - 할당 없음, 메인 코어에서만 쓴다.

use core::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

const SHIFT: u32 = 5;
const TILE: u32 = 1 << SHIFT;
/// 칸 수 한도 (3840×2160 = 8160)
const MAX: usize = 16384;
/// 한 번에 돌려주는 사각형 수. 넘으면 부탁받은 곳을 통째로
const RECTS: usize = 48;

static SEEN: [AtomicU64; MAX] = [const { AtomicU64::new(0) }; MAX];
static SIZE: AtomicU32 = AtomicU32::new(0);
/// 마지막으로 올리기를 끝냈을 때의 화면 올리기 횟수
static STAMP: AtomicU32 = AtomicU32::new(0);

/// 올릴 사각형들 (x0, y0, x1, y1)
pub struct Rects {
    n: usize,
    r: [(u32, u32, u32, u32); RECTS],
}

impl Rects {
    pub fn as_slice(&self) -> &[(u32, u32, u32, u32)] {
        &self.r[..self.n]
    }

    /// 자리가 없으면 `false`
    fn push(&mut self, q: (u32, u32, u32, u32)) -> bool {
        // 바로 위 줄의 같은 폭 사각형은 늘림
        if let Some(o) = self.r[..self.n]
            .iter_mut()
            .find(|o| o.0 == q.0 && o.2 == q.2 && o.3 == q.1)
        {
            o.3 = q.3;
        } else if self.n < RECTS {
            self.r[self.n] = q;
            self.n += 1;
        } else {
            return false;
        }
        true
    }
}

fn hash(buf: &[u32], w: u32, x0: u32, y0: u32, x1: u32, y1: u32) -> u64 {
    const K: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut h = 0xCBF2_9CE4_8422_2325u64;
    for y in y0..y1 {
        let Some(row) = buf.get((y * w + x0) as usize..(y * w + x1) as usize) else {
            break;
        };
        for c in row.chunks(2) {
            let v = u64::from(c[0]) | c.get(1).map_or(0, |&b| u64::from(b) << 32);
            h = (h ^ v).wrapping_mul(K).rotate_left(23);
        }
    }
    h | 1 // 0 = 모름
}

/// 뒤 버퍼(`w`×`h`)의 `r` 에 걸친 칸 가운데 화면과 다른 칸들. `stamp` = 지금까지 화면에 올린 횟수.
/// 돌려준 사각형을 모두 올린 뒤 [`done`] 을 부른다
pub fn changed(buf: &[u32], w: u32, h: u32, r: (u32, u32, u32, u32), stamp: u32) -> Rects {
    let mut out = Rects {
        n: 0,
        r: [(0, 0, 0, 0); RECTS],
    };
    let (x1, y1) = (r.2.min(w), r.3.min(h));
    if r.0 >= x1 || r.1 >= y1 {
        return out;
    }
    let (cols, rows) = (w.div_ceil(TILE), h.div_ceil(TILE));
    let size = w << 16 | h;
    if (cols * rows) as usize > MAX {
        out.push((r.0, r.1, x1, y1));
        return out;
    }
    if SIZE.swap(size, Relaxed) != size || STAMP.load(Relaxed) != stamp {
        for a in &SEEN {
            a.store(0, Relaxed);
        }
        STAMP.store(stamp, Relaxed);
    }
    let (tx0, tx1) = (r.0 >> SHIFT, (x1 - 1) >> SHIFT);
    let (ty0, ty1) = (r.1 >> SHIFT, (y1 - 1) >> SHIFT);
    let mut full = false;
    for ty in ty0..=ty1 {
        let (ya, yb) = (ty * TILE, ((ty + 1) * TILE).min(h));
        let mut run: Option<u32> = None;
        for tx in tx0..=tx1 + 1 {
            let d = tx <= tx1 && {
                let k = hash(buf, w, tx * TILE, ya, ((tx + 1) * TILE).min(w), yb);
                SEEN[(ty * cols + tx) as usize].swap(k, Relaxed) != k
            };
            match (run, d) {
                (None, true) => run = Some(tx),
                (Some(s), false) => {
                    full |= !out.push((s * TILE, ya, (tx * TILE).min(w), yb));
                    run = None;
                }
                _ => {}
            }
        }
    }
    if full {
        out.n = 1;
        out.r[0] = (
            tx0 * TILE,
            ty0 * TILE,
            ((tx1 + 1) * TILE).min(w),
            ((ty1 + 1) * TILE).min(h),
        );
    }
    out
}

/// [`changed`] 가 준 사각형을 다 올렸다. `stamp` = 올린 뒤의 화면 올리기 횟수
pub fn done(stamp: u32) {
    STAMP.store(stamp, Relaxed);
}

