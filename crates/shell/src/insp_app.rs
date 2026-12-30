// made in Kim.T.W. 수정일 : 2026-12-30
//! 들여다보기 창과 `App` 잇기 (bin). 메모리는 창을 처음 열 때 잡는다.

use super::*;
use shell::toolwin::Txt;
use usbmenu::Vol as _;
use shell::inspwin::{self, Flow, Inspect, Note};

/// 되감기 고리 크기 (차이만 담아 몇 분 ~ 몇십 분)
const REW_RING: usize = 24 << 20;

/// 지금 게임을 가리키는 값 (바뀌면 찾던 것·조건을 비우고 치트 파일을 다시 고름). `disk` = 디스크 이름까지
fn game_key(name: &str, cs: &Cart<'_>, disk: bool) -> u32 {
    let mut h = 0x811C_9DC5u32;
    let mut add = |b: &[u8]| {
        for &c in b {
            h = (h ^ u32::from(c)).wrapping_mul(0x0100_0193);
        }
        h = (h ^ 0xFF).wrapping_mul(0x0100_0193);
    };
    add(name.as_bytes());
    for (path, n) in &cs.sram_rom {
        add(&path[..(*n).min(path.len())]);
    }
    if disk {
        let disk = &cs.pick_name;
        add(&disk[..disk.iter().position(|&c| c == 0).unwrap_or(disk.len())]);
    }
    h
}

fn cheat_path(key: u32) -> Txt<32> {
    let mut t = Txt::<32>::default();
    let _ = core::fmt::Write::write_fmt(&mut t, format_args!("Cheats/CHEAT_{key:08X}.CHT"));
    t
}

fn new_inspect(t: &BspToken, size: usize) -> Option<&'static mut Inspect> {
    let prev = hal::uefi::alloc_pages(t, 4 << 20, false)?;
    let cand = filled_slice(t, (4 << 20) / 64, 0u64)?;
    let dbg = boxed_static(t, msx_core::inspect::debug::Debugger::new())?;
    let snap = hal::uefi::alloc_pages(t, size + (1 << 20), false)?;
    let raw = hal::uefi::alloc_pages(t, inspwin::RAW, false)?;
    boxed_static(t, Inspect::new(prev, cand, dbg, snap, raw))
}

fn new_rewind(t: &BspToken, size: usize) -> Option<inspwin::Rew> {
    let size = size + (256 << 10);
    let last = hal::uefi::alloc_pages(t, size, false)?;
    let work = hal::uefi::alloc_pages(t, size + size / 8, false)?;
    let snap = hal::uefi::alloc_pages(t, size, false)?;
    let ring = hal::uefi::alloc_pages(t, REW_RING, false)?;
    // 작은 그림: 5 분, 모자라면 줄여서
    let thumbs = [300usize, 120, 60].into_iter().find_map(|n| filled_slice(t, n * inspwin::THUMB_PX, 0u16))?;
    Some(inspwin::Rew::new(msx_core::inspect::rewind::Rewind::new(ring, last, work), snap, thumbs))
}

/// 기계 한 장면 (일시 정지가 아닐 때). 디버거·되감기를 안 쓰면 평소 길 그대로.
/// 돌려줌 = 창이 닫힌 사이 멈춤 조건에 걸려 창을 열어야 함
pub(crate) fn machine_frame(t: &BspToken, m: &mut inspwin::Mc<'_>, insp: Option<&mut Inspect>) -> bool {
    let Some(ins) = insp else {
        m.run_frame();
        return false;
    };
    if ins.debugging() {
        // 되감기 누르기도 조금씩 (안 하면 디버거를 쓰는 동안 되감기가 한 장에서 멈춤)
        if let Some((rew, snap)) = ins.rewind_job() {
            rew.step(snap, 64 << 10);
        }
        ins.run_frame(m);
    } else if let Some((rew, snap)) = ins.rewind_job() {
        // 되감기 누르기: 남는 일꾼이 있으면 그 코어에서, 없으면 조금씩
        if POOL.workers_active() > 0 {
            let mut job = || {
                rew.step(snap, usize::MAX);
            };
            POOL.join(t, rt_sched::REWIND_SLOT, &mut job, || m.run_frame());
        } else {
            rew.step(snap, 64 << 10);
            m.run_frame();
        }
    } else {
        m.run_frame();
    }
    if ins.after_needed() {
        ins.after_frame(m);
    }
    core::mem::take(&mut ins.want_open)
}

