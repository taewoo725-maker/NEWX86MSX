// made in Kim.T.W. 수정일 : 2026-12-19
//! 부팅 때 무선랜 드라이버 블록 고르기·올리기 (드라이버 관리자 `drvmgr` 의 UEFI 쪽, 메인 코어, USB 를 넘겨받기 전).
//!
//! 1. 이 PC 의 무선 칩(PCI vid:did)을 받는다 → `DRV\WIFI\` 아래 블록 폴더들의 `BLOCK.INI` 만 읽어 그 칩을 맡는 블록 하나를 찾는다
//!    (다른 종류 폴더 `DRV\SOUND\` 등은 보지 않는다).
//! 2. 그 블록 폴더의 `PCMEM.INI`(PC 마다 기억)·UEFI 변수(시도 중 표시·안 되는 파일)를 보고 쓸 파일을 고른다 (`drvmgr::boot::pick`).
//! 3. 고른 파일만 읽어 지문을 확인하고(보호 파일이 바뀌었으면 쓰지 않음) 실행 메모리에 올린다 (종류가 폴더와 다르면 거절).
//! 4. 자료 파일(펌웨어)을 읽어 `io_boot::set_wifi_block` 으로 건넨다 — 켜기·대신 쓰기는 `io-boot` 가 한다.
//! 5. 켠 뒤 지킴이의 결론은 메인 고리의 [`tick`] 이 `PCMEM.INI` 에 **기다리지 않고**(IO 코어 파일 서비스) 적는다.
//!
//! 블록 폴더가 없으면 아무것도 하지 않는다 — 지금과 똑같이 붙박이 드라이버만 쓴다.

use core::sync::atomic::{AtomicPtr, AtomicU32, Ordering};

use drvabi::{CLASS_WIFI, DrvFiles, FileRef, MAX_FILES};
use drvmgr::boot::{self, Env, Picked};
use drvmgr::choose::Facts;
use drvmgr::fp::{self, Hex8};
use drvmgr::ini::{self, BlockIni, Name};
use drvmgr::marker::{self, Mark};
use drvmgr::mem::{self, Kind, Rec};
use drvmgr::sha256::Short;
use hal::BspToken;
use hal::uefi::bus::PciDev;

use crate::bootlog;
use crate::bootvol::BootVol;
use shell::settings;

/// 한 종류 폴더에서 볼 블록 폴더 수
const MAX_BLOCKS: usize = 64; // DRV\WIFI 아래 블록 폴더 수 (2026-12-18: 무선 블록 15개 + 시험 블록이라 16 은 모자람)
const MAX_PRESENT: usize = 16;

macro_rules! note {
    ($($a:tt)*) => { bootlog::diag_note(format_args!($($a)*)) };
}

mod blocks;
mod classes;
pub use classes::{board_tick, boot_blocks, lan_tick, sound_result, touch_tick, touch_try, touch_used, usb_sound_boot_done, usb_sound_tick, usb_wifi_block, usb_wifi_dongles, usb_wifi_tick};

/// 블록 폴더 안 파일 읽기 (부팅 USB — 펌웨어 길 또는 넘겨받은 길)
struct Reader<'a> {
    t: &'a BspToken,
    v: &'a BootVol,
    /// 종류 번호 (`drvabi::CLASS_*` — `DRV\<종류>\<블록>\` 의 위치를 정함)
    class: u32,
    block: Name,
}

impl Reader<'_> {
    fn path<'b>(&self, file: &str, buf: &'b mut [u8; 128]) -> Option<&'b str> {
        let n = drvmgr::block_path(buf, self.class, self.block.as_str(), file)?;
        core::str::from_utf8(&buf[..n]).ok()
    }
}

impl Env for Reader<'_> {
    fn read(&mut self, file: &str, max: usize) -> Option<&'static [u8]> {
        let mut pb = [0u8; 128];
        let p = self.path(file, &mut pb)?;
        let sz = self.v.size(self.t, p)? as usize;
        if sz == 0 || sz > max {
            return None;
        }
        let buf = hal::uefi::alloc_pages(self.t, sz, false)?;
        let n = self.v.read(self.t, p, buf).ok()?;
        Some(&buf[..n])
    }
    fn log(&mut self, a: core::fmt::Arguments<'_>) {
        bootlog::diag_note(a);
    }
}

