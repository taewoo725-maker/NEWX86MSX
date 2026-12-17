// made in Kim.T.W. 수정일 : 2026-12-07
//! 카트리지 SRAM·플래시·기종 펌웨어 SRAM 을 USB 의 `SRAM\` 폴더에 읽고 쓰는 껍데기 (9.0.23 `kernel/fe_state.inc` 의 `sram_load`·`sram_save`·`sram_tick`·`sram_save_all`·
//! `fw_sram_*` — 무엇을·어떤 이름·꼴로 남길지는 `msx_core::persist`). 파일을 읽고 쓰는 길(`Io`)만 밖에서 받으므로 호스트에서 시험된다.
//!
//! 시점은 9.0.23 과 같다: 켤 때(카트리지를 꽂은 뒤·기종 펌웨어) 읽고, 바뀐 뒤 2초가 지나면 쓰고, 끝낼 때 모두 쓴다.
//! 쓰기는 옵트인 없이 기본이다(기억속에규칙 6-1). 쓰기가 실패하면 `failed` 를 세고 바뀐 채로 두며 [`RETRY_SECS`] 뒤에 다시 시도한다(알림은 `Io::write` 쪽이 띄움).

use msx_core::machine::Machine;
use msx_core::msx::{CART_SLOTS, CARTS_ALL, IoObserver, Msx};
use msx_core::persist::{self, Decl, FL_IMAGE_MAX, FlashFile, FlashSave, Fmt, PAC_HDR};

/// 쓰기가 실패한 뒤 다시 시도하기까지 (초)
pub const RETRY_SECS: u64 = 10;

/// 읽고 쓰는 길. 경로는 `SRAM/이름` (슬래시, 루트 기준)
pub trait Io {
    /// 파일 크기 (없거나 비었으면 `None`)
    fn size(&mut self, path: &str) -> Option<usize>;
    /// 파일을 통째로 `dst` 앞에 읽고 크기 (없거나 `dst` 보다 크면 `None`)
    fn read(&mut self, path: &str, dst: &mut [u8]) -> Option<usize>;
    /// 파일의 앞 `dst.len()` 바이트까지를 읽고 읽은 크기 (파일이 더 크면 앞부분만 — 9.0.23 `plat_read` 의 `min(파일 크기, max)`). 없거나 비었으면 `None`
    fn read_head(&mut self, path: &str, dst: &mut [u8]) -> Option<usize>;
    /// 파일을 통째로 쓴다 (폴더가 없으면 만들어 줌). 성공하면 `true`
    fn write(&mut self, path: &str, data: &[u8]) -> bool;
}

/// 임시 버퍼 크기: Ese·MEGA-SCSI 1 MiB + 머리 여유 (플래시 조각 이미지 [`FL_IMAGE_MAX`] 도 들어감)
pub const IMG_BYTES: usize = (1 << 20) + (64 << 10);

/// 껍데기가 아는 사실: 카트리지 슬롯마다 롬 파일 경로(없으면 롬 파일로 넣은 게 아님)·특수 카트리지 메뉴로 넣었나, 기종 이름
pub struct Src<'a> {
    pub rom_path: [Option<&'a str>; CART_SLOTS],
    pub special: [bool; CART_SLOTS],
    pub machine: &'a str,
}

/// 저장 시점 관리
pub struct Sram<'b> {
    img: &'b mut [u8],
    /// 카트리지 자리마다 저장 예정 시각 (0 = 없음)
    due: [u64; CARTS_ALL],
    fw_due: u64,
    /// 저장한 파일 수·실패 수 (진단)
    pub saved: u32,
    pub failed: u32,
}

fn rom_of<'a>(src: &Src<'a>, n: usize) -> (Option<&'a str>, bool) {
    if n < CART_SLOTS {
        (src.rom_path[n], src.special[n])
    } else {
        (None, false)
    }
}

