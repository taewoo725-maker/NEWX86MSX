// made in Kim.T.W. 수정일 : 2026-12-06
//! USB 메모리 표시등 (시험판 diag 에만 나온다) — 화면 오른쪽 아래 끝(오른쪽 상태 아이콘 아래)의 칩. 읽는 동안 초록, 쓰는 동안 빨강, 쉬면 사라진다(그 자리의 원래 그림으로 되돌림).
//! 칩 모양은 [`shell::status::draw_usb_led`] (상태 아이콘과 같은 둥근 칩 + 빛나는 불 + "USB"). 처음 한 번 그림으로 만들어 두고 그대로 찍는다.
//!
//! 창이 떠 있거나 메인이 USB 답을 기다리는 동안에도 보이도록 뒤 버퍼를 거치지 않고 화면 메모리에 바로 그린다.
//! 직접 구동하는 USB 저장장치의 읽기·쓰기 명령만 본다([`io_boot::stick_io`]) — 펌웨어 길로 읽을 때는 켜지지 않는다.

use core::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};

/// 마지막 읽기·쓰기 뒤 이만큼(ms) 더 켜 둔다 — 짧은 한 번도 눈에 보이게
const HOLD_MS: u64 = 150;

static FB: AtomicU64 = AtomicU64::new(0);
static FB_SIZE: AtomicUsize = AtomicUsize::new(0);
static STRIDE: AtomicU32 = AtomicU32::new(0);
static W: AtomicU32 = AtomicU32::new(0);
static H: AtomicU32 = AtomicU32::new(0);
static BGR: AtomicU32 = AtomicU32::new(0);
static BACK: AtomicUsize = AtomicUsize::new(0);
static BACK_LEN: AtomicUsize = AtomicUsize::new(0);
static HZ: AtomicU64 = AtomicU64::new(0);
/// 만들어 둔 칩 그림 두 장(읽기, 쓰기): 화소 = 진하기(위 8 비트) + 화면 색(아래 24 비트)
static SPR: AtomicUsize = AtomicUsize::new(0);
static SPR_LEN: AtomicUsize = AtomicUsize::new(0);
/// 칩 자리 (x, y, 폭, 높이)
static PX: AtomicU32 = AtomicU32::new(0);
static PY: AtomicU32 = AtomicU32::new(0);
static PW: AtomicU32 = AtomicU32::new(0);
static PH: AtomicU32 = AtomicU32::new(0);

static SEEN_R: AtomicU32 = AtomicU32::new(0);
static SEEN_W: AtomicU32 = AtomicU32::new(0);
/// 지금 켜진 불: 0 꺼짐, 1 읽기, 2 쓰기
static LIT: AtomicU32 = AtomicU32::new(0);
static UNTIL: AtomicU64 = AtomicU64::new(0);
static DRAWN: AtomicU64 = AtomicU64::new(0);

/// 화면이 정해진 뒤 한 번. `back` = 화면 폭 `mn.w` 짜리 뒤 버퍼(끌 때 그 자리 그림을 여기서 되돌린다) — 프로그램이 끝날 때까지 살아 있어야 한다.
pub fn setup(t: &hal::BspToken, mn: &hal::uefi::gop::ModeNow, back: &[u32], tsc_hz: u64) {
    FB.store(0, Relaxed);
    if !false {
        return; // USB 표시등은 시험판(diag)에만 나온다 (마스터님 2026-12-06) — 제품판은 FB 가 0 이라 `tick`·`redraw` 가 아무것도 안 한다
    }
    if !make_sprite(t, mn) {
        return; // 자리를 못 잡으면 표시등 없음
    }
    FB_SIZE.store(mn.fb_size, Relaxed);
    STRIDE.store(mn.stride, Relaxed);
    W.store(mn.w, Relaxed);
    H.store(mn.h, Relaxed);
    BGR.store(u32::from(mn.bgr), Relaxed);
    BACK.store(back.as_ptr() as usize, Relaxed);
    BACK_LEN.store(back.len(), Relaxed);
    HZ.store(tsc_hz, Relaxed);
    LIT.store(0, Relaxed);
    FB.store(mn.fb_base, Relaxed);
}

