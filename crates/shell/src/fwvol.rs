// made in Kim.T.W. 수정일 : 2026-12-30
//! 펌웨어 길 파일 읽기 (A묶음 G4·G5): 부팅 USB 를 넘겨받지 않고(`UsbIo=0`), 펌웨어가 이미 붙여 둔 저장장치로 롬·디스크를 고르고 읽는다.
//!
//! 9.0.23 C 판과 같은 방식 — 펌웨어 USB 스택(UsbIo)과 파일 시스템(SimpleFS)·BlockIo 만 쓰므로 EHCI·OHCI·UHCI·xHCI 어느 컨트롤러든 된다.
//! - 볼륨 여러 개: 모든 SimpleFS 손잡이를 모아 목록을 만든다(부팅 USB 가 맨 앞 = 기본 선택).
//! - exFAT 폴백: 펌웨어가 SimpleFS 를 못 붙인 exFAT 는 BlockIo 로 원시 읽기 + `fs` 크레이트(C 의 `exfatfs.c` 507줄에 해당)로 읽는다. 읽기 전용.
//! - 메뉴 키: PS/2 + 펌웨어 USB 키보드(`hal::uefi::usbkbd`)를 HID 보고로 바꿔 메뉴(`usbmenu`)에 준다.
//! - Multimedia 의 USB 직접 접근(`FwUsbHost` = `msx_core::mmusb::UsbHost`): 넘겨받은 USB 없이 영상·MP3 를 읽는다.
//!   펌웨어 호출은 메인 코어에서 막히는(블로킹) 호출이라 **읽기 크기를 제한하고(조각 16 KiB, 미리 읽기 64 KiB) 프레임 끝에서 mmvid 가 부를 때만** 읽는다.
#![allow(unsafe_code)] // 펌웨어 BlockIo 반송 버퍼·볼륨 목록을 날 포인터로 빌려 기계(mmvid)와 나눔 — P5 hal 타입화(BlockDev 트레이트)에서 hal 로

use crate::usbmenu::{SAVE_STEP, SaveRes, Vol};
use fs::{BlockRead, BlockWrite, Error, IoError};
use hal::BspToken;
use hal::uefi::blk::BlockDev;
use hal::uefi::sfs;
use io_svc::Store;
use io_svc::dirent::{self, Kind};
use msx_core::mmusb::{NAME_LEN, UsbEnt, UsbHost, UsbVol};
use shell::menu;

/// 한 번에 펌웨어에서 읽는 최대 크기(바이트) — 한 호출이 프레임 시간(16.7 ms)을 먹지 않게 (USB 2.0 막대 기준 약 1 ms)
pub const READ_CHUNK: usize = 16 << 10;
/// Multimedia 읽기에서 한 번 더 읽어 두는 크기 — 순서대로 읽는 영상·음악은 대부분 이 안에서 답한다
const READ_AHEAD: usize = 64 << 10;
/// 볼륨 수 한도
pub const MAX_VOLS: usize = 8;
/// 메뉴가 쓰는 경로 길이 (넘겨받은 USB 의 서비스 한도와 같음, 상자도 같음)
const PATH_LIMIT: usize = io_svc::PATH_MAX;

// ---- 펌웨어 SimpleFS 를 `io_svc::Store` 로 (읽기·쓰기)

/// 쓰기 실패 이유를 `fs::Error::Unsupported`/`Corrupt` 의 글로 구분한다 (아래 `save_res`·`werr_code` 가 되돌려 읽음)
pub const MSG_RO: &str = "write-protected";
pub const MSG_FW: &str = "firmware cannot write this file system";
pub const MSG_VERIFY: &str = "write verify mismatch";

/// 펌웨어 쓰기 오류 → `fs` 크레이트 오류
fn werr_to_fs(e: sfs::WriteErr) -> Error {
    use sfs::WriteErr as W;
    match e {
        W::Name => Error::InvalidName,
        W::NotFound => Error::NotFound,
        W::Full => Error::NoSpace,
        W::ReadOnly | W::Denied => Error::Unsupported(MSG_RO),
        W::Unsupported => Error::Unsupported(MSG_FW),
        W::WrongKind => Error::WrongKind,
        W::Verify => Error::Corrupt(MSG_VERIFY),
        W::Io(_) => Error::Io,
    }
}

struct SfsStore(sfs::Vol);

impl Store for SfsStore {
    fn size(&mut self, path: &str) -> Result<u64, Error> {
        self.0.size(path).ok_or(Error::NotFound)
    }

    fn read(&mut self, path: &str, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        match self.0.read_at(path, offset, out) {
            Ok(n) => Ok(n),
            Err(0) => Err(Error::NotFound),
            Err(_) => Err(Error::Io),
        }
    }

    /// 통째로 쓴다(없는 폴더는 만듦). 펌웨어 SimpleFS 는 제자리 덮어쓰기라 "끊겨도 옛것 또는 새것"은 아니지만, 쓰기 전에 빈 용량을 보고 쓴 뒤 크기·내용을 다시 읽어 확인한다.
    fn save(&mut self, path: &str, data: &[u8]) -> Result<(), Error> {
        self.0.write_file(path, data, true).map_err(werr_to_fs)
    }