/// 폴더 목록 (넘겨받은 USB 는 `BootVol::list`, 펌웨어 길은 SimpleFS)
fn list(t: &BspToken, v: &BootVol, dir: &str, f: &mut dyn FnMut(&str, bool) -> bool) -> bool {
    if v.list(dir, f) {
        return true;
    }
    let Some(sfs) = hal::uefi::file::boot_device_handle(t).and_then(|h| hal::uefi::sfs::Vol::open(t, h)) else { return false };
    sfs.list(dir, |nm, is_dir, _, _| f(nm, is_dir))
}

/// 메인 고리가 `PCMEM.INI` 를 고쳐 쓰는 데 쓰는 것 (부팅 때 한 번 만들고 메인 코어만 만진다)
struct Memo {
    block: Name,
    pc: [u8; 8],
    chip: (u16, u16),
    cands: [Option<(Name, [u8; 32])>; 2],
    /// 지금 PCMEM.INI 글 (고칠 때마다 바뀜)
    text: [u8; mem::MAX_BYTES],
    len: usize,
    /// 아직 USB 에 못 보낸 고침이 있다
    dirty: bool,
    /// 이미 적은 결과 (켜기 실패 표시, 지킴이 결론)
    seen_fail: u8,
    seen_verdict: bool,
}

static MEMO: AtomicPtr<Memo> = AtomicPtr::new(core::ptr::null_mut());

/// 올린 무선 블록 후보(첫째·대신 쓸 것)의 판 번호 (`_v<N>` — 0 = 모름). 무선 창의 카드 목록에 보임
static BLOCK_VER: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

/// 올린 무선 블록 후보 `i` 의 판 번호 (0 = 모름)
pub fn wifi_block_ver(i: usize) -> u32 {
    BLOCK_VER.get(i).map_or(0, |v| v.load(Ordering::Relaxed))
}

/// 무선 카드가 둘 이상인 PC (부팅 때, 메인 코어): 카드마다 맡는 블록이 `DRV\WIFI\` 에 있으면 그 카드를 `블록 (가장 높은 판)` 으로 적는다.
/// `BLOCK.INI` 만 읽는다 (드라이버를 올리지는 않음 — 켜는 카드 하나만 [`wifi_block`] 이 올린다)
pub fn wifi_card_blocks(t: &BspToken, v: &BootVol, cards: &mut shell::wificard::Cards) {
    let mut dirs = [Name::EMPTY; MAX_BLOCKS];
    let mut nd = 0;
    list(t, v, "DRV\\WIFI", &mut |nm, is_dir| {
        if is_dir && let Some(n) = Name::new(nm) {
            dirs[nd] = n;
            nd += 1;
        }
        nd < MAX_BLOCKS
    });
    for d in &dirs[..nd] {
        let mut r = Reader { t, v, class: CLASS_WIFI, block: *d };
        let Some(b) = r.read("BLOCK.INI", 16 * 1024).and_then(ini::parse) else { continue };
        if b.class != CLASS_WIFI {
            continue;
        }
        let ver = b.drvs().iter().map(|e| e.version).max().unwrap_or(0);
        for i in 0..cards.len() {
            let Some(c) = cards.get(i).copied() else { continue };
            if b.serves(c.id.vendor, c.id.device) && c.drv == shell::wificard::Drv::BuiltIn {
                cards.set_drv(i, shell::wificard::Drv::Block(ver));
                note!("wifi.cards block={} serves #{} {:04x}:{:04x} v{}", d, i, c.id.vendor, c.id.device, ver);
            }
        }
    }
}