/// 이 자리의 선언 + 저장 경로 (경로는 `path` 에 쓰고 글로)
fn decl_path<'p, O: IoObserver>(
    m: &Machine<'_, Msx<'_, O>>,
    n: usize,
    src: &Src<'_>,
    path: &'p mut [u8; io_svc::PATH_MAX],
) -> Option<(Decl, &'p str)> {
    let (rom, special) = rom_of(src, n);
    let d = persist::cart_decl(m, n, rom.is_some(), special)?;
    let k = persist::file_path(&d, rom.unwrap_or(""), path);
    let p = core::str::from_utf8(&path[..k]).ok()?;
    Some((d, p))
}

impl<'b> Sram<'b> {
    /// `img` = [`IMG_BYTES`] 이상의 임시 버퍼
    pub fn new(img: &'b mut [u8]) -> Self {
        Self {
            img,
            due: [0; CARTS_ALL],
            fw_due: 0,
            saved: 0,
            failed: 0,
        }
    }

    /// 카트리지 자리 `n` 의 저장 파일을 불러온다 (9.0.23 `sram_load`). 불러왔으면 `true`
    pub fn load_cart<O: IoObserver>(
        &mut self,
        m: &mut Machine<'_, Msx<'_, O>>,
        n: usize,
        src: &Src<'_>,
        io: &mut dyn Io,
    ) -> bool {
        let mut pb = [0u8; io_svc::PATH_MAX];
        let Some((d, path)) = decl_path(m, n, src, &mut pb) else {
            return false;
        };
        match d.fmt {
            Fmt::Flash => self.load_flash(m, n, path, io),
            Fmt::Raw | Fmt::Pac => {
                // 9.0.23 sram_load: 파일이 버퍼보다 커도 앞부분만 읽고 불러옴 (`plat_read` 는 min(파일 크기, max) 를 읽고 성공) — 쓰는 것은 앞 load_max(Pac 머리면 16 + size)까지뿐
                let want = d.load_max as usize + 16;
                if want > self.img.len() {
                    return false;
                }
                let Some(got) = io.read_head(path, &mut self.img[..want]) else {
                    return false;
                };
                persist::cart_load(m, n, &d, &self.img[..got]);
                true
            }
        }
    }

    /// 9.0.23 `flash_file_load`
    fn load_flash<O: IoObserver>(
        &mut self,
        m: &mut Machine<'_, Msx<'_, O>>,
        n: usize,
        path: &str,
        io: &mut dyn Io,
    ) -> bool {
        let Some(sz) = io.size(path) else {
            return false;
        };
        let Some((c, chip)) = persist::flash_chip_mut(m, n) else {
            return false;
        };
        c.sram_dirty = false;
        if sz <= FL_IMAGE_MAX {
            let Some(got) = io.read(path, &mut self.img[..FL_IMAGE_MAX]) else {
                return false;
            };
            match persist::flash_file_kind(c, &self.img[..got.min(16)], got as u32) {
                FlashFile::Reject => return false,
                FlashFile::Fragments => persist::flash_apply(c, chip, &self.img[..got]),
                FlashFile::Whole => {
                    chip[..got].copy_from_slice(&self.img[..got]);
                    persist::flash_mark_all(c);
                }
            }
        } else {
            // 칩 크기 파일: 칩 메모리에 바로 읽음
            if persist::flash_file_kind(c, &[], sz as u32) != FlashFile::Whole || sz > chip.len() {
                return false;
            }
            let Some(got) = io.read(path, &mut chip[..sz]) else {
                return false;
            };
            if got != sz {
                return false;
            }
            persist::flash_mark_all(c);
        }
        m.remap();
        true
    }

