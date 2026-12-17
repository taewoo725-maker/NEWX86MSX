// made in Kim.T.W. 수정일 : 2026-12-12
//! 화면을 덮는 창은 바뀐 곳만 그린다 (창마다 고치지 않고 [`Canvas`] 한 곳에서).
//!
//! [`paint`] 는 창 그리기를 두 번 부른다. 1차(기록)는 화소를 쓰지 않고 그리기 조각(사각형·글자·아이콘·점)을 32×32 타일마다 해시로 모은다.
//! 지난번과 해시가 다른 타일만 2차(자르기)에서 다시 그리고, 그 사각형들을 돌려줘 화면에 올리게 한다.
//!
//! - 첫 그리기 조각이 화면 전체를 칠하는 사각형인 창만 해당 (타일을 처음부터 다시 그려도 같은 결과). 아니면 평소대로 그린다.
//! - 뒤 버퍼를 다른 것(MSX 화면, 팝업, 메뉴 …)이 건드리면 다음에 전부 다시 그린다: `Canvas` 로 쓰면 저절로, 그 밖의 쓰기는 [`touched`].
//! - 할당 없음. 전역 상태는 화면 하나(뒤 버퍼 주소로 가림)라 다른 버퍼에 그리는 것은 영향을 받지 않는다.

use crate::overlay::Canvas;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering::Relaxed};

/// 타일 한 변 = 32 점
pub(crate) const SHIFT: u32 = 5;
pub(crate) const TILE: u32 = 1 << SHIFT;
/// 타일 수 한도 (3840×2160 = 8160). 넘으면 평소대로 전부 그림
const MAX: usize = 16384;
const RECTS: usize = 48;

pub(crate) const OFF: u8 = 0;
pub(crate) const RECORD: u8 = 1;
pub(crate) const CLIP: u8 = 2;
/// 평소대로 그리면서 화면을 덮는 창인지만 본다 (지난번이 팝업일 때 — 두 번 그리지 않게)
pub(crate) const PROBE: u8 = 3;

static MODE: AtomicU8 = AtomicU8::new(OFF);
static TARGET: AtomicUsize = AtomicUsize::new(0);
static SIZE: AtomicU32 = AtomicU32::new(0);
static COLS: AtomicU32 = AtomicU32::new(0);
static STALE: AtomicBool = AtomicBool::new(true);
/// 지난번 창이 MSX 화면 위의 팝업이었다
static POPUP: AtomicBool = AtomicBool::new(false);
/// 첫 조각: 0 아직 없음, 1 화면 전체 칠하기, 2 다른 것
static FIRST: AtomicU8 = AtomicU8::new(0);
/// 해시 표가 [`paint_tiles`](팝업 바뀐 타일만) 것이다 — 다른 길이 쓰면 거짓
static TILED: AtomicBool = AtomicBool::new(false);
static CUR: [AtomicU32; MAX] = [const { AtomicU32::new(0) }; MAX];
static PREV: [AtomicU32; MAX] = [const { AtomicU32::new(0) }; MAX];
static DIRTY: [AtomicBool; MAX] = [const { AtomicBool::new(false) }; MAX];

/// 화면에 올릴 사각형들 (x0, y0, x1, y1)
pub struct Rects {
    n: usize,
    r: [(u32, u32, u32, u32); RECTS],
}

impl Rects {
    pub fn as_slice(&self) -> &[(u32, u32, u32, u32)] {
        &self.r[..self.n]
    }

    fn push(&mut self, q: (u32, u32, u32, u32)) {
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
            let o = &mut self.r[RECTS - 1];
            *o = (o.0.min(q.0), o.1.min(q.1), o.2.max(q.2), o.3.max(q.3));
        }
    }
}

/// 이 버퍼에 대한 지금 방식. 방식이 꺼진 채 창이 있던 버퍼에 쓰면 `write` 가 "더러워짐"을 남긴다.
#[inline]
pub(crate) fn mode(buf: &[u32]) -> u8 {
    if buf.as_ptr() as usize != TARGET.load(Relaxed) {
        return OFF;
    }
    MODE.load(Relaxed)
}