/// 부팅 때: 이 칩의 블록을 찾아 올린다. 블록을 건넸으면 `true` (그러면 무선 서비스는 켠다)
pub fn wifi_block(t: &BspToken, v: &BootVol, dev: &PciDev, test_first: bool) -> bool {
    let chip = (dev.vendor, dev.device);
    // 1) DRV\WIFI\ 의 블록 폴더들
    let mut dirs = [Name::EMPTY; MAX_BLOCKS];
    let mut nd = 0;
    list(t, v, "DRV\\WIFI", &mut |nm, is_dir| {
        if is_dir && let Some(n) = Name::new(nm) {
            dirs[nd] = n;
            nd += 1;
        }
        nd < MAX_BLOCKS
    });
    if nd == 0 {
        note!("DRVM.find class=WIFI chip={:04x}:{:04x} blocks=0 (no DRV\\WIFI folder - built-in drivers only)", chip.0, chip.1);
        return false;
    }
    let mut found: Option<(Name, &'static BlockIni)> = None;
    for d in &dirs[..nd] {
        // 시험 장치는 시험 블록만 (진짜 블록이 시험 장치를 맡지 않게)
        let mut r = Reader { t, v, class: CLASS_WIFI, block: *d };
        let Some(text) = r.read("BLOCK.INI", 16 * 1024) else {
            note!("DRVM.ini block={} res=fail why=no_block_ini", d);
            continue;
        };
        let Some(b) = ini::parse(text) else {
            note!("DRVM.ini block={} res=fail why=parse", d);
            continue;
        };
        if b.ids_ignored > 0 {
            let usb = drvmgr::usbwifi::ini_usb_ids(text);
            if usb == b.ids_ignored as usize {
                note!("DRVM.ini block={} usb_ids={} (USB Wi-Fi block - not for PCIe chips, loaded by the USB path)", d, usb);
            } else {
                note!("DRVM.ini block={} ids_ignored={} (unknown Ids= form)", d, b.ids_ignored);
            }
        }
        if b.class != CLASS_WIFI {
            note!("DRVM.ini block={} res=fail why=class (Class= is not WIFI)", d);
            continue;
        }
        if !b.serves(chip.0, chip.1) {
            continue;
        }
        let Some(bm) = hal::uefi::alloc_pages(t, core::mem::size_of::<BlockIni>(), false) else { return false };
        let Ok(bi) = hal::place::place(bm, b) else { return false };
        let bi: &'static BlockIni = bi;
        found = Some((*d, bi));
        break;
    }
    let Some((block, bi)) = found else {
        note!("DRVM.find class=WIFI chip={:04x}:{:04x} blocks={} res=none (no block serves this chip)", chip.0, chip.1, nd);
        return false;
    };
    note!("DRVM.find class=WIFI chip={:04x}:{:04x} block={} drvs={} data={}", chip.0, chip.1, block, bi.drvs().len(), bi.data().len());
    let mut env = Reader { t, v, class: CLASS_WIFI, block };

    // 2) 폴더에 실제로 있는 .DRV
    let mut present = [Name::EMPTY; MAX_PRESENT];
    let mut np = 0;
    let mut pb = [0u8; 128];
    if let Some(dir) = drvmgr::block_path(&mut pb, CLASS_WIFI, block.as_str(), "").and_then(|n| core::str::from_utf8(&pb[..n]).ok()) {
        list(t, v, dir, &mut |nm, is_dir| {
            if !is_dir && ini::drv_name_version(nm).is_some() && let Some(n) = Name::new(nm) {
                present[np] = n;
                np += 1;
            }
            np < MAX_PRESENT
        });
    }
    // 목록을 못 얻으면(펌웨어가 폴더 목록을 못 줌) BLOCK.INI 에 적힌 것을 있다고 본다 — 읽을 때 없으면 건너뜀
    if np == 0 {
        for d in bi.drvs().iter().take(MAX_PRESENT) {
            present[np] = d.file;
            np += 1;
        }
    }

    // 3) PC 지문 + 이 PC 의 기억
    let ss = dev.cfg_read32(t, 0x2C).unwrap_or(0);
    let (svid, sdid) = (ss as u16, (ss >> 16) as u16);
    let uuid = hal::uefi::smbios_structs(t).and_then(fp::smbios_uuid);
    let pc = fp::pc_fingerprint(uuid, chip.0, chip.1, svid, sdid);
    let memtext: &'static [u8] = env.read(mem::FILE, mem::MAX_BYTES).unwrap_or(&[]);
    let good = mem::good_for(memtext, pc, chip);
    note!("DRVM.pc fp={} uuid={} sub={:04x}:{:04x} pcmem={}B remembered={}", Hex8(pc), u8::from(uuid.is_some()), svid, sdid, memtext.len(), good.map_or(Name::EMPTY, |g| g.0));

    // 4) 지난 부팅에 켜다가 멈췄나 (시도 중 표시가 남아 있음) → 그 파일은 이 PC 에서 안 되는 것으로
    let mut tv = [0u8; marker::ENTRY];
    if let Some(n) = hal::uefi::nv::var_get(t, marker::TRY_VAR, &mut tv)
        && let Some(m) = Mark::from(&tv[..n])
    {
        note!("DRVM.marker left_over=1 chip={:04x}:{:04x} sha8={:02x?} (last boot hung while starting it) -> failed_on_this_pc", m.chip.0, m.chip.1, m.sha8);
        let mut cur = [0u8; marker::ENTRY * marker::MAX_BAD];
        let k = hal::uefi::nv::var_get(t, marker::BAD_VAR, &mut cur).unwrap_or(0);
        let mut out = [0u8; marker::ENTRY * marker::MAX_BAD];
        let w = marker::bad_add(&cur[..k], &m, &mut out);
        let _ = hal::uefi::nv::var_set(t, marker::BAD_VAR, &out[..w]);
        let _ = hal::uefi::nv::var_set(t, marker::TRY_VAR, &[]);
    }
    let mut bad = [0u8; marker::ENTRY * marker::MAX_BAD];
    let nbad = hal::uefi::nv::var_get(t, marker::BAD_VAR, &mut bad).unwrap_or(0);
    let bad = &bad[..nbad];
    let failed = |s: &[u8; 32]| marker::bad_has(bad, CLASS_WIFI, chip, s) || mem::failed(memtext, pc, chip, s);

    // 5) 고르기 (고른 파일만 읽음)
    let facts = Facts { ini: bi, present: &present[..np], good, test_first };
    let mut picked: [Option<Picked>; 2] = [None, None];
    let n = boot::pick(&facts, &failed, &mut env, &mut picked);
    if n == 0 {
        note!("DRVM.pick res=none (no usable .DRV) -> built-in driver");
        return false;
    }
    // 6) 자료 파일
    let mut data = [&[][..]; MAX_FILES];
    let Some(nf) = boot::read_data_for(bi, Some(chip), &mut env, &mut data) else {
        note!("DRVM.data res=fail -> block not used, built-in driver");
        return false;
    };
    let mut files = DrvFiles { count: nf as u32, _pad: 0, files: [FileRef { ptr: core::ptr::null(), len: 0 }; MAX_FILES] };
    for (f, d) in files.files.iter_mut().zip(&data[..nf]) {
        *f = FileRef { ptr: d.as_ptr(), len: d.len() };
    }
    // 7) 올리기 (실행 메모리, 종류 확인)
    let mut cands: [Option<io_boot::BlockCand>; 2] = [None, None];
    let mut memo_c: [Option<(Name, [u8; 32])>; 2] = [None, None];
    let mut k = 0;
    for p in picked.iter().flatten() {
        let file = p.cand.file;
        let info = match drvmgr::pe::parse(p.bytes) {
            Ok(i) => i,
            Err(e) => {
                // 까닭을 그대로 (가져오기 표 = `imports`, 그 밖 = `pe`) — 예전에는 모두 `pe` 로 적혔다
                note!("DRVM.load file={} res=fail why={} sha={}", file, drvmgr::load::LoadErr::Pe(e).word(), Short(p.sha));
                continue;
            }
        };
        let Some(code) = hal::uefi::alloc_code_pages(t, info.image_size) else {
            note!("DRVM.load file={} res=fail why=memory", file);
            continue;
        };
        match load_one(p.bytes, code) {
            Ok(l) => {
                note!("DRVM.load file={} res=ok abi={} class={} name=\"{}\" image={}B relocs={} at={:#x} why={}", file, l.abi, l.class, l.name, l.image_size, l.relocs, l.base, p.cand.why.word());
                let label = leak_label(t, l.name, file.as_str()).unwrap_or(l.name);
                let fname = leak_label(t, file.as_str(), "").unwrap_or("block");
                cands[k] = Some(io_boot::BlockCand { api: l.api, file: fname, label, sha: p.sha });
                BLOCK_VER[k].store(ini::drv_name_version(file.as_str()).map_or(0, |x| x.1), Ordering::Relaxed);
                memo_c[k] = Some((file, p.sha));
                k += 1;
            }
            Err(e) => note!("DRVM.load file={} res=fail why={} sha={}", file, e.word(), Short(p.sha)),
        }
    }
    if k == 0 {
        note!("DRVM.pick res=none (nothing loaded) -> built-in driver");
        return false;
    }
    let Some(pm) = hal::uefi::alloc_pages(t, core::mem::size_of::<io_boot::BlockPlan>(), false) else { return false };
    let Ok(plan) = hal::place::place(pm, io_boot::BlockPlan { chip, cands, files }) else { return false };
    let plan: &'static io_boot::BlockPlan = plan;
    io_boot::set_wifi_block(plan);
    // 8) 메인 고리가 쓸 기억
    if let Some(mm) = hal::uefi::alloc_pages(t, core::mem::size_of::<Memo>(), false) {
        let mut m = Memo { block, pc, chip, cands: memo_c, text: [0; mem::MAX_BYTES], len: 0, dirty: false, seen_fail: 0, seen_verdict: false };
        let l = memtext.len().min(m.text.len());
        m.text[..l].copy_from_slice(&memtext[..l]);
        m.len = l;
        if let Ok(p) = hal::place::place(mm, m) {
            MEMO.store(p, Ordering::Release);
        }
    }
    true
}

/// 실행 메모리에 올리고 진입점을 부른다
// 남는 unsafe: 남의 기계어(.DRV)를 부르는 일 자체 — 지문 잠금(보호 파일)·종류·표 확인을 거친 파일만 여기에 온다
#[allow(unsafe_code)]
fn load_one(img: &[u8], code: &'static mut [u8]) -> Result<drvmgr::load::Loaded, drvmgr::load::LoadErr> {
    // SAFETY: `code` 는 방금 잡은 실행 메모리(풀지 않음, 이 드라이버만 씀). `img` 는 `boot::pick` 이 지문을 확인한 파일
    unsafe { drvmgr::load::load(img, code, CLASS_WIFI) }
}

/// "<이름> [<파일 줄기>]" 를 새 메모리에 (장치 목록에 블록 판이 보이게). `file` 이 비면 `name` 만 복사
fn leak_label(t: &BspToken, name: &str, file: &str) -> Option<&'static str> {
    let stem = file.rsplit_once('.').map_or(file, |s| s.0);
    let n = name.len() + if stem.is_empty() { 0 } else { stem.len() + 3 };
    let b = hal::uefi::alloc_pages(t, n.max(1), false)?;
    b[..name.len()].copy_from_slice(name.as_bytes());
    if !stem.is_empty() {
        let o = name.len();
        b[o..o + 2].copy_from_slice(b" [");
        b[o + 2..o + 2 + stem.len()].copy_from_slice(stem.as_bytes());
        b[n - 1] = b']';
    }
    core::str::from_utf8(&b[..n]).ok()
}