/// 칩 그림을 만든다: 검은 바탕과 흰 바탕에 한 번씩 그려, 두 그림의 차이로 화소마다 진하기와 색을 얻는다 (둥근 끝·글자 가장자리가 MSX 화면과 자연스럽게 섞이게)
fn make_sprite(t: &hal::BspToken, mn: &hal::uefi::gop::ModeNow) -> bool {
    let f = &shell::font::SMALL;
    let s = (mn.h / 540).max(1);
    let Some((x, y, w, h)) = shell::status::usb_led_place(mn.w, mn.h, s, f) else {
        return false;
    };
    let n = (w * h) as usize;
    let (Some(spr), Some(tmp)) = (
        hal::uefi::alloc_u32(t, 2 * n, false),
        hal::uefi::alloc_u32(t, 2 * n, false),
    ) else {
        return false;
    };
    for (k, out) in spr.chunks_exact_mut(n).enumerate() {
        let (blk, wht) = tmp.split_at_mut(n);
        blk.fill(0);
        wht.fill(0x00FF_FFFF);
        shell::status::draw_usb_led(
            &mut shell::overlay::Canvas {
                buf: blk,
                w,
                h,
                bgr: mn.bgr,
            },
            s,
            f,
            k == 1,
        );
        shell::status::draw_usb_led(
            &mut shell::overlay::Canvas {
                buf: wht,
                w,
                h,
                bgr: mn.bgr,
            },
            s,
            f,
            k == 1,
        );
        for ((o, &b), &wv) in out.iter_mut().zip(blk.iter()).zip(wht.iter()) {
            let ch = |v: u32, sh: u32| (v >> sh) & 255;
            // 바탕이 비치는 정도 = 흰 바탕과 검은 바탕의 차이 (세 색의 평균)
            let see = ((ch(wv, 16) - ch(b, 16).min(ch(wv, 16)))
                + (ch(wv, 8) - ch(b, 8).min(ch(wv, 8)))
                + (ch(wv, 0) - ch(b, 0).min(ch(wv, 0))))
                / 3;
            let a = 255 - see.min(255);
            let c = |sh: u32| (ch(b, sh) * 255).checked_div(a).unwrap_or(0).min(255);
            *o = (a << 24) | (c(16) << 16) | (c(8) << 8) | c(0);
        }
    }
    SPR.store(spr.as_ptr() as usize, Relaxed);
    SPR_LEN.store(spr.len(), Relaxed);
    PX.store(x, Relaxed);
    PY.store(y, Relaxed);
    PW.store(w, Relaxed);
    PH.store(h, Relaxed);
    true
}

/// 화면에 무엇을 올린 바로 뒤에 부른다: 불이 켜져 있으면 그 위에 다시 그려, 창·메뉴가 올라와도 가려지지 않게 한다.
pub fn redraw() {
    if FB.load(Relaxed) == 0 {
        return;
    }
    let lit = LIT.load(Relaxed);
    if lit != 0 {
        DRAWN.store(hal::time::tsc(), Relaxed);
        paint(lit);
    }
}

/// 메인 코어가 자주 부른다(프레임마다, USB 답을 기다리는 동안, 창이 키를 기다리는 동안). 바뀐 것이 없으면 아무것도 하지 않는다.
pub fn tick() {
    if FB.load(Relaxed) == 0 {
        return;
    }
    let (r, w, now_op) = io_boot::stick_io();
    let t = hal::time::tsc();
    let hold = HZ.load(Relaxed) / 1000 * HOLD_MS;
    let lit = LIT.load(Relaxed);
    let wrote = SEEN_W.swap(w, Relaxed) != w || now_op == 2;
    let read = SEEN_R.swap(r, Relaxed) != r || now_op == 1;
    let alive = t < UNTIL.load(Relaxed);
    let want = if wrote {
        2
    } else if read {
        if lit == 2 && alive { 2 } else { 1 } // 쓰기 불이 켜진 동안의 읽기는 빨강 그대로
    } else if alive {
        lit
    } else {
        0
    };
    if wrote || read {
        UNTIL.store(t + hold, Relaxed);
    }
    if want == 0 {
        if lit != 0 {
            LIT.store(0, Relaxed);
            paint(0);
        }
        return;
    }
    // 켜져 있는 동안에는 화면이 다시 그려져 덮였을 수 있으니 1/30 초마다 다시 그린다
    if want != lit || t.wrapping_sub(DRAWN.load(Relaxed)) >= HZ.load(Relaxed) / 30 {
        LIT.store(want, Relaxed);
        DRAWN.store(t, Relaxed);
        paint(want);
    }
}

/// 칩을 그린다. `kind` 0 = 뒤 버퍼의 그림으로 되돌림, 1 읽기, 2 쓰기 — 칩 그림을 그 자리 뒤 버퍼 그림 위에 섞어 화면 메모리에 바로 쓴다
fn paint(kind: u32) {
    let mn = hal::uefi::gop::ModeNow {
        w: W.load(Relaxed),
        h: H.load(Relaxed),
        stride: STRIDE.load(Relaxed),
        bgr: BGR.load(Relaxed) != 0,
        mode: 0,
        fb_base: FB.load(Relaxed),
        fb_size: FB_SIZE.load(Relaxed),
    };
    let (back, len) = (BACK.load(Relaxed), BACK_LEN.load(Relaxed));
    let (spr, slen) = (SPR.load(Relaxed), SPR_LEN.load(Relaxed));
    let (x0, y0, w, h) = (
        PX.load(Relaxed),
        PY.load(Relaxed),
        PW.load(Relaxed),
        PH.load(Relaxed),
    );
    let base = if kind == 2 { (w * h) as usize } else { 0 };
    for dy in 0..h {
        for dx in 0..w {
            let (x, y) = (x0 + dx, y0 + dy);
            let under = hal::uefi::gop::peek_back(back, len, (y * mn.w + x) as usize);
            let v = if kind == 0 {
                under
            } else {
                let p = hal::uefi::gop::peek_back(spr, slen, base + (dy * w + dx) as usize);
                let a = p >> 24;
                let mixc = |sh: u32| {
                    ((((under >> sh) & 255) * (255 - a) + ((p >> sh) & 255) * a) / 255) << sh
                };
                mixc(16) | mixc(8) | mixc(0)
            };
            hal::uefi::gop::direct_put(&mn, x, y, v);
        }
    }
}
