// made in Kim.T.W. 수정일 : 2026-12-30
//! 볼륨: 디스크 하나를 열어 FAT/exFAT 를 알아서 고르고, 에뮬 본체가 `EFI_FILE` 로 하던 일(파일 열기·읽기·쓰기·저장)을 같은 모양으로 해 준다.
//!
//! 9.0.23 본체의 쓰임과 맞춘 것 (`ref\v9.0.23\msxemu\uefi\main.c`·`hdcache.inc`):
//! - 하드 이미지: `SetPosition + Read/Write`(64 KiB 칸) → [`Volume::read_at`] / [`Volume::write_at`] (제자리, 크기 고정)
//! - ini·ROM·로그: 통째로 읽기 → [`Volume::load`]
//! - 상태 저장·SRAM: **끊겨도 옛것 또는 새것** → [`Volume::save_atomic`]
//!
//! 아래 계층(BOT/xHCI 또는 펌웨어 블록)은 `BlockWrite` 하나로 가려져 있다.

use crate::fat_write::SaveJob;
use crate::exfat::ExFat;
use crate::fat::Fat;
use crate::fat_create::FatTime;
use crate::part::{Partition, scan};
use crate::{BlockWrite, Error, Node};

/// 열린 볼륨. FAT12/16/32 또는 exFAT.
pub enum Volume<D: BlockWrite> {
    Fat(Fat<D>),
    ExFat(ExFat<D>),
}

/// 부트 섹터가 FAT/exFAT 처럼 보이는가. (`true` = exFAT, `false` = FAT)
fn classify(b: &[u8; 512]) -> Option<bool> {
    if b[510] != 0x55 || b[511] != 0xAA {
        return None;
    }
    if &b[3..11] == b"EXFAT   " {
        return Some(true);
    }
    // FAT 부트 섹터: 섹터당 바이트 수와 클러스터당 섹터 수가 있어야 함(MBR 은 여기가 코드라 보통 걸러짐)
    let bps = u16::from_le_bytes([b[11], b[12]]);
    (bps == 512 && b[13] != 0 && (b[0] == 0xEB || b[0] == 0xE9)).then_some(false)
}

impl<D: BlockWrite> Volume<D> {
    /// 디스크의 파티션을 훑어 **처음 마운트되는 FAT/exFAT 파티션**을 연다(파티션 표가 없으면 디스크 전체).
    pub fn mount(mut d: D) -> Result<Self, Error> {
        let mut parts = [Partition::default(); 8];
        let n = scan(&mut d, &mut parts)?;
        let mut sec = [0u8; 512];
        for p in &parts[..n] {
            d.read(p.start, &mut sec)?;
            match classify(&sec) {
                Some(true) => return Ok(Volume::ExFat(ExFat::mount(d, p.start)?)),
                Some(false) => return Ok(Volume::Fat(Fat::mount(d, p.start)?)),
                None => {}
            }
        }
        Err(Error::Corrupt("no FAT/exFAT volume"))
    }