    /// 있는 파일의 `offset` 부터 크기를 안 바꾸고 덮어쓴다(범위가 끝을 넘으면 `OutOfRange` — `Store` 규약)
    fn write_at(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<(), Error> {
        let size = self.0.size(path).ok_or(Error::NotFound)?;
        if offset
            .checked_add(data.len() as u64)
            .is_none_or(|e| e > size)
        {
            return Err(Error::OutOfRange);
        }
        self.0.write_at(path, offset, data).map_err(werr_to_fs)
    }

    fn mkdir(&mut self, path: &str) -> Result<(), Error> {
        self.0.mkdir(path, false).map_err(werr_to_fs)
    }

    fn remove(&mut self, path: &str) -> Result<(), Error> {
        self.0.delete(path, false).map_err(werr_to_fs)
    }

    fn list(&mut self, path: &str, skip: u32, out: &mut [u8]) -> Result<(u32, usize, bool), Error> {
        let (mut seen, mut count, mut used, mut more) = (0u32, 0u32, 0usize, false);
        let ok = self.0.list(path, |name, is_dir, size, mtime| {
            seen += 1;
            if seen <= skip {
                return true;
            }
            let kind = if is_dir { Kind::Dir } else { Kind::File };
            match dirent::pack_at(&mut out[used..], kind, size, mtime, name) {
                Some(n) => {
                    used += n;
                    count += 1;
                    true
                }
                // 이름이 255 바이트를 넘는 항목은 뺀다(자리가 모자란 것과 구분)
                None if name.len() > io_svc::NAME_BYTES => true,
                None => {
                    more = true;
                    false
                }
            }
        });
        if ok {
            Ok((count, used, more))
        } else {
            Err(Error::NotFound)
        }
    }
}

// ---- BlockIo → `fs` 크레이트 (exFAT 폴백, 읽기 전용)

/// 읽기용 임시 버퍼(펌웨어 BlockIo 는 정렬된 버퍼를 좋아함) 크기
const BOUNCE: usize = 64 << 10;

/// 펌웨어 블록 장치 하나를 512 바이트 섹터 읽기로 보이게 하는 어댑터. 쓰기는 늘 실패.
pub struct BlkRd {
    dev: BlockDev,
    t: *const BspToken,
    /// 모든 어댑터가 나눠 쓰는 임시 버퍼(4 KiB 정렬, `BOUNCE` 바이트). 읽기는 순서대로 끝나므로 겹치지 않는다
    bounce: *mut u8,
}

impl BlockRead for BlkRd {
    fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), IoError> {
        let bs = self.dev.info.block_size as usize;
        if bs == 0 || !bs.is_multiple_of(512) || bs > BOUNCE || !buf.len().is_multiple_of(512) {
            return Err(IoError);
        }
        let mut off = lba.checked_mul(512).ok_or(IoError)?;
        let mut done = 0usize;
        // SAFETY: 부르는 쪽이 BSP 에서만 쓴다(`FwVols` 가 만든 어댑터).
        let t = unsafe { &*self.t };
        while done < buf.len() {
            let blk = off / bs as u64;
            let in_blk = (off % bs as u64) as usize;
            let want = buf.len() - done;
            let nblk = (in_blk + want).div_ceil(bs).min(BOUNCE / bs);
            // SAFETY: bounce 는 BOUNCE 바이트 영역이고 nblk*bs ≤ BOUNCE.
            let tmp = unsafe { core::slice::from_raw_parts_mut(self.bounce, nblk * bs) };
            if self.dev.read_sync(t, blk, tmp) != hal::uefi::SUCCESS {
                return Err(IoError);
            }
            let take = (nblk * bs - in_blk).min(want);
            buf[done..done + take].copy_from_slice(&tmp[in_blk..in_blk + take]);
            done += take;
            off += take as u64;
        }
        Ok(())
    }
}

/// `BlkRd` 쓰기 검증이 "쓴 것과 다시 읽은 것이 다름"을 본 횟수 (0 이어야 정상 — 진단·시험에서 읽음)
pub static BLK_VERIFY_FAIL: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

impl BlockWrite for BlkRd {
    /// BlockIo 로 쓴다(exFAT·FAT 폴백 볼륨). 안전장치: 장치 블록이 섹터(512)보다 크거나 쓰는 범위가 블록 경계에 안 맞으면 먼저 읽어 합쳐 쓰고(읽기-고치기-쓰기),
    /// **쓴 뒤 같은 범위를 다시 읽어 비교**한다. 다르면 `IoError`(위에서 올라가 사용자에게 오류로 알림). 쓰기 보호 장치는 펌웨어 호출 없이 거절.
    fn write(&mut self, lba: u64, buf: &[u8]) -> Result<(), IoError> {
        let bs = self.dev.info.block_size as usize;
        if self.dev.info.read_only
            || bs == 0
            || !bs.is_multiple_of(512)
            || bs > BOUNCE
            || !buf.len().is_multiple_of(512)
        {
            return Err(IoError);
        }
        let mut off = lba.checked_mul(512).ok_or(IoError)?;
        let mut done = 0usize;
        // SAFETY: 부르는 쪽이 BSP 에서만 쓴다(`FwVols` 가 만든 어댑터).
        let t = unsafe { &*self.t };
        while done < buf.len() {
            let blk = off / bs as u64;
            let in_blk = (off % bs as u64) as usize;
            let want = buf.len() - done;
            let nblk = (in_blk + want).div_ceil(bs).min(BOUNCE / bs);
            // SAFETY: bounce 는 BOUNCE 바이트 영역이고 nblk*bs ≤ BOUNCE.
            let tmp = unsafe { core::slice::from_raw_parts_mut(self.bounce, nblk * bs) };
            let take = (nblk * bs - in_blk).min(want);
            if in_blk != 0 || take != nblk * bs {
                // 블록 일부만 바꾼다: 지금 내용을 먼저 읽어 둔다
                if self.dev.read_sync(t, blk, tmp) != hal::uefi::SUCCESS {
                    return Err(IoError);
                }
            }
            tmp[in_blk..in_blk + take].copy_from_slice(&buf[done..done + take]);
            if self.dev.write_sync(t, blk, tmp) != hal::uefi::SUCCESS {
                return Err(IoError);
            }
            // 검증: 다시 읽어 쓴 부분이 같은지
            if self.dev.read_sync(t, blk, tmp) != hal::uefi::SUCCESS {
                return Err(IoError);
            }
            if tmp[in_blk..in_blk + take] != buf[done..done + take] {
                BLK_VERIFY_FAIL.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
                return Err(IoError);
            }
            done += take;
            off += take as u64;
        }
        Ok(())
    }
    fn flush(&mut self) -> Result<(), IoError> {
        // SAFETY: 위와 같다.
        let t = unsafe { &*self.t };
        if self.dev.info.read_only || self.dev.flush_sync(t) == hal::uefi::SUCCESS {
            Ok(())
        } else {
            Err(IoError)
        }
    }
}