/// 메인 고리 (프레임마다, 기다리지 않음): 블록 결과가 새로 나왔으면 `PCMEM.INI` 를, IP 를 준 공유기가 바뀌었으면 `WIFIMEM.INI` 를
/// 고쳐 IO 코어 파일 서비스에 맡긴다.
pub fn tick(st: &mut io_boot::Storage) {
    fast_tick(st);
    block_tick(st);
    usb_wifi_tick(); // USB 무선 동글 블록 결과 (원자값만 읽음, 적기는 아래 블록 기억과 같은 길)
    touch_tick(); // 터치패드 블록이 보고를 받았나 (원자값만 읽음)
    board_tick(); // 기종 블록이 열 확인을 해냈나
    lan_tick(); // 유선랜 블록 결과 (IO 코어가 적어 둔 값을 읽기만)
    usb_sound_tick(st); // USB 소리 블록 결과 (원자값만 읽음)
    blocks::tick(st); // 소리·터치패드·기종·유선랜 결과를 PCMEM.INI 에
}

// 남는 unsafe: 부팅 때 한 번 놓은 기억(`MEMO`)을 메인 고리가 다시 빌리는 곳 — 메인 코어만 만진다
#[allow(unsafe_code)]
fn block_tick(st: &mut io_boot::Storage) {
    // SAFETY: `wifi_block` 이 `place` 로 놓은 'static 값(풀지 않음). 메인 코어만 부르고, 이 함수 밖에서는 아무도 빌리지 않는다
    let Some(m) = (unsafe { MEMO.load(Ordering::Acquire).as_mut() }) else { return };
    let (used, verdict, start_failed) = io_boot::wifi_block_result();
    let add = |m: &mut Memo, i: usize, kind: Kind, why: &str| {
        let Some((file, sha)) = m.cands[i] else { return };
        let rec = Rec { kind, pc: m.pc, chip: m.chip, file: file.as_str(), sha, why };
        let mut out = [0u8; mem::MAX_BYTES];
        if let Some(n) = mem::update(&m.text[..m.len], &rec, &mut out) {
            m.text[..n].copy_from_slice(&out[..n]);
            m.len = n;
            m.dirty = true;
        }
    };
    let newly = start_failed & !m.seen_fail;
    for i in 0..2 {
        if newly & (1 << i) != 0 {
            add(m, i, Kind::Fail, "start");
        }
    }
    m.seen_fail |= start_failed;
    if let (Some(v), Some(i)) = (verdict, used)
        && !m.seen_verdict
    {
        m.seen_verdict = true;
        let kind = if v == drvmgr::wifi::Verdict::Good { Kind::Good } else { Kind::Fail };
        add(m, i, kind, if kind == Kind::Good { "" } else { v.word() });
    }
    if !m.dirty || !st.stick_present() {
        return;
    }
    let mut pb = [0u8; 128];
    let Some(n) = drvmgr::block_path(&mut pb, CLASS_WIFI, m.block.as_str(), mem::FILE) else { return };
    for c in &mut pb[..n] {
        if *c == b'\\' {
            *c = b'/';
        }
    }
    let Ok(path) = core::str::from_utf8(&pb[..n]) else { return };
    io_boot::allow_writes();
    // 완료는 기다리지 않는다 (꼬리표 `DRVM_TAG` 의 완료는 아무도 안 가져가 버려진다). 바쁘면 다음 프레임에 다시
    if st.client().save(shell::doneroute::DRVM_TAG, path, &m.text[..m.len]).is_ok() {
        m.dirty = false;
        bootlog::diag_note(format_args!("DRVM.mem write {} bytes={}", path, m.len));
    }
}

