// made in Kim.T.W. 수정일 : 2026-12-03
//! 부팅 때 USB 에서 그림·글꼴을 읽어 끼운다 (D 묶음): 9.0.23 `icons_load`·`badges_load`(U-16, `\Icons\*.png`)·`fx_startup`(U-20, `Font=` → `\fonts\*.x8f`).
//! 읽는 것은 펌웨어 파일 길(`BootVolume`)이고, 해독·검사는 라이브러리(`shell::pngdec`·`shell::status::IconSet`·`shell::font::parse_x8f`)가 한다.

use crate::bootvol::BootVol;
use hal::BspToken;
use shell::status::{BADGE_STORE, ICON_STORE, IconSet};

/// `\Icons\` 의 아이콘 60 개·배지 4 개 중 있는 것을 읽어 끼운다. 하나도 없으면 아무것도 안 잡음(본체 그림만).
pub fn load_icons(t: &BspToken, v: &BootVol) {
    // 그림이 하나도 없으면(Icons 폴더 없음) 메모리를 잡지 않는다
    let any = shell::status::NAMES.iter().any(|n| {
        let mut p = [0u8; 40];
        v.size(t, join(&mut p, &["\\Icons\\", n, ".png"])).is_some()
            || v.size(t, join(&mut [0u8; 40], &["\\Icons\\", n, ".txt"]))
                .is_some()
    }) || shell::status::BADGE_NAMES.iter().any(|n| {
        v.size(t, join(&mut [0u8; 40], &["\\Icons\\BADGE_", n, ".png"]))
            .is_some()
    });
    if !any {
        crate::bootlog::diag_note(format_args!(
            "icons: no \\Icons pictures - built-in pictures"
        ));
        return;
    }
    let (Some(px), Some(bd), Some(file), Some(idat), Some(raw)) = (
        hal::uefi::alloc_pages(t, ICON_STORE, false),
        hal::uefi::alloc_pages(t, BADGE_STORE, false),
        hal::uefi::alloc_pages(t, shell::pngdec::FILE_MAX, false),
        hal::uefi::alloc_pages(t, shell::pngdec::IDAT_MAX, false),
        hal::uefi::alloc_pages(t, shell::pngdec::RAW_MAX, false),
    ) else {
        crate::bootlog::diag_warn(format_args!(
            "icons: not enough memory for \\Icons pictures - built-in pictures"
        ));
        return;
    };
    let mut rd = |p: &str, b: &mut [u8]| v.read(t, p, b).ok().filter(|&n| n > 0);
    let set = IconSet::load(px, bd, &mut rd, file, idat, raw);
    let (ni, nb) = set.count();
    crate::bootlog::diag_note(format_args!(
        "icons: {ni} of {} icons and {nb} of 4 badges from \\Icons",
        shell::status::ICON_COUNT
    ));
    if ni + nb == 0 {
        return;
    }
    if let Some(s) = crate::boxed_static(t, set) {
        shell::status::install(Some(s));
    }
}

/// 새 인터페이스 글꼴을 부팅 때 한 번 풀어 둔다. 메모리가 모자라면 옛 모양으로 남는다
pub fn load_uifont(t: &BspToken) {
    let got = hal::uefi::alloc_pages(t, shell::uifont::need(), false)
        .and_then(shell::uifont::unpack)
        .and_then(|f| crate::boxed_static(t, f));
    if let Some(f) = got {
        shell::uifont::install(f);
    } else {
        crate::bootlog::diag_warn(format_args!("ui font: not loaded - old window style"));
    }
}