type RawVol = fs::volume::Volume<BlkRd>;

// ---- 볼륨 모음

enum Back {
    Sfs(&'static mut SfsStore),
    Raw(&'static mut RawVol),
}

struct Ent {
    back: Back,
    name: [u8; 56],
    nlen: usize,
    /// 쓰기 보호(볼륨·장치) — 쓰기는 펌웨어를 부르기 전에 거절하고 "쓰기 보호"로 알린다
    ro: bool,
}

/// 펌웨어 길의 볼륨 모음 + 메뉴 키 입력. 한 번 만들어 프로그램이 끝날 때까지 쓴다(메인 코어 전용).
pub struct FwVols {
    ents: [Option<Ent>; MAX_VOLS],
    n: usize,
    cur: usize,
    q: [[u8; 8]; 16],
    qh: usize,
    qt: usize,
    prev_usb: [[u8; 8]; 8],
    ps2_present: bool,
    t: *const BspToken,
    /// 진단: 볼륨 목록 만들기에서 본 것
    pub n_sfs: usize,
    pub n_raw: usize,
}

fn put_name(label: &[u8], tag: &str, out: &mut [u8; 56]) -> usize {
    let mut n = 0usize;
    let base: &[u8] = if label.is_empty() { b"NO NAME" } else { label };
    for part in [base, b" [", tag.as_bytes(), b"]"] {
        // 한글이 중간에서 잘리지 않게: 이름 조각은 글자 경계까지만
        let mut take = part.len().min(out.len() - n);
        while take > 0 && take < part.len() && (part[take] & 0xC0) == 0x80 {
            take -= 1;
        }
        out[n..n + take].copy_from_slice(&part[..take]);
        n += take;
    }
    n
}

impl FwVols {
    /// 펌웨어가 보여 주는 볼륨을 모두 모은다. `ps2_present` = 8042 가 있다. 하나도 없어도 만들어진다(`count() == 0`).
    pub fn scan(t: &BspToken, ps2_present: bool) -> Option<&'static mut FwVols> {
        let mem = hal::uefi::alloc_pages(t, core::mem::size_of::<FwVols>() + 64, false)?;
        let p = mem.as_mut_ptr().cast::<FwVols>();
        // SAFETY: 방금 받은 새 영역(정렬 4 KiB, 크기 충분, 프로그램이 끝날 때까지 안 돌려줌)에 한 번만 쓴다.
        let v: &'static mut FwVols = unsafe {
            p.write(FwVols {
                ents: [const { None }; MAX_VOLS],
                n: 0,
                cur: 0,
                q: [[0; 8]; 16],
                qh: 0,
                qt: 0,
                prev_usb: [[0; 8]; 8],
                ps2_present,
                t: t as *const BspToken,
                n_sfs: 0,
                n_raw: 0,
            });
            &mut *p
        };
        v.collect(t);
        Some(v)
    }