    /// 기종 펌웨어 SRAM 을 불러온다 (9.0.23 `fw_sram_load`). 있었으면 `true`
    pub fn load_fw<O: IoObserver>(
        &mut self,
        m: &mut Machine<'_, Msx<'_, O>>,
        src: &Src<'_>,
        io: &mut dyn Io,
    ) -> bool {
        let total = persist::fw_total(m);
        if total == 0 {
            return false;
        }
        let mut pb = [0u8; io_svc::PATH_MAX];
        let k = persist::fw_path(src.machine, &mut pb);
        let Ok(path) = core::str::from_utf8(&pb[..k]) else {
            return false;
        };
        let cap = total.min(self.img.len());
        let Some(got) = io.read(path, &mut self.img[..cap]) else {
            return false;
        };
        got == total && persist::fw_load(m, &self.img[..got])
    }

    /// 켤 때: 모든 카트리지 자리와 펌웨어 SRAM (9.0.23 `sram_load(q)` 반복 + `fw_sram_load`). 불러온 개수
    pub fn load_all<O: IoObserver>(
        &mut self,
        m: &mut Machine<'_, Msx<'_, O>>,
        src: &Src<'_>,
        io: &mut dyn Io,
    ) -> usize {
        let mut k = 0;
        for n in 0..CARTS_ALL {
            k += usize::from(self.load_cart(m, n, src, io));
        }
        k + usize::from(self.load_fw(m, src, io))
    }

    /// 카트리지 자리 `n` 를 저장한다 (9.0.23 `sram_save`: 바뀌었을 때만). 썼으면 `true`
    pub fn save_cart<O: IoObserver>(
        &mut self,
        m: &mut Machine<'_, Msx<'_, O>>,
        n: usize,
        src: &Src<'_>,
        io: &mut dyn Io,
    ) -> bool {
        self.due[n] = 0;
        if !persist::cart_dirty(m, n) {
            return false;
        }
        let mut pb = [0u8; io_svc::PATH_MAX];
        let Some((d, path)) = decl_path(m, n, src, &mut pb) else {
            return false;
        };
        let ok = match d.fmt {
            Fmt::Raw => persist::cart_bytes(m, n, &d).is_some_and(|data| io.write(path, data)),
            Fmt::Pac => {
                let Some(data) = persist::cart_bytes(m, n, &d) else {
                    return false;
                };
                let k = data.len().min(d.size as usize);
                self.img[..16].copy_from_slice(PAC_HDR);
                self.img[16..16 + k].copy_from_slice(&data[..k]);
                io.write(path, &self.img[..16 + k])
            }
            Fmt::Flash => {
                let Some(Some(c)) = m.dev.slots.carts.get(n) else {
                    return false;
                };
                let chip = c.rom_bytes(&m.mem);
                match persist::flash_image(c, chip, &mut self.img[..FL_IMAGE_MAX]) {
                    FlashSave::Fragments(len) => io.write(path, &self.img[..len]),
                    FlashSave::Whole => io.write(path, chip),
                }
            }
        };
        if ok {
            persist::clear_cart_dirty(m, n);
            self.saved += 1;
        } else {
            self.failed += 1;
        }
        ok
    }

    /// 기종 펌웨어 SRAM 저장 (9.0.23 `fw_sram_save`)
    pub fn save_fw<O: IoObserver>(
        &mut self,
        m: &mut Machine<'_, Msx<'_, O>>,
        src: &Src<'_>,
        io: &mut dyn Io,
    ) -> bool {
        self.fw_due = 0;
        if persist::fw_total(m) == 0 || !persist::fw_dirty(m) {
            return false;
        }
        let k = persist::fw_image(m, self.img);
        if k == 0 {
            return false;
        }
        let mut pb = [0u8; io_svc::PATH_MAX];
        let kn = persist::fw_path(src.machine, &mut pb);
        let Ok(path) = core::str::from_utf8(&pb[..kn]) else {
            return false;
        };
        let ok = io.write(path, &self.img[..k]);
        if ok {
            persist::clear_fw_dirty(m);
            self.saved += 1;
        } else {
            self.failed += 1;
        }
        ok
    }