/// 뒤 버퍼를 창 그리기 밖에서 건드렸다 → 다음 [`paint`] 는 전부 다시
#[inline]
pub fn touched(buf: &[u32]) {
    if buf.as_ptr() as usize == TARGET.load(Relaxed) && MODE.load(Relaxed) == OFF {
        STALE.store(true, Relaxed);
    }
}

/// 뒤 버퍼에 마지막으로 그린 창이 그대로 남아 있다 (= 화면을 덮는 창이 떠 있음)
pub fn covers(buf: &[u32]) -> bool {
    buf.as_ptr() as usize == TARGET.load(Relaxed) && !STALE.load(Relaxed)
}

/// 지금 [`paint`] 가 그리는 창이 화면을 덮는 창인가 (창을 다 그린 뒤, `draw` 안에서 묻는다)
pub fn full() -> bool {
    FIRST.load(Relaxed) == 1
}

/// 값 몇 개를 한 조각 열쇠로
#[inline]
pub(crate) fn key(v: &[u32]) -> u32 {
    v.iter().fold(0x811C_9DC5, |h, &x| {
        (h ^ x).wrapping_mul(0x0100_0193).rotate_left(7)
    })
}

#[inline]
fn mix(i: usize, k: u32) {
    let h = CUR[i].load(Relaxed);
    CUR[i].store((h.rotate_left(5) ^ k).wrapping_mul(0x9E37_79B1), Relaxed);
}

/// 점 하나 기록 (`x`,`y` 는 화면 안)
#[inline]
pub(crate) fn record_px(x: u32, y: u32, k: u32) {
    let _ = FIRST.compare_exchange(0, 2, Relaxed, Relaxed);
    mix(
        ((y >> SHIFT) * COLS.load(Relaxed) + (x >> SHIFT)) as usize,
        key(&[x, y, k]),
    );
}

#[inline]
pub(crate) fn dirty_px(x: u32, y: u32) -> bool {
    DIRTY[((y >> SHIFT) * COLS.load(Relaxed) + (x >> SHIFT)) as usize].load(Relaxed)
}

#[inline]
pub(crate) fn dirty_tile(tx: u32, ty: u32) -> bool {
    DIRTY[(ty * COLS.load(Relaxed) + tx) as usize].load(Relaxed)
}

/// 사각형 안에 그리는 조각 하나. 돌려줌 = 지금 실제로 그려야 하나 (기록 때는 늘 아니오, 자르기 때는 바뀐 타일에 걸칠 때만)
pub(crate) fn op(c: &Canvas<'_>, x: i64, y: i64, w: i64, h: i64, k: impl FnOnce() -> u32) -> bool {
    let m = mode(c.buf);
    if m == OFF || m == PROBE {
        return true;
    }
    let (x0, y0) = (x.max(0), y.max(0));
    let (x1, y1) = ((x + w).min(i64::from(c.w)), (y + h).min(i64::from(c.h)));
    if x0 >= x1 || y0 >= y1 {
        return false;
    }
    let cols = COLS.load(Relaxed);
    let (tx0, tx1) = (x0 as u32 >> SHIFT, (x1 as u32 - 1) >> SHIFT);
    let (ty0, ty1) = (y0 as u32 >> SHIFT, (y1 as u32 - 1) >> SHIFT);
    if m == RECORD {
        let _ = FIRST.compare_exchange(0, 2, Relaxed, Relaxed);
        let k = k();
        for ty in ty0..=ty1 {
            for tx in tx0..=tx1 {
                mix((ty * cols + tx) as usize, k);
            }
        }
        return false;
    }
    (ty0..=ty1).any(|ty| (tx0..=tx1).any(|tx| dirty_tile(tx, ty)))
}

/// [`PROBE`] 중의 사각형 칠하기: 첫 칠하기가 화면 전체인가
pub(crate) fn probe_fill(c: &Canvas<'_>, x: u32, y: u32, w: u32, h: u32) {
    let full = x == 0 && y == 0 && w >= c.w && h >= c.h;
    let _ = FIRST.compare_exchange(0, if full { 1 } else { 2 }, Relaxed, Relaxed);
}

