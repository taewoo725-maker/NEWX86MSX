// made in Kim.T.W. 수정일 : 2026-11-25
//! 화면 문구 (S2e-3) — 9.0.23 `T()`(`fe.c`)와 같은 규칙: 언어 번호(0 한국어 · 1 영어 · 2 일본어 · 3~9 독·프·스페인·스웨덴·러·포르투갈(브)·에스토니아)로
//! 표에서 고르고, 그 언어 번역이 없으면 영어. 표(`lang_tab.rs`)는 `rust/tools/lang/mklang.py` 가 `tools/lang/strings.txt` 와 9.0.23 `lang.h`·`lang2.h` 로 만든다.
//! 설정 파일 키는 9.0.23 그대로 `Language=ko|en|ja|de|fr|es|sv|ru|pt|et`. 아랍어(`ar`, 오른쪽→왼쪽)는 아직 — 영어로.

use core::sync::atomic::{AtomicU8, Ordering};

#[allow(clippy::all)]
mod tab {
    include!("lang_tab.rs");
}
pub use tab::{CODES, HELP_N, HELP_TEXT, HELP_TOPIC, LANGS, NAMES, S};

/// 지금 언어 (기본 0 = 한국어, 9.0.23 과 같음)
static CUR: AtomicU8 = AtomicU8::new(0);

/// 언어를 바꾼다 (모르는 번호면 한국어)
pub fn set(l: u8) {
    CUR.store(
        if usize::from(l) < LANGS { l } else { 0 },
        Ordering::Relaxed,
    );
}

pub fn get() -> u8 {
    CUR.load(Ordering::Relaxed)
}

/// 지금 언어의 문구
pub fn tr(s: S) -> &'static str {
    tr_in(s, get())
}

/// 언어 `l` 의 문구 (없으면 영어)
pub fn tr_in(s: S, l: u8) -> &'static str {
    let row = &tab::TAB[s as usize];
    match row[usize::from(l) % LANGS] {
        "" => row[1],
        t => t,
    }
}

/// 설정 파일 값 → 언어 번호 (9.0.23: 모르는 값은 한국어, 아랍어는 R 에 아직 없어 영어)
pub fn from_code(c: &str) -> u8 {
    let c = c.trim();
    if c.eq_ignore_ascii_case("ar") {
        return 1;
    }
    CODES
        .iter()
        .position(|x| x.eq_ignore_ascii_case(c))
        .map_or(0, |i| i as u8)
}

pub fn code(l: u8) -> &'static str {
    CODES[usize::from(l) % LANGS]
}

/// 언어 이름 (그 언어로)
pub fn name(l: u8) -> &'static str {
    NAMES[usize::from(l) % LANGS]
}

/// 문구의 `{}` 한 자리에 값을 끼워 쓴다 (없으면 문구 그대로)
pub fn fill(
    w: &mut dyn core::fmt::Write,
    tpl: &str,
    arg: core::fmt::Arguments<'_>,
) -> core::fmt::Result {
    match tpl.split_once("{}") {
        Some((a, b)) => {
            w.write_str(a)?;
            w.write_fmt(arg)?;
            w.write_str(b)
        }
        None => w.write_str(tpl),
    }
}