// ---------------------------------------------------------------- 부팅 자동 접속 + 빠른 다시 접속 기억 (`DRV\WIFIMEM.INI`)
//
// 블록 드라이버·붙박이 드라이버 모두 같다 (`WifiDev` 위의 `WifiLink` 만 씀). 칩 코드·블록 파일은 건드리지 않는다.

use io_boot::wifi_auto::{self as wauto, FastRes, Plan, RecLine};

/// 기억 글 (부팅 USB, `DRV\` 아래) — 읽기는 펌웨어 길, 쓰기는 IO 코어 파일 서비스
const FAST_READ_PATH: &str = "DRV\\WIFIMEM.INI";
const FAST_WRITE_PATH: &str = "DRV/WIFIMEM.INI";

/// 메인 고리가 `WIFIMEM.INI` 를 고쳐 쓰는 데 쓰는 것 (부팅 때 한 번 만들고 메인 코어만 만진다)
struct FastMemo {
    pc: [u8; 8],
    /// 이 PC 의 지금 기억 (읽은 것 또는 마지막으로 적은 것)
    cur: Option<RecLine>,
    date: [i32; 3],
    text: [u8; wauto::REC_MAX_BYTES],
    len: usize,
    dirty: bool,
}

static FAST_MEMO: AtomicPtr<FastMemo> = AtomicPtr::new(core::ptr::null_mut());