    fn collect(&mut self, t: &BspToken) {
        // 1) 펌웨어 SimpleFS 볼륨 (부팅 장치가 맨 앞)
        let mut hs = [sfs::VolHandle {
            handle: core::ptr::null_mut(),
            boot: false,
            usb: false,
        }; MAX_VOLS];
        let k = sfs::volumes(t, &mut hs);
        for h in &hs[..k] {
            if self.n >= MAX_VOLS {
                break;
            }
            let Some(vol) = sfs::Vol::open(t, h.handle) else {
                continue;
            };
            let mut label = [0u8; 40];
            let ln = vol.label(&mut label);
            let ro = vol.read_only();
            let Some(mem) = hal::uefi::alloc_pages(t, core::mem::size_of::<SfsStore>() + 64, false)
            else {
                break;
            };
            let sp = mem.as_mut_ptr().cast::<SfsStore>();
            // SAFETY: 위와 같다(새 영역에 한 번 쓰기).
            let st: &'static mut SfsStore = unsafe {
                sp.write(SfsStore(vol));
                &mut *sp
            };
            let mut name = [0u8; 56];
            let nlen = put_name(
                &label[..ln],
                if h.boot {
                    "boot"
                } else if h.usb {
                    "USB"
                } else {
                    "disk"
                },
                &mut name,
            );
            self.ents[self.n] = Some(Ent {
                back: Back::Sfs(st),
                name,
                nlen,
                ro,
            });
            self.n += 1;
            self.n_sfs += 1;
        }
        // 2) 펌웨어가 SimpleFS 를 못 붙인 exFAT(그리고 SimpleFS 가 하나도 없으면 FAT 도) — BlockIo 로 직접
        let mut devs = [const { None }; 24];
        let nd = hal::uefi::blk::block_devices(t, &mut devs);
        let mut bounce: *mut u8 = core::ptr::null_mut();
        for d in devs[..nd].iter().flatten() {
            if self.n >= MAX_VOLS {
                break;
            }
            let i = &d.info;
            // 디스크 전체(파티션 아님) 중 꽂힌 USB·이동식, SimpleFS 가 없는 것
            if i.partition
                || !i.present
                || !(i.bus == hal::uefi::blk::Bus::Usb || i.removable)
                || sfs::has_sfs(t, d.handle)
            {
                continue;
            }
            if bounce.is_null() {
                match hal::uefi::alloc_pages(t, BOUNCE, false) {
                    Some(b) => bounce = b.as_mut_ptr(),
                    None => break,
                }
            }
            let rd = BlkRd {
                dev: *d,
                t: t as *const BspToken,
                bounce,
            };
            let Ok(vol) = RawVol::mount(rd) else { continue };
            if !vol.is_exfat() && self.n_sfs > 0 {
                continue; // FAT 는 펌웨어가 붙여 주는 쪽이 정상 (SimpleFS 가 이미 있으면 중복이라 뺌)
            }
            let tag = if vol.is_exfat() { "exFAT" } else { "raw" };
            let ro = i.read_only;
            let Some(mem) = hal::uefi::alloc_pages(t, core::mem::size_of::<RawVol>() + 64, false)
            else {
                break;
            };
            let rp = mem.as_mut_ptr().cast::<RawVol>();
            // SAFETY: 위와 같다(새 영역에 한 번 쓰기).
            let rv: &'static mut RawVol = unsafe {
                rp.write(vol);
                &mut *rp
            };
            let mut name = [0u8; 56];
            let nlen = put_name(b"", tag, &mut name);
            self.ents[self.n] = Some(Ent {
                back: Back::Raw(rv),
                name,
                nlen,
                ro,
            });
            self.n += 1;
            self.n_raw += 1;
        }
    }

    pub fn count(&self) -> usize {
        self.n
    }

    fn store(&mut self) -> Option<&mut dyn Store> {
        match &mut self.ents.get_mut(self.cur)?.as_mut()?.back {
            Back::Sfs(s) => Some(&mut **s),
            Back::Raw(r) => Some(&mut **r),
        }
    }

    fn store_at(&mut self, i: usize) -> Option<&mut dyn Store> {
        match &mut self.ents.get_mut(i)?.as_mut()?.back {
            Back::Sfs(s) => Some(&mut **s),
            Back::Raw(r) => Some(&mut **r),
        }
    }

    /// 볼륨 `i` 에 쓸 수 있는가 (쓰기 보호가 아님). 없는 번호는 거짓
    pub fn writable(&self, i: usize) -> bool {
        self.ents
            .get(i)
            .and_then(|e| e.as_ref())
            .is_some_and(|e| !e.ro)
    }

    /// 지금 고른 볼륨에 쓰기 연산 하나(폴더 만들기·지우기). 쓰기 보호면 펌웨어를 부르기 전에 거절
    fn op_cur(&mut self, f: impl FnOnce(&mut dyn Store) -> Result<(), Error>) -> SaveRes {
        let i = self.cur;
        if !self.writable(i) {
            return SaveRes::ReadOnly;
        }
        let v0 = BLK_VERIFY_FAIL.load(core::sync::atomic::Ordering::Relaxed);
        let Some(s) = self.store_at(i) else {
            return SaveRes::NoFolder;
        };
        match f(s) {
            Ok(()) => SaveRes::Saved,
            Err(e) => save_res(
                e,
                BLK_VERIFY_FAIL.load(core::sync::atomic::Ordering::Relaxed) != v0,
            ),
        }
    }

    /// 볼륨 `i` 의 `path` 에 통째로 쓴다. 쓰기 보호면 펌웨어를 부르기 전에 거절. 돌려주는 값: 실패 이유(`save_res` 로 풀어 씀)
    fn save_to(&mut self, i: usize, path: &str, data: &[u8]) -> Result<(), (Error, bool)> {
        if !self.writable(i) {
            return Err((Error::Unsupported(MSG_RO), false));
        }
        let v0 = BLK_VERIFY_FAIL.load(core::sync::atomic::Ordering::Relaxed);
        let r = self
            .store_at(i)
            .ok_or((Error::NotFound, false))?
            .save(path, data);
        r.map_err(|e| {
            (
                e,
                BLK_VERIFY_FAIL.load(core::sync::atomic::Ordering::Relaxed) != v0,
            )
        })
    }

    /// 쌓인 키를 큐에 모은다 (PS/2 → HID 보고, USB 키보드 보고 그대로)
    fn pump_keys(&mut self) {
        // SAFETY: BSP 에서만 부른다.
        let t = unsafe { &*self.t };
        let mut tmp = [[0u8; 8]; 16];
        let mut nt = 0usize;
        {
            let mut push = |r: [u8; 8]| {
                if nt < tmp.len() {
                    tmp[nt] = r;
                    nt += 1;
                }
            };
            static EXT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
            let mut ext = EXT.load(core::sync::atomic::Ordering::Relaxed);
            hal::uefi::ps2::poll(t, |b| {
                let hid = menu::ps2_key(&mut ext, b);
                if hid != 0 {
                    push([0, 0, hid, 0, 0, 0, 0, 0]);
                    push([0; 8]);
                }
            });
            EXT.store(ext, core::sync::atomic::Ordering::Relaxed);
            let pu = &mut self.prev_usb;
            hal::uefi::usbkbd::poll(t, |i, r| {
                pu[i & 7] = *r;
                push(*r);
            });
        }
        for r in &tmp[..nt] {
            let next = (self.qh + 1) % self.q.len();
            if next != self.qt {
                self.q[self.qh] = *r;
                self.qh = next;
            }
        }
    }
}