/// 사각형 칠하기 기록: 첫 조각이 화면 전체면 덮는 창
pub(crate) fn record_fill(c: &Canvas<'_>, x: u32, y: u32, w: u32, h: u32, v: u32) {
    if x == 0 && y == 0 && w >= c.w && h >= c.h {
        let _ = FIRST.compare_exchange(0, 1, Relaxed, Relaxed);
    }
    op(
        c,
        i64::from(x),
        i64::from(y),
        i64::from(w),
        i64::from(h),
        || key(&[1, x, y, w, h, v]),
    );
}

/// MSX 화면 위에 뜬 창(팝업)의 자리 (x0, y0, x1, y1) — 창 틀을 그리는 곳이 적고, 화면에 올릴 때 그 자리만 올린다
static WIN: [AtomicU32; 4] = [const { AtomicU32::new(0) }; 4];
static WIN_ON: AtomicBool = AtomicBool::new(false);

/// 창을 그리기 전에 지운다
pub fn win_reset() {
    WIN_ON.store(false, Relaxed);
}

/// 창 틀(그림자 포함)을 그렸다: 지금까지의 자리와 합친다
pub(crate) fn note_win(x: u32, y: u32, w: u32, h: u32) {
    let q = [x, y, x + w, y + h];
    if WIN_ON.swap(true, Relaxed) {
        for (i, v) in q.into_iter().enumerate() {
            let o = WIN[i].load(Relaxed);
            WIN[i].store(if i < 2 { o.min(v) } else { o.max(v) }, Relaxed);
        }
    } else {
        for (i, v) in q.into_iter().enumerate() {
            WIN[i].store(v, Relaxed);
        }
    }
}

/// 이번에 그린 창 틀의 자리 (없으면 `None`)
pub fn win_take() -> Option<(u32, u32, u32, u32)> {
    WIN_ON.swap(false, Relaxed).then(|| {
        (
            WIN[0].load(Relaxed),
            WIN[1].load(Relaxed),
            WIN[2].load(Relaxed),
            WIN[3].load(Relaxed),
        )
    })
}

/// 창을 그린다. `draw` 는 두 번 불릴 수 있으니 부를 때마다 같은 것을 그려야 한다(마우스 포인터도 안에서).
/// `Some` = 화면을 덮는 창: 돌려준 사각형만 화면에 올리면 된다(없으면 바뀐 것 없음). `None` = 평소대로 그렸음.
pub fn paint(c: &mut Canvas<'_>, mut draw: impl FnMut(&mut Canvas<'_>)) -> Option<Rects> {
    tiles_off();
    let (w, h) = (c.w, c.h);
    let (cols, rows) = (w.div_ceil(TILE), h.div_ceil(TILE));
    let n = (cols * rows) as usize;
    if n == 0 || n > MAX || w > 0xFFFF || h > 0xFFFF || c.buf.len() < (w * h) as usize {
        draw(c);
        STALE.store(true, Relaxed);
        return None;
    }
    let (ptr, size) = (c.buf.as_ptr() as usize, w << 16 | h);
    if TARGET.load(Relaxed) != ptr || SIZE.load(Relaxed) != size {
        TARGET.store(ptr, Relaxed);
        SIZE.store(size, Relaxed);
        STALE.store(true, Relaxed);
    }
    COLS.store(cols, Relaxed);
    if POPUP.load(Relaxed) {
        FIRST.store(0, Relaxed);
        MODE.store(PROBE, Relaxed);
        draw(c);
        MODE.store(OFF, Relaxed);
        STALE.store(true, Relaxed);
        if FIRST.load(Relaxed) != 1 {
            return None; // 팝업: 한 번만 그림
        }
        POPUP.store(false, Relaxed); // 덮는 창으로 바뀜: 아래의 보통 길로 다시
    }
    for a in &CUR[..n] {
        a.store(0, Relaxed);
    }
    FIRST.store(0, Relaxed);
    MODE.store(RECORD, Relaxed);
    draw(c);
    MODE.store(OFF, Relaxed);
    if FIRST.load(Relaxed) != 1 {
        POPUP.store(true, Relaxed);
        STALE.store(true, Relaxed);
        draw(c);
        return None;
    }
    let all = STALE.swap(false, Relaxed);
    Some(diff_clip(c, all, cols, rows, &mut draw))
}