/// 부팅 때 (메인 코어, USB 를 넘겨받기 전): 이 PC 의 기억을 읽고 자동 접속 계획(저장한 곳 이름·암호 + 기억)을 IO 쪽에 건넨다.
/// 계획은 무선을 켠 뒤 IO 코어가 가져가 칩이 켜지자마자 접속한다 — 메인 고리를 기다리지 않는다.
pub fn wifi_fast_boot(t: &BspToken, v: &BootVol, dev: Option<&PciDev>, ini: &settings::Settings) {
    let (vid, did, svid, sdid) = match dev {
        Some(d) => {
            let ss = d.cfg_read32(t, 0x2C).unwrap_or(0);
            (d.vendor, d.device, ss as u16, (ss >> 16) as u16)
        }
        None => (0, 0, 0, 0),
    };
    let uuid = hal::uefi::smbios_structs(t).and_then(fp::smbios_uuid);
    let pc = fp::pc_fingerprint(uuid, vid, did, svid, sdid);
    // 기억 글 (없으면 빈 것)
    let text: &[u8] = v
        .size(t, FAST_READ_PATH)
        .filter(|&n| n > 0 && n as usize <= wauto::REC_MAX_BYTES)
        .and_then(|n| {
            let b = hal::uefi::alloc_pages(t, n as usize, false)?;
            let k = v.read(t, FAST_READ_PATH, b).ok()?;
            Some(&b[..k])
        })
        .unwrap_or(&[]);
    let cur = wauto::rec_find(text, pc);
    // 계획: 자동 접속은 셸 `WifiAuto` 와 같은 조건 (`NetWifiOn=1` + 이름·암호), 순서도 같음 (지금 이름 → 저장한 곳 순서)
    let mut plan = Plan::new(pc);
    if ini.net_wifi_on == Some(true)
        && let (Some(ssid), Some(pass)) = (ini.net_ssid(), ini.net_pass())
    {
        plan.auto = true;
        plan.push(ssid.as_bytes(), pass.as_bytes());
        for e in ini.net_saved.iter() {
            plan.push(e.ssid().as_bytes(), e.pass().as_bytes());
        }
    }
    plan.fast = cur.map(|r| r.ap);
    plan.fast_bad = cur.is_some_and(|r| r.fast == FastRes::Fail);
    note!(
        "wifi.mem fp={} file={}B remembered={} ch={} fast_last={} auto={} cands={}",
        Hex8(pc),
        text.len(),
        u8::from(cur.is_some()),
        cur.map_or(0, |r| r.ap.chan),
        match cur.map(|r| r.fast) {
            Some(FastRes::Ok) => "ok",
            Some(FastRes::Fail) => "fail",
            _ => "-",
        },
        u8::from(plan.auto),
        plan.len()
    );
    if let Some(pm) = hal::uefi::alloc_pages(t, core::mem::size_of::<Plan>(), false)
        && let Ok(p) = hal::place::place(pm, plan)
    {
        io_boot::set_wifi_boot(p);
    }
    plan.wipe();
    // 메인 고리가 쓸 기억
    let date = hal::uefi::get_time(t).map_or([0; 3], |d| [d[0], d[1], d[2]]);
    if let Some(mm) = hal::uefi::alloc_pages(t, core::mem::size_of::<FastMemo>(), false) {
        let mut m = FastMemo { pc, cur, date, text: [0; wauto::REC_MAX_BYTES], len: 0, dirty: false };
        let l = text.len().min(m.text.len());
        m.text[..l].copy_from_slice(&text[..l]);
        m.len = l;
        if let Ok(p) = hal::place::place(mm, m) {
            FAST_MEMO.store(p, Ordering::Release);
        }
    }
}