/// 쓰기 오류 → 저장 결과. `verify_failed` = 이번 쓰기 도중 BlockIo 검증이 다름을 봤다(이 경우 `Io` 를 `Verify` 로)
fn save_res(e: Error, verify_failed: bool) -> SaveRes {
    match e {
        Error::NoSpace | Error::DirFull => SaveRes::NoSpace,
        Error::NotFound => SaveRes::NoFolder,
        Error::InvalidName | Error::OutOfRange => SaveRes::Path,
        Error::Unsupported(m) if m == MSG_RO => SaveRes::ReadOnly,
        Error::Unsupported(_) => SaveRes::Fs,
        Error::Corrupt(m) if m == MSG_VERIFY => SaveRes::Verify,
        Error::Io if verify_failed => SaveRes::Verify,
        Error::Io => SaveRes::Usb,
        _ => SaveRes::Fail,
    }
}

/// 쓰기 오류 → `UsbHost::write_error` 번호
fn werr_code(e: Error, verify_failed: bool) -> u8 {
    use msx_core::mmusb::{WERR_FULL, WERR_IO, WERR_PATH, WERR_RO, WERR_UNSUPPORTED, WERR_VERIFY};
    match save_res(e, verify_failed) {
        SaveRes::NoSpace => WERR_FULL,
        SaveRes::ReadOnly => WERR_RO,
        SaveRes::Fs => WERR_UNSUPPORTED,
        SaveRes::Path | SaveRes::NoFolder => WERR_PATH,
        SaveRes::Verify => WERR_VERIFY,
        _ => WERR_IO,
    }
}

impl Vol for FwVols {
    fn kbd_present(&mut self) -> bool {
        self.ps2_present || hal::uefi::usbkbd::count() > 0
    }

    fn key(&mut self) -> Option<[u8; 8]> {
        if self.qh == self.qt {
            self.pump_keys();
        }
        if self.qh == self.qt {
            return None;
        }
        let r = self.q[self.qt];
        self.qt = (self.qt + 1) % self.q.len();
        Some(r)
    }

    fn list(&mut self, _tsc_hz: u64, path: &str, out: &mut [u8]) -> Option<usize> {
        let (_, used, _) = self.store()?.list(path, 0, out).ok()?;
        Some(used)
    }

    fn list_from(
        &mut self,
        _tsc_hz: u64,
        path: &str,
        skip: u32,
        out: &mut [u8],
    ) -> Option<(u32, usize, bool)> {
        self.store()?.list(path, skip, out).ok()
    }

    fn size(&mut self, _tsc_hz: u64, path: &str, _out: &mut [u8]) -> Option<u64> {
        self.store()?.size(path).ok()
    }

    fn read(
        &mut self,
        _tsc_hz: u64,
        _tag: u32,
        path: &str,
        off: u64,
        len: usize,
        out: &mut [u8],
    ) -> Option<usize> {
        let len = len.min(out.len());
        let mut done = 0usize;
        // 한 호출을 READ_CHUNK 씩 (펌웨어 호출 하나가 너무 오래 막지 않게)
        while done < len {
            let n = (len - done).min(READ_CHUNK);
            let got = self
                .store()?
                .read(path, off + done as u64, &mut out[done..done + n])
                .ok()?;
            done += got;
            if got < n {
                break;
            }
        }
        Some(done)
    }

    /// 설정·SRAM·스크린샷·상태 …의 저장: **부팅 볼륨(0 번)** 에 통째로 쓴다 (옵트인 없이 기본). 펌웨어 SimpleFS 볼륨은 펌웨어 파일 쓰기(없는 폴더는 만듦, 빈 용량 확인, 쓴 뒤 다시 읽어 확인),
    /// 펌웨어가 못 붙인 exFAT 는 BlockIo 로 직접(`fs` 크레이트, 섹터마다 쓴 뒤 다시 읽어 확인). 쓰기 보호·FAT12·경로 오류는 이유가 구분된 실패로 돌려준다.
    fn save(&mut self, _tsc_hz: u64, path: &str, data: &[u8], _out: &mut [u8]) -> SaveRes {
        match self.save_to(0, path, data) {
            Ok(()) => SaveRes::Saved,
            Err((e, vf)) => save_res(e, vf),
        }
    }