/// MSX 화면 위에 뜬 창(팝업)을 바뀐 타일만 그린다: 한 번 기록해 지난번과 해시가 다른 타일만 다시 그리고 그 사각형들을 돌려준다.
/// `all` = 전부 다시 (창을 처음 그리거나 자리가 바뀜). 창 밖 타일은 그리기 조각이 없어 늘 그대로다.
/// **부르는 쪽 약속:** 그리기 전에 뒤 버퍼의 창 자리가 지난번에 그린 창 그대로여야 한다 — MSX 화면·알림 글이 그 위에 쓴 곳은 창 화소 사본으로 되돌려 둘 것
/// (창 테두리에 걸친 타일은 창 화소만 다시 쓰므로 그 둘레의 MSX 화소는 건드리지 않는다). 그림자처럼 MSX 화소 위에 섞는 창에는 쓰지 말 것.
/// 다른 그리기 길([`paint`])이 이 해시를 믿지 않게 끝나면 [`touched`] 와 같은 상태로 둔다. 크기가 맞지 않으면 평소대로 그리고 `None`
pub fn paint_tiles(c: &mut Canvas<'_>, all: bool, mut draw: impl FnMut(&mut Canvas<'_>)) -> Option<Rects> {
    let (w, h) = (c.w, c.h);
    let (cols, rows) = (w.div_ceil(TILE), h.div_ceil(TILE));
    let n = (cols * rows) as usize;
    if n == 0 || n > MAX || w > 0xFFFF || h > 0xFFFF || c.buf.len() < (w * h) as usize {
        draw(c);
        STALE.store(true, Relaxed);
        return None;
    }
    let (ptr, size) = (c.buf.as_ptr() as usize, w << 16 | h);
    let moved = TARGET.load(Relaxed) != ptr || SIZE.load(Relaxed) != size || !TILED.load(Relaxed);
    TARGET.store(ptr, Relaxed);
    SIZE.store(size, Relaxed);
    COLS.store(cols, Relaxed);
    for a in &CUR[..n] {
        a.store(0, Relaxed);
    }
    FIRST.store(0, Relaxed);
    MODE.store(RECORD, Relaxed);
    draw(c);
    MODE.store(OFF, Relaxed);
    let out = diff_clip(c, all || moved, cols, rows, &mut draw);
    TILED.store(true, Relaxed);
    STALE.store(true, Relaxed); // 덮는 창 길은 처음부터 (해시는 팝업 것)
    POPUP.store(true, Relaxed);
    Some(out)
}

/// 다음 [`paint_tiles`] 는 전부 다시 (덮는 창·평소 팝업이 해시 표를 썼음)
fn tiles_off() {
    TILED.store(false, Relaxed);
}

/// 기록한 해시를 지난번과 견줘 바뀐 타일을 표시하고, 있으면 그 타일만 다시 그린다
fn diff_clip(c: &mut Canvas<'_>, all: bool, cols: u32, rows: u32, draw: &mut impl FnMut(&mut Canvas<'_>)) -> Rects {
    let (w, h) = (c.w, c.h);
    let mut out = Rects {
        n: 0,
        r: [(0, 0, 0, 0); RECTS],
    };
    for ty in 0..rows {
        let mut run: Option<u32> = None;
        for tx in 0..=cols {
            let d = tx < cols && {
                let i = (ty * cols + tx) as usize;
                let k = CUR[i].load(Relaxed);
                let d = all || PREV[i].load(Relaxed) != k;
                PREV[i].store(k, Relaxed);
                DIRTY[i].store(d, Relaxed);
                d
            };
            match (run, d) {
                (None, true) => run = Some(tx),
                (Some(s), false) => {
                    out.push((
                        s * TILE,
                        ty * TILE,
                        (tx * TILE).min(w),
                        ((ty + 1) * TILE).min(h),
                    ));
                    run = None;
                }
                _ => {}
            }
        }
    }
    if out.n > 0 {
        MODE.store(CLIP, Relaxed);
        draw(c);
        MODE.store(OFF, Relaxed);
    }
    out
}