impl App<'_> {
    /// 기종·카트리지가 바뀌었거나, 디스크를 바꾸고 다시 켰으면 = 다른 게임: 고정한 값·멈춤 표시를 비운다 (앞 게임의 것이 새 게임의 메모리를 고치지 않게).
    /// 다시 켜지 않고 디스크만 바꾼 것(여러 장짜리 게임)은 같은 게임
    pub(crate) fn inspect_check(&mut self, name: &str) {
        if self.insp_key == 0 {
            return;
        }
        let cart = game_key(name, &self.cs, false);
        let ons = self.m.dev.power_ons;
        let reset = ons != self.insp_seen.1;
        self.insp_seen.1 = ons;
        if cart == self.insp_seen.0 && !(reset && game_key(name, &self.cs, true) != self.insp_key) {
            return;
        }
        self.insp_key = 0;
        // 큰 카트리지를 꽂으면 상태의 크기가 달라진다: 창을 다시 열 때 되감기 메모리를 새로 잡게
        if let Some(i) = self.insp.as_deref_mut() {
            i.forget();
        }
    }

    /// 창을 열 준비: 메모리를 잡고, 게임이 바뀌었으면 비우고 치트 파일을 읽음. 못 하면 `false`
    pub(crate) fn inspect_prepare(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        name: &str,
        usb: Option<&mut io_boot::Storage>,
        scratch: Option<&mut [u8]>,
    ) -> bool {
        if self.insp.is_none() {
            let size = msx_core::state::machine_size(&mut self.m);
            self.insp = new_inspect(t, size);
            self.insp_key = 0;
        }
        self.inspect_check(name);
        let size = msx_core::state::machine_size(&mut self.m);
        let key = game_key(name, &self.cs, true);
        let Some(ins) = self.insp.as_deref_mut() else {
            return false;
        };
        // 상태가 메모리보다 커졌으면(큰 카트리지를 꽂음) 되감기·한 줄 뒤로가 조용히 안 되던 것: 다시 잡는다
        if !ins.fits(size)
            && let Some(snap) = hal::uefi::alloc_pages(t, size + (1 << 20), false)
        {
            ins.set_snap(snap);
        }
        if self.insp_key == 0 {
            self.insp_key = key;
            self.insp_seen = (game_key(name, &self.cs, false), self.m.dev.power_ons);
            ins.forget();
            if let (Some(st), Some(scratch)) = (usb, scratch)
                && let Some(n) = st.read(tsc_hz, 3, cheat_path(key).as_str(), 0, 2048, scratch)
            {
                ins.cheats.read_text(&scratch[..n.min(scratch.len())]);
            }
        }
        ins.open();
        true
    }

    /// 창 키·마우스 한 장면. 돌려줌 = (닫기, 전체를 다시 그림, 파일 저장 부탁)
    pub(crate) fn inspect_input(&mut self, t: &BspToken, mk: &mut MenuKeys, mut usb: Option<&mut io_boot::Storage>) -> (bool, bool, Option<Flow>) {
        let ptr = self.win_ptr();
        let Some(ins) = self.insp.as_deref_mut() else {
            return (true, false, None);
        };
        let m = &mut self.m;
        let (mut close, mut full, mut save) = (false, false, None);
        while let Some(k) = mk.poll_raw(t, usb.as_deref_mut()) {
            let shift = mk.hot_mods() & 3 != 0;
            // 여는 키(LCtrl+F5)를 다시 누르면 닫기
            if k == inspwin::scan::F5 && mk.hot_mods() & 4 != 0 {
                close = true;
                break;
            }
            full = true;
            match ins.key(k, shift, m) {
                Flow::Stay => {}
                Flow::Close => close = true,
                f @ (Flow::SaveState | Flow::SavePicture) => save = Some(f),
                Flow::NeedRewind => {
                    let size = msx_core::state::machine_size(m);
                    ins.rew = new_rewind(t, size);
                }
            }
            if close {
                break;
            }
        }
        if let Some(p) = ptr {
            if p.press & 2 != 0 {
                close = true;
            }
            if p.press & 1 != 0 {
                full = true;
                match ins.click(p.x.max(0) as u32, p.y.max(0) as u32, m) {
                    Flow::Stay => {}
                    Flow::Close => close = true,
                    f @ (Flow::SaveState | Flow::SavePicture) => save = Some(f),
                    Flow::NeedRewind => {
                        let size = msx_core::state::machine_size(m);
                        ins.rew = new_rewind(t, size);
                    }
                }
            }
            if p.wheel != 0 {
                full = true;
                ins.wheel(p.wheel, m);
            }
        }
        (close, full, save)
    }

    /// 되감기에서 고른 순간을 상태 파일(`States/stateNNNN.sta`)로
    pub(crate) fn inspect_save_state(&mut self, t: &BspToken, tsc_hz: u64, st: &mut dyn usbmenu::Vol, scratch: &mut [u8], media: &shell::stfile::Media) {
        let Some(ins) = self.insp.as_deref_mut() else {
            return;
        };
        let mut note = Note::default();
        let r = if self.stsave.as_ref().is_some_and(stsave::StSave::busy) {
            Err(inspwin::draw::w("앞의 저장이 끝난 뒤 다시 누르세요", "Press again after the last save", "前の保存の後でもう一度"))
        } else {
            let mut path = None;
            let drv = &mut self.m.dev.media.fdc.drv;
            let (hard, sync) = (self.link.hard.as_mut(), self.link.disk_sync.as_mut());
            blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
                if let Some(s) = st.storage() {
                    usbmenu::finish_all(s, drv, hard, sync, tsc_hz);
                }
                path = state_next_path(st, tsc_hz, scratch);
            });
            match path {
                Some(p) => {
                    let job = &mut self.stsave;
                    ins.with_past(&mut self.m, |m| state_save_start(job, t, st, tsc_hz, m, media, p.as_str()))
                        .unwrap_or(Err(inspwin::draw::w("그 순간을 되살리지 못함", "Could not restore that moment", "その瞬間を戻せません")))
                        .map(|()| p)
                }
                None => Err(usbmenu::SaveRes::Fs.text()),
            }
        };
        let _ = match r {
            Ok(p) => core::fmt::Write::write_fmt(&mut note, format_args!("{} {}", inspwin::draw::w("저장:", "Saved:", "保存:"), p.as_str())),
            Err(e) => core::fmt::Write::write_str(&mut note, e),
        };
        ins.note = note;
    }

    /// 되감기에서 고른 순간의 MSX 화면을 그림 파일로 (화면 저장과 같은 길: 압축·쓰기는 뒤에서 조금씩)
    pub(crate) fn inspect_save_picture(&mut self, t: &BspToken) {
        let Some(ins) = self.insp.as_deref_mut() else {
            return;
        };
        let mut ok = false;
        if self.shot.is_none() {
            let (w, h) = (self.disp.mn.w, self.disp.mn.h);
            let lines = self.disp.scr.disp_lines;
            if let Some((raw, png)) = self.rec.shot_bufs(t, w, h) {
                let got = ins.with_past(&mut self.m, |m| msx_core::capture::vdp_raw(&m.dev.video.vdp, lines, raw)).flatten();
                self.shot = got.and_then(|(ow, oh)| {
                    Some(ShotJob {
                        enc: msx_core::capture::PngEnc::new(raw, ow, oh, png)?,
                        len: None,
                    })
                });
                ok = self.shot.is_some();
            }
        }
        let mut note = Note::default();
        let _ = core::fmt::Write::write_str(
            &mut note,
            if ok {
                inspwin::draw::w("그림을 Screenshots 폴더에 저장", "Picture saved to Screenshots", "画像を Screenshots に保存")
            } else {
                inspwin::draw::w("그림을 저장하지 못함", "Could not save the picture", "画像を保存できません")
            },
        );
        ins.note = note;
    }

    /// 창 그림 (바뀐 타일만 화면에 오른다)
    pub(crate) fn inspect_paint(&mut self, t: &BspToken, sc: u32) {
        let ptr = self.ptr_draw(sc);
        let Some(ins) = self.insp.as_deref_mut() else {
            return;
        };
        let m = &self.m;
        ins.tick(m);
        self.disp.paint(t, ptr, |cv| ins.draw(cv, m));
    }

    /// 치트 목록이 바뀌었으면 파일에 (상태 저장과 같은 뒤 쓰기 — 기다리지 않음)
    pub(crate) fn inspect_save(&mut self, t: &BspToken, tsc_hz: u64, st: &mut dyn usbmenu::Vol, scratch: &mut [u8]) {
        let Some(ins) = self.insp.as_deref_mut() else {
            return;
        };
        if !ins.dirty || self.stsave.as_ref().is_some_and(stsave::StSave::busy) {
            return;
        }
        if self.stsave.is_none() {
            self.stsave = stsave::StSave::new(t);
        }
        let Some(job) = self.stsave.as_mut() else {
            return;
        };
        let mut text = Txt::<2048>::default();
        let _ = ins.cheats.write_text(&mut text);
        let n = text.as_str().len();
        job.buffer()[..n].copy_from_slice(text.as_str().as_bytes());
        let _ = st.mkdir(tsc_hz, "Cheats", scratch);
        if job.start(st, tsc_hz, cheat_path(self.insp_key).as_str(), n, self.m.frame).is_ok() {
            ins.dirty = false;
        }
    }
}