    /// 부팅 볼륨에 한 조각씩: 첫 조각은 파일을 새로 쓰고(폴더 만들기·빈 용량 확인 포함) 다음 조각은 끝에 이어 쓴다. 조각 사이에 메인 고리가 프레임을 돌린다.
    /// 펌웨어가 못 붙인 볼륨(BlockIo 직접)은 이어 쓰기가 없어 한 번에 쓴다
    fn save_step(&mut self, path: &str, data: &[u8], off: &mut usize) -> Option<SaveRes> {
        let sfs_boot = matches!(
            self.ents.first().and_then(|e| e.as_ref()).map(|e| &e.back),
            Some(Back::Sfs(_))
        );
        if !sfs_boot || !self.writable(0) {
            return Some(match self.save_to(0, path, data) {
                Ok(()) => SaveRes::Saved,
                Err((e, vf)) => save_res(e, vf),
            });
        }
        let Some(Back::Sfs(s)) = self
            .ents
            .first_mut()
            .and_then(|e| e.as_mut())
            .map(|e| &mut e.back)
        else {
            return Some(SaveRes::NoFolder);
        };
        let n = (data.len() - *off).min(SAVE_STEP);
        let part = &data[*off..*off + n];
        let r = if *off == 0 {
            if n < data.len() && !s.0.room_for(path, data.len() as u64) {
                return Some(SaveRes::NoSpace);
            }
            s.0.write_file(path, part, true)
        } else {
            s.0.write_at(path, *off as u64, part)
        };
        if let Err(e) = r {
            return Some(save_res(werr_to_fs(e), false));
        }
        *off += n;
        (*off >= data.len()).then_some(SaveRes::Saved)
    }

    /// 지금 고른 볼륨에 통째로 저장 (파일 관리자가 다른 USB 에 복사할 때)
    fn save_cur(&mut self, _tsc_hz: u64, path: &str, data: &[u8], _out: &mut [u8]) -> SaveRes {
        match self.save_to(self.cur, path, data) {
            Ok(()) => SaveRes::Saved,
            Err((e, vf)) => save_res(e, vf),
        }
    }

    fn mkdir(&mut self, _tsc_hz: u64, path: &str, _out: &mut [u8]) -> SaveRes {
        self.op_cur(|s| s.mkdir(path))
    }

    fn remove(&mut self, _tsc_hz: u64, path: &str, _out: &mut [u8]) -> SaveRes {
        self.op_cur(|s| s.remove(path))
    }

    fn path_max(&self) -> usize {
        PATH_LIMIT
    }

    fn vol_count(&self) -> usize {
        self.n
    }

    fn vol_name(&self, i: usize) -> &str {
        self.ents.get(i).and_then(|e| e.as_ref()).map_or("?", |e| {
            core::str::from_utf8(&e.name[..e.nlen]).unwrap_or("?")
        })
    }

    fn vol_cur(&self) -> usize {
        self.cur
    }

    fn vol_select(&mut self, i: usize) {
        if i < self.n {
            self.cur = i;
        }
    }
}

// ---- Multimedia 의 USB 직접 접근 (넘겨받은 USB 없이)

/// 미리 읽어 둔 조각 하나: (볼륨, 경로, 시작 위치, 길이)
struct Ra {
    buf: &'static mut [u8],
    vol: usize,
    path: [u8; io_svc::PATH_MAX],
    plen: usize,
    off: u64,
    len: usize,
}

impl Ra {
    fn hit(&self, vol: usize, p: &str, off: u64, n: usize) -> Option<usize> {
        (self.len > 0
            && self.vol == vol
            && self.plen == p.len()
            && self.path[..self.plen] == *p.as_bytes()
            && off >= self.off
            && off + n as u64 <= self.off + self.len as u64)
            .then(|| (off - self.off) as usize)
    }
}

/// `msx_core::mmusb::UsbHost` 의 펌웨어 길 구현. 볼륨마다 `0:` `1:` … 이름으로 보인다(경로 `0:/폴더/파일`).
pub struct FwUsbHost {
    v: *mut FwVols,
    scratch: &'static mut [u8],
    /// 미리 읽어 둔 조각 둘(영상 읽는 자리와 소리 읽는 자리가 번갈아 와도 서로 안 밀어내게 — 돌려 쓴다)
    ra: [Ra; 2],
    ra_next: usize,
    tsc_hz: u64,
    /// 진단: 펌웨어를 부른 횟수 · 읽은 바이트 · 가장 오래 걸린 한 번(µs) · 전체 걸린 시간(µs) · 미리 읽기에서 답한 횟수
    pub reads: u32,
    pub bytes: u64,
    pub slow_us: u32,
    pub total_us: u64,
    pub hits: u32,
    pub fails: u32,
    /// 마지막 쓰기 실패 이유 (`msx_core::mmusb::WERR_*`, 성공하면 0)
    werr: u8,
    /// 진단: 쓰기 성공·실패 수
    pub wr_ok: u32,
    pub wr_fail: u32,
}