/// 설정 `Font=<이름>` 이면 `\fonts\<이름>` 을 읽어 화면 글꼴로 (9.0.23 `fx_install`). 못 읽으면 내장 글꼴 그대로.
pub fn load_font(t: &BspToken, v: &BootVol, pref: &shell::font::FontPref) {
    let Some(name) = pref.file() else { return };
    let mut p = [0u8; 80];
    let path = join(&mut p, &["\\fonts\\", name]);
    let Some(size) = v.size(t, path) else {
        crate::bootlog::diag_warn(format_args!(
            "font: {path} not found - built-in font (fx_err 1)"
        ));
        return;
    };
    if size as usize > shell::font::X8F_MAX {
        crate::bootlog::diag_warn(format_args!(
            "font: {path} is {size} bytes (limit {}) - built-in font (fx_err 1)",
            shell::font::X8F_MAX
        ));
        return;
    }
    let Some(buf) = hal::uefi::alloc_pages(t, (size as usize).max(1), false) else {
        crate::bootlog::diag_warn(format_args!(
            "font: not enough memory for {path} - built-in font"
        ));
        return;
    };
    let n = match v.read(t, path, buf) {
        Ok(n) => n,
        Err(e) => {
            crate::bootlog::diag_warn(format_args!(
                "font: {path} read failed ({e:?}) - built-in font (fx_err 1)"
            ));
            return;
        }
    };
    let data: &'static [u8] = &buf[..n];
    match shell::font::parse_x8f(data) {
        Ok(f) => {
            let cnt = f.count();
            if let Some(s) = crate::boxed_static(t, f) {
                shell::font::install(Some(s));
                crate::bootlog::diag_note(format_args!(
                    "font: {name} ({cnt} glyphs, smooth) in use"
                ));
            }
        }
        Err(e) => crate::bootlog::diag_warn(format_args!(
            "font: {name} is not a valid .x8f ({e:?}) - built-in font"
        )),
    }
}

/// 실행 중에 고른 글꼴 (언어 창): 한 번 읽은 글꼴은 잡아 둔 채 다시 씀 — 고를 때마다 새로 잡지 않게
#[derive(Default)]
pub struct FontCache {
    ents: [Option<(shell::toolwin::Txt<64>, &'static shell::font::Font)>; 12],
}

impl FontCache {
    /// `name`(`fonts` 안 파일, 빈 글 = 내장)을 화면 글꼴로. 못 읽으면 내장으로 돌아가고 `false`
    pub fn apply(
        &mut self,
        t: &BspToken,
        vol: Option<&mut dyn crate::usbmenu::Vol>,
        tsc_hz: u64,
        scratch: &mut [u8],
        name: &str,
    ) -> bool {
        if name.is_empty() {
            shell::font::install(None);
            return true;
        }
        if let Some((_, f)) = self.ents.iter().flatten().find(|(n, _)| n.as_str() == name) {
            shell::font::install(Some(f));
            return true;
        }
        let got = vol.and_then(|v| self.read(t, v, tsc_hz, scratch, name));
        shell::font::install(got);
        got.is_some()
    }

    fn read(
        &mut self,
        t: &BspToken,
        v: &mut dyn crate::usbmenu::Vol,
        tsc_hz: u64,
        scratch: &mut [u8],
        name: &str,
    ) -> Option<&'static shell::font::Font> {
        let slot = self.ents.iter().position(Option::is_none)?;
        let mut p = [0u8; 80];
        let path = join(&mut p, &["fonts/", name]);
        let back = v.vol_cur();
        v.vol_select(0);
        let data = crate::usbmenu::size_path(v, tsc_hz, scratch, path)
            .filter(|&s| s as usize <= shell::font::X8F_MAX)
            .and_then(|s| {
                let buf = hal::uefi::alloc_pages(t, s as usize, false)?;
                let n = crate::usbmenu::read_path(v, tsc_hz, scratch, path, buf)?;
                let d: &'static [u8] = &buf[..n];
                Some(d)
            });
        v.vol_select(back);
        let f: &'static shell::font::Font =
            crate::boxed_static(t, shell::font::parse_x8f(data?).ok()?)?;
        self.ents[slot] = Some((shell::toolwin::Txt::from(name), f));
        Some(f)
    }
}

fn join<'b>(b: &'b mut [u8], parts: &[&str]) -> &'b str {
    let mut n = 0;
    for p in parts {
        for &c in p.as_bytes() {
            if n < b.len() {
                b[n] = c;
                n += 1;
            }
        }
    }
    core::str::from_utf8(&b[..n]).unwrap_or("")
}