    /// 이 볼륨의 표식: 부트 섹터의 크기·배치 값과 볼륨 일련번호를 섞은 값. USB 메모리를 다시 꽂았을 때 **같은 볼륨인지** 가리는 데 쓴다.
    /// (쓰는 중 표시처럼 바뀔 수 있는 칸은 넣지 않는다.)
    pub fn ident(&mut self) -> Result<u64, Error> {
        let (lba, exfat) = match self {
            Volume::Fat(v) => (v.part_lba, false),
            Volume::ExFat(v) => (v.part_lba, true),
        };
        let mut b = [0u8; 512];
        self.disk_mut().read(lba, &mut b)?;
        // FAT: BPB(11..36) + FAT32 쪽 크기(36..52)와 일련번호(67..71), FAT16 일련번호(39..43)는 36..52 안. exFAT: 배치·일련번호(64..104)
        let parts: &[core::ops::Range<usize>] = if exfat { &[3..11, 64..104] } else { &[11..32, 32..52, 67..71] };
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for r in parts {
            for &x in &b[r.clone()] {
                h = (h ^ u64::from(x)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        Ok(h)
    }

    /// 읽어 둔 것(FAT 섹터·클러스터 위치·비트맵 자리)을 버린다 — 빠져 있던 동안 다른 곳에서 고쳤을 수 있으므로 다시 꽂은 뒤 부른다.
    pub fn forget_cache(&mut self) {
        match self {
            Volume::Fat(v) => v.forget_cache(),
            Volume::ExFat(v) => v.forget_cache(),
        }
    }

    pub fn is_exfat(&self) -> bool {
        matches!(self, Volume::ExFat(_))
    }

    /// 아래 디스크를 빌려 쓴다(IO 코어가 같은 컨트롤러의 키보드를 같이 살필 때처럼, 디스크 쪽 자원이 더 필요할 때).
    pub fn disk_mut(&mut self) -> &mut D {
        match self {
            Volume::Fat(v) => &mut v.r,
            Volume::ExFat(v) => &mut v.r,
        }
    }

    pub fn into_inner(self) -> D {
        match self {
            Volume::Fat(v) => v.into_inner(),
            Volume::ExFat(v) => v.into_inner(),
        }
    }

    /// 새로 만드는 파일에 찍을 시각(시계가 없으므로 본체가 넣는다).
    pub fn set_time(&mut self, t: FatTime) {
        match self {
            Volume::Fat(v) => v.set_time(t),
            Volume::ExFat(v) => v.set_time(t),
        }
    }

    /// 파일·폴더 찾기(= `EFI_FILE.Open`). 돌려준 [`Node`]를 `read_at`/`write_at` 에 계속 쓴다.
    pub fn lookup(&mut self, path: &str) -> Result<Node, Error> {
        match self {
            Volume::Fat(v) => v.lookup(path),
            Volume::ExFat(v) => v.lookup(path),
        }
    }

    /// 폴더 `dir` 의 항목을 차례로 `f` 에 준다(= `EFI_FILE.Read` 로 폴더 읽기). `f` 가 `Stop` 을 돌려주면 멈춘다.
    pub fn walk(&mut self, dir: Node, f: &mut dyn FnMut(&crate::DirEntry) -> crate::fat::Flow) -> Result<(), Error> {
        match self {
            Volume::Fat(v) => v.walk(dir, f),
            Volume::ExFat(v) => v.walk(dir, f),
        }
    }

    /// 조각 목록을 이어 갈 자리: `dir` 에서 `skip` 개를 이미 주었을 때 그 마지막 항목 (FAT 만, 없거나 바뀌었으면 `None`)
    pub fn list_mark(&mut self, dir: &Node, skip: u32) -> Option<(u64, u16)> {
        match self {
            Volume::Fat(v) => v.list_mark(dir, skip),
            Volume::ExFat(_) => None,
        }
    }

    /// 조각 목록이 어디까지 갔는지 적어 둔다
    pub fn set_list_mark(&mut self, dir: &Node, skip: u32, entry: Option<(u64, u16)>) {
        if let Volume::Fat(v) = self {
            v.set_list_mark(dir, skip, entry);
        }
    }

    /// [`Volume::walk`] 인데 `after`([`Volume::list_mark`])가 있으면 그 항목 다음부터
    pub fn walk_after(&mut self, dir: Node, after: Option<(u64, u16)>, f: &mut dyn FnMut(&crate::DirEntry) -> crate::fat::Flow) -> Result<(), Error> {
        match self {
            Volume::Fat(v) => v.walk_after(dir, after, f),
            Volume::ExFat(v) => v.walk(dir, f),
        }
    }

    /// `offset` 부터 읽는다(= `SetPosition + Read`). 파일 끝에서 잘려 읽은 바이트 수를 돌려준다.
    pub fn read_at(&mut self, node: &Node, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        match self {
            Volume::Fat(v) => v.read(node, offset, out),
            Volume::ExFat(v) => v.read(node, offset, out),
        }
    }

    /// `offset` 부터 **크기를 안 바꾸고** 덮어쓴다(= 하드 이미지 쓰기). 끝에서 flush.
    pub fn write_at(&mut self, node: &Node, offset: u64, data: &[u8]) -> Result<(), Error> {
        match self {
            Volume::Fat(v) => v.write_in_place(node, offset, data),
            Volume::ExFat(v) => v.write_in_place(node, offset, data),
        }
    }

    /// 새 파일 만들기. 같은 이름이 있으면 [`Error::Exists`].
    pub fn create_file(&mut self, path: &str, data: &[u8]) -> Result<(), Error> {
        self.guarded(|s| match s {
            Volume::Fat(v) => v.create_file(path, data),
            Volume::ExFat(v) => v.create_file(path, data),
        })
    }

    pub fn create_dir(&mut self, path: &str) -> Result<(), Error> {
        self.guarded(|s| match s {
            Volume::Fat(v) => v.create_dir(path),
            Volume::ExFat(v) => v.create_dir(path),
        })
    }

    pub fn remove_file(&mut self, path: &str) -> Result<(), Error> {
        self.guarded(|s| match s {
            Volume::Fat(v) => v.remove_file(path),
            Volume::ExFat(v) => v.remove_file(path),
        })
    }

    /// **빈** 폴더 지우기. 든 것이 있으면 [`Error::NotEmpty`].
    pub fn remove_dir(&mut self, path: &str) -> Result<(), Error> {
        self.guarded(|s| match s {
            Volume::Fat(v) => v.remove_dir(path),
            Volume::ExFat(v) => v.remove_dir(path),
        })
    }

    /// 볼륨 더티 표시(FAT16/32 `FAT[1]` ClnShutBitMask, exFAT `VolumeFlags` VolumeDirty)를 **메타데이터를 고치기 전에** 세우고
    /// 정상으로 끝나면(또는 아무것도 안 바꾼 오류면) 내린다. 장치 오류(`Io`)로 중간에 끝나면 구조가 어떤지 모르므로 더티로 **남긴다**.
    /// 원래 더티였던 볼륨은 그대로 둔다(우리가 깨끗이 만들면 안 됨). 표시 쓰기 자체가 실패하면 표시 없이 진행한다(어차피 같은 장치).
    /// 제자리 덮어쓰기(`write_at`: 가상 하드·SRAM 고정 크기)는 FAT·폴더를 안 건드리므로 표시하지 않는다.
    fn guarded<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T, Error>) -> Result<T, Error> {
        let armed = match self {
            Volume::Fat(v) => v.mark_dirty_bit(true),
            Volume::ExFat(v) => v.mark_dirty_bit(true),
        }
        .unwrap_or(false);
        let r = f(self);
        if armed && !matches!(r, Err(Error::Io)) {
            let _ = match self {
                Volume::Fat(v) => v.mark_dirty_bit(false),
                Volume::ExFat(v) => v.mark_dirty_bit(false),
            };
        }
        r
    }

    /// 읽을 파일을 찾는다. exFAT 에서 `path` 가 없고 `path.tmp` 가 있으면(저장 도중 끊긴 흔적 — tmp 는 다 쓴 뒤에야 항목이 생기므로 온전하다) 그것.
    pub fn find(&mut self, path: &str) -> Result<Node, Error> {
        match self.lookup(path) {
            Err(Error::NotFound) if self.is_exfat() => {
                let mut tmp = [0u8; TMP_MAX];
                match tmp_name(path, &mut tmp) {
                    Ok(t) => self.lookup(t),
                    Err(_) => Err(Error::NotFound),
                }
            }
            r => r,
        }
    }

    /// 파일 전체를 `out` 에 읽는다(ini·ROM·로그). 읽은 바이트 수를 돌려준다. `out` 이 모자라면 [`Error::OutOfRange`].
    /// `path` 가 없고 `path.tmp`(저장 도중 끊긴 흔적)가 있으면 그것을 읽는다.
    pub fn load(&mut self, path: &str, out: &mut [u8]) -> Result<usize, Error> {
        let node = self.find(path)?;
        if node.is_dir {
            return Err(Error::WrongKind);
        }
        if node.size > out.len() as u64 {
            return Err(Error::OutOfRange);
        }
        self.read_at(&node, 0, &mut out[..node.size as usize])
    }

    /// **끊겨도 옛것 또는 새것**이 남게 파일을 통째로 저장한다(상태 저장·SRAM). 없으면 새로 만들고, 있으면 바꾼다.
    /// - FAT: 새 사슬을 쓰고 폴더 항목 섹터 하나로 바꿔치기(`replace_file`).
    /// - exFAT: 새 자리에 쓰고 항목 묶음 섹터 하나로 바꿔치기. 묶음이 두 섹터에 걸쳐 있을 때만 `path.tmp` 에 새것을 다 쓴 뒤 옛것을 지우고 새 이름으로
    ///   다시 만들고 tmp 를 지운다(어느 순간에 끊겨도 `path` 나 `path.tmp` 중 하나는 온전 — [`Volume::find`] 가 찾는다).
    pub fn save_atomic(&mut self, path: &str, data: &[u8]) -> Result<(), Error> {
        self.guarded(|s| s.save_atomic_raw(path, data))
    }

    /// [`Volume::save_atomic`] 을 **걸음으로**: 한 번 부를 때 한 걸음(FAT 는 검사 → 새 사슬 `step` 바이트씩 → 전환), 다 끝나면 `Ok(true)`.
    /// 걸음 사이에 이 볼륨을 읽는 것은 되고(바꾸기 전에는 옛 내용), FAT·폴더를 바꾸는 다른 쓰기는 끼면 안 된다.
    /// exFAT·FAT12 는 첫 걸음에 통째로 한다(그 길은 tmp 파일을 거쳐 걸음으로 못 나눔).
    pub fn save_step(&mut self, path: &str, data: &[u8], j: &mut SaveJob, step: usize) -> Result<bool, Error> {
        let fat = match self {
            Volume::Fat(v) if v.kind != crate::fat::Kind::Fat12 => v,
            _ => return self.save_atomic(path, data).map(|()| true),
        };
        if j.fresh() {
            j.armed = fat.mark_dirty_bit(true).unwrap_or(false);
        }
        let armed = j.armed;
        let r = fat.save_step(path, data, j, step);
        let end = !matches!(r, Ok(false));
        if end && armed && !matches!(r, Err(Error::Io)) {
            let _ = fat.mark_dirty_bit(false);
        }
        if end {
            *j = SaveJob::default();
        }
        r
    }

    fn save_atomic_raw(&mut self, path: &str, data: &[u8]) -> Result<(), Error> {
        let there = match self.lookup(path) {
            Err(Error::NotFound) => false,
            Err(e) => return Err(e),
            Ok(n) if n.is_dir => return Err(Error::WrongKind),
            Ok(_) => true,
        };
        match self {
            Volume::Fat(v) if there => v.replace_file(path, data),
            Volume::Fat(v) => v.create_file(path, data),
            Volume::ExFat(v) => {
                let mut tmp = [0u8; TMP_MAX];
                let t = tmp_name(path, &mut tmp)?;
                if !there {
                    // 앞의 저장이 끊겨 tmp 만 남았을 수 있다: 새것이 다 써진 뒤에 지운다
                    v.create_file(path, data)?;
                    let _ = v.remove_file(t);
                    return Ok(());
                }
                if v.replace_file(path, data)? {
                    let _ = v.remove_file(t);
                    return Ok(());
                }
                match v.remove_file(t) {
                    Ok(()) | Err(Error::NotFound) => {}
                    Err(e) => return Err(e),
                }
                v.create_file(t, data)?;
                match v.remove_file(path) {
                    Ok(()) | Err(Error::NotFound) => {}
                    Err(e) => return Err(e),
                }
                v.create_file(path, data)?;
                v.remove_file(t)
            }
        }
    }
}

const TMP_MAX: usize = 300;

/// `path` + ".tmp" 를 `buf` 에 만든다(할당 없이).
fn tmp_name<'a>(path: &str, buf: &'a mut [u8; TMP_MAX]) -> Result<&'a str, Error> {
    let n = path.len();
    if n + 4 > TMP_MAX {
        return Err(Error::InvalidName);
    }
    buf[..n].copy_from_slice(path.as_bytes());
    buf[n..n + 4].copy_from_slice(b".tmp");
    core::str::from_utf8(&buf[..n + 4]).map_err(|_| Error::InvalidName)
}