impl FwUsbHost {
    pub fn new(t: &BspToken, v: *mut FwVols, tsc_hz: u64) -> Option<&'static mut FwUsbHost> {
        let scratch = hal::uefi::alloc_pages(t, io_boot::CH, false)?;
        let ra0 = hal::uefi::alloc_pages(t, READ_AHEAD, false)?;
        let ra1 = hal::uefi::alloc_pages(t, READ_AHEAD, false)?;
        let mem = hal::uefi::alloc_pages(t, core::mem::size_of::<FwUsbHost>() + 64, false)?;
        let p = mem.as_mut_ptr().cast::<FwUsbHost>();
        // SAFETY: 방금 받은 새 영역에 한 번 쓰고 프로그램이 끝날 때까지 안 돌려준다.
        unsafe {
            p.write(FwUsbHost {
                v,
                scratch,
                ra: [
                    Ra {
                        buf: ra0,
                        vol: 0,
                        path: [0; io_svc::PATH_MAX],
                        plen: 0,
                        off: 0,
                        len: 0,
                    },
                    Ra {
                        buf: ra1,
                        vol: 0,
                        path: [0; io_svc::PATH_MAX],
                        plen: 0,
                        off: 0,
                        len: 0,
                    },
                ],
                ra_next: 0,
                tsc_hz,
                reads: 0,
                bytes: 0,
                slow_us: 0,
                total_us: 0,
                hits: 0,
                fails: 0,
                werr: 0,
                wr_ok: 0,
                wr_fail: 0,
            });
            Some(&mut *p)
        }
    }

    fn fv(&mut self) -> &mut FwVols {
        // SAFETY: `v` 는 `FwVols::scan` 이 만든 프로그램 수명의 영역이고, 메인 코어가 기계를 돌리는 동안에만 불린다(메뉴·키 읽기와 겹치지 않음).
        unsafe { &mut *self.v }
    }

    fn us(&self, a: u64, b: u64) -> u32 {
        (b.saturating_sub(a) * 1_000_000 / self.tsc_hz.max(1)).min(u64::from(u32::MAX)) as u32
    }

    /// `0:/a/b` → (볼륨 번호, `a/b`)
    fn split(path: &[u8]) -> Option<(usize, &str)> {
        let (vol, rest) = match path {
            [d @ b'0'..=b'9', b':', rest @ ..] => (usize::from(d - b'0'), rest),
            rest => (0, rest),
        };
        let s = core::str::from_utf8(rest).ok()?;
        Some((vol, s.trim_start_matches(['/', '\\'])))
    }
}

impl UsbHost for FwUsbHost {
    fn vols(&mut self, out: &mut [UsbVol]) -> i32 {
        let n = self.fv().count().min(out.len());
        for (i, o) in out.iter_mut().enumerate().take(n) {
            let key = [b'0' + (i as u8).min(9), b':'];
            let v = self.fv();
            o.set(
                v.vol_name(i),
                core::str::from_utf8(&key).unwrap_or("0:"),
                i == 0,
            );
        }
        n as i32
    }

    fn list(&mut self, dir: &[u8], out: &mut [UsbEnt]) -> i32 {
        let Some((vi, path)) = Self::split(dir) else {
            return -1;
        };
        let mut skip = 0u32;
        let mut n = 0usize;
        loop {
            let v = unsafe { &mut *self.v };
            let Some(s) = v.store_at(vi) else { return -1 };
            let Ok((count, used, more)) = s.list(path, skip, self.scratch) else {
                return if n > 0 { n as i32 } else { -1 };
            };
            for e in dirent::entries(&self.scratch[..used]) {
                if n >= out.len() {
                    break;
                }
                if e.name.len() >= NAME_LEN {
                    continue;
                }
                if out[n].set(
                    e.name,
                    e.kind == Kind::Dir,
                    e.size.min(u64::from(u32::MAX)) as u32,
                ) {
                    n += 1;
                }
            }
            skip += count;
            if !more || count == 0 || n >= out.len() {
                break;
            }
        }
        n as i32
    }

    fn list_range(&mut self, dir: &[u8], skip: u32, out: &mut [UsbEnt]) -> Option<(usize, u32)> {
        let (vi, path) = Self::split(dir)?;
        let (mut stored, mut consumed) = (0usize, 0u32);
        loop {
            let v = unsafe { &mut *self.v };
            let s = v.store_at(vi)?;
            let Ok((count, used, more)) = s.list(path, skip + consumed, self.scratch) else {
                return if consumed > 0 {
                    Some((stored, consumed))
                } else {
                    None
                };
            };
            let mut seen = 0u32;
            for e in dirent::entries(&self.scratch[..used]) {
                if stored >= out.len() {
                    break;
                }
                seen += 1;
                if e.name.len() >= NAME_LEN {
                    continue;
                }
                if out[stored].set(
                    e.name,
                    e.kind == Kind::Dir,
                    e.size.min(u64::from(u32::MAX)) as u32,
                ) {
                    stored += 1;
                }
            }
            consumed += seen;
            if stored >= out.len() || !more || count == 0 {
                break;
            }
        }
        Some((stored, consumed))
    }