/// 메인 고리: IO 코어가 알린 "IP 를 준 공유기" 가 기억과 다르면 `WIFIMEM.INI` 를 고쳐 맡긴다 (기다리지 않음, 바쁘면 다음 프레임)
// 남는 unsafe: 부팅 때 한 번 놓은 기억(`FAST_MEMO`)을 메인 고리가 다시 빌리는 곳 — 메인 코어만 만진다
#[allow(unsafe_code)]
fn fast_tick(st: &mut io_boot::Storage) {
    // SAFETY: `wifi_fast_boot` 이 `place` 로 놓은 'static 값(풀지 않음). 메인 코어만 부르고, 이 함수 밖에서는 아무도 빌리지 않는다
    let Some(m) = (unsafe { FAST_MEMO.load(Ordering::Acquire).as_mut() }) else { return };
    if let Some((ap, res, ms)) = io_boot::wifi_fast_take() {
        // 같은 공유기·채널이고 바로 가기 결과가 새 소식이 아니면 쓰지 않음 (부팅마다 USB 에 쓰지 않게)
        let same = m.cur.is_some_and(|c| c.ap.same_place(&ap) && (res == FastRes::None || c.fast == res));
        bootlog::diag_note(format_args!("wifi.mem got ch={} fast={:?} ip_after={}ms -> {}", ap.chan, res, ms, if same { "same, not written" } else { "update" }));
        if !same {
            let rec = RecLine { pc: m.pc, ap, fast: res, ipms: ms };
            let mut out = [0u8; wauto::REC_MAX_BYTES];
            if let Some(n) = wauto::rec_update(&m.text[..m.len], &rec, m.date, &mut out) {
                m.text[..n].copy_from_slice(&out[..n]);
                m.len = n;
                m.dirty = true;
                m.cur = Some(rec);
            }
        }
    }
    if !m.dirty || !st.stick_present() {
        return;
    }
    io_boot::allow_writes();
    // 완료는 기다리지 않는다 (PCMEM.INI 와 같은 꼬리표 — 완료는 버려짐). 바쁘면 다음 프레임에 다시
    if st.client().save(shell::doneroute::DRVM_TAG, FAST_WRITE_PATH, &m.text[..m.len]).is_ok() {
        m.dirty = false;
        bootlog::diag_note(format_args!("wifi.mem write {} bytes={}", FAST_WRITE_PATH, m.len));
    }
}