    /// 끝낼 때·USB 를 뺄 때: 바뀐 것을 모두 (9.0.23 `sram_save_all`). 쓴 개수
    pub fn save_all<O: IoObserver>(
        &mut self,
        m: &mut Machine<'_, Msx<'_, O>>,
        src: &Src<'_>,
        io: &mut dyn Io,
    ) -> usize {
        let mut k = 0;
        for n in 0..CARTS_ALL {
            k += usize::from(self.save_cart(m, n, src, io));
        }
        k + usize::from(self.save_fw(m, src, io))
    }

    /// 걸어 둔 저장(`which`: 카트리지 자리, `None` = 펌웨어 SRAM)이 뒤늦게 실패: 다시 바뀐 것으로 두고 한참 뒤에 다시
    pub fn write_failed<O: IoObserver>(
        &mut self,
        m: &mut Machine<'_, Msx<'_, O>>,
        which: Option<usize>,
        now: u64,
        hz: u64,
    ) {
        self.saved = self.saved.saturating_sub(1);
        self.failed += 1;
        let retry = now + RETRY_SECS * hz;
        match which {
            Some(n) => {
                persist::mark_cart_dirty(m, n);
                self.due[n] = retry;
            }
            None => {
                persist::mark_fw_dirty(m);
                self.fw_due = retry;
            }
        }
    }

    /// 다음 [`Sram::tick`] 이 파일을 쓰게 되는가 (쓰기를 맡길 곳이 없는 길에서 미리 소리를 비우려고)
    pub fn due_now<O: IoObserver>(&self, m: &mut Machine<'_, Msx<'_, O>>, now: u64) -> bool {
        let ripe = |due: u64| due != 0 && now >= due;
        (ripe(self.fw_due) && persist::fw_dirty(m))
            || (0..CARTS_ALL).any(|n| ripe(self.due[n]) && persist::cart_dirty(m, n))
    }

    /// 프레임마다: 바뀐 지 2초(`hz` × 2 틱)가 지난 것을 **하나** 쓴다 (9.0.23 `sram_tick`; 걸어 둔 쓰기의 결과를 하나씩 받으려고).
    /// `now` = 지금 시각(틱). 썼으면 그것 (`Some(None)` = 펌웨어 SRAM)
    pub fn tick<O: IoObserver>(
        &mut self,
        m: &mut Machine<'_, Msx<'_, O>>,
        now: u64,
        hz: u64,
        src: &Src<'_>,
        io: &mut dyn Io,
    ) -> Option<Option<usize>> {
        if persist::fw_dirty(m) {
            if self.fw_due == 0 {
                self.fw_due = now + 2 * hz;
            }
            if now >= self.fw_due {
                if self.save_fw(m, src, io) {
                    return Some(None);
                }
                if persist::fw_dirty(m) {
                    self.fw_due = now + RETRY_SECS * hz; // 쓰기 실패: 바뀐 채로 두고 한참 뒤에 다시 (프레임마다 막는 쓰기를 되풀이하지 않게)
                }
            }
        } else {
            self.fw_due = 0;
        }
        for n in 0..CARTS_ALL {
            if !persist::cart_dirty(m, n) {
                self.due[n] = 0;
                continue;
            }
            if self.due[n] == 0 {
                self.due[n] = now + 2 * hz;
            }
            if now >= self.due[n] {
                if self.save_cart(m, n, src, io) {
                    return Some(Some(n));
                }
                if persist::cart_dirty(m, n) {
                    self.due[n] = now + RETRY_SECS * hz; // 쓰기 실패: 바뀐 채로 두고 한참 뒤에 다시
                }
            }
        }
        None
    }
}

/// 이 자리의 저장 파일 경로 (진단·시험용)
pub fn cart_file<O: IoObserver>(
    m: &Machine<'_, Msx<'_, O>>,
    n: usize,
    src: &Src<'_>,
    out: &mut [u8; io_svc::PATH_MAX],
) -> usize {
    let (rom, special) = rom_of(src, n);
    let Some(d) = persist::cart_decl(m, n, rom.is_some(), special) else {
        return 0;
    };
    persist::file_path(&d, rom.unwrap_or(""), out)
}