    fn read_at(&mut self, path: &[u8], off: u32, buf: &mut [u8]) -> bool {
        if buf.is_empty() {
            return true;
        }
        let Some((vi, p)) = Self::split(path) else {
            return false;
        };
        // 미리 읽어 둔 조각(둘 중 하나) 안이면 거기서
        for k in 0..2 {
            if let Some(s) = self.ra[k].hit(vi, p, u64::from(off), buf.len()) {
                buf.copy_from_slice(&self.ra[k].buf[s..s + buf.len()]);
                self.hits += 1;
                return true;
            }
        }
        // 못 맞췄다: 이 요청부터 READ_AHEAD 까지 한 번에 읽어 두고(요청이 더 크면 그만큼) 거기서 답한다. 조각은 번갈아 갈아 끼운다
        let t0 = hal::time::tsc();
        let v = unsafe { &mut *self.v };
        let Some(st) = v.store_at(vi) else {
            return false;
        };
        let slot = self.ra_next;
        self.ra[slot].len = 0;
        let mut ok = true;
        let mut got_total = 0usize;
        if buf.len() >= READ_AHEAD {
            // 큰 요청은 곧바로 buf 로 (조각 READ_CHUNK)
            let mut done = 0usize;
            while done < buf.len() {
                let n = (buf.len() - done).min(READ_CHUNK);
                match st.read(p, u64::from(off) + done as u64, &mut buf[done..done + n]) {
                    Ok(g) if g == n => done += n,
                    _ => {
                        ok = false;
                        break;
                    }
                }
            }
            got_total = done;
        } else {
            let ra = &mut self.ra[slot];
            let mut done = 0usize;
            while done < READ_AHEAD {
                let n = (READ_AHEAD - done).min(READ_CHUNK);
                match st.read(p, u64::from(off) + done as u64, &mut ra.buf[done..done + n]) {
                    Ok(g) => {
                        done += g;
                        if g < n {
                            break; // 파일 끝
                        }
                    }
                    Err(_) => break,
                }
            }
            if done >= buf.len() {
                buf.copy_from_slice(&ra.buf[..buf.len()]);
                if p.len() <= ra.path.len() {
                    ra.path[..p.len()].copy_from_slice(p.as_bytes());
                    ra.plen = p.len();
                    ra.vol = vi;
                    ra.off = u64::from(off);
                    ra.len = done;
                    self.ra_next = 1 - slot;
                }
                got_total = buf.len();
            } else {
                ok = false;
            }
        }
        let t1 = hal::time::tsc();
        let us = self.us(t0, t1);
        self.reads += 1;
        self.bytes += got_total as u64;
        self.total_us += u64::from(us);
        self.slow_us = self.slow_us.max(us);
        if !ok {
            self.fails += 1;
        }
        ok
    }

    fn sep(&self) -> u8 {
        b'/'
    }

    fn now_ms(&mut self) -> Option<u32> {
        Some((hal::time::tsc() / (self.tsc_hz / 1000).max(1)) as u32)
    }

    /// 부팅 볼륨(`0:`)이 쓰기 보호가 아니면 쓸 수 있다 (가상 하드 폴더는 부팅 볼륨 안). 다른 볼륨의 쓰기 보호·exFAT 미지원은 쓸 때 실패 이유로 알린다
    fn can_write(&self) -> bool {
        // SAFETY: `fv()` 와 같은 이유 — 읽기만 한다.
        unsafe { &*self.v }.writable(0)
    }

    fn write_file(&mut self, path: &[u8], data: &[u8]) -> bool {
        let Some((vi, p)) = Self::split(path) else {
            return self.wfail(msx_core::mmusb::WERR_PATH);
        };
        // 낡은 미리 읽기 조각을 버린다 (방금 쓴 파일을 읽을 때 옛 내용이 나오지 않게)
        for r in &mut self.ra {
            r.len = 0;
        }
        let r = self.fv().save_to(vi, p, data);
        self.wdone(r)
    }

    fn make_dir(&mut self, path: &[u8]) -> bool {
        let Some((vi, p)) = Self::split(path) else {
            return self.wfail(msx_core::mmusb::WERR_PATH);
        };
        let r = if self.fv().writable(vi) {
            self.fv()
                .store_at(vi)
                .map_or(Err((Error::NotFound, false)), |s| {
                    s.mkdir(p).map_err(|e| (e, false))
                })
        } else {
            Err((Error::Unsupported(MSG_RO), false))
        };
        self.wdone(r)
    }

    fn delete_file(&mut self, path: &[u8]) -> bool {
        let Some((vi, p)) = Self::split(path) else {
            return self.wfail(msx_core::mmusb::WERR_PATH);
        };
        for r in &mut self.ra {
            r.len = 0;
        }
        let r = if self.fv().writable(vi) {
            self.fv()
                .store_at(vi)
                .map_or(Err((Error::NotFound, false)), |s| {
                    s.remove(p).map_err(|e| (e, false))
                })
        } else {
            Err((Error::Unsupported(MSG_RO), false))
        };
        self.wdone(r)
    }

    fn write_error(&self) -> u8 {
        self.werr
    }
}

impl FwUsbHost {
    fn wfail(&mut self, code: u8) -> bool {
        self.werr = code;
        self.wr_fail += 1;
        false
    }

    /// 쓰기 결과를 기록하고 `true`(성공)·`false` 로
    fn wdone(&mut self, r: Result<(), (Error, bool)>) -> bool {
        match r {
            Ok(()) => {
                self.werr = 0;
                self.wr_ok += 1;
                true
            }
            Err((e, vf)) => {
                let code = werr_code(e, vf);
                crate::bootlog::diag_warn(format_args!(
                    "firmware-path write failed: {e:?} (read-back mismatch: {vf}) -> reason {code}"
                ));
                self.wfail(code)
            }
        }
    }
}

// ---- 시험판 전용: 모든 펌웨어 볼륨의 쓰기 자체 시험 (`diag-write`)

