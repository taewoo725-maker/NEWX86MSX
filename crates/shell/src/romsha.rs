// made in Kim.T.W. 수정일 : 2026-11-29
//! 기종 롬 SHA-1 기억 (9.0.23 `fe.c` 의 `rsh_load`·`rsh_save`·`rom_find_cb`·`rom_seen_cb` + `machine.c` 의 `machine_rom_find`·`machine_rom_seen`, 대조 점검 59번).
//!
//! 기종을 켤 때 읽은 롬의 SHA-1 을 `Databases\x86msx_romsha.txt`(한 줄 "sha1 파일이름")에 적어 두고, 나중에 그 이름의 파일이 기종 폴더에 없으면
//! `Machines\Shared Roms\` 에서 같은 SHA-1 인 파일(이름이 달라도)을 쓴다. `Shared Roms` 는 한 번 훑어 파일마다 SHA-1 을 재고 기억한다(256 개·2 MiB 까지).
//!
//! 파일 읽기·폴더 목록·쓰기는 껍데기가 [`ShaIo`] 로 준다 (UEFI 에서는 부팅 볼륨). 이 모듈은 표와 규칙만 가진다.

use msx_core::romdb::{self, Hex};

/// 기억하는 롬 이름 수 (9.0.23 `RSH_MAX`)
pub const RSH_MAX: usize = 128;
/// 훑어 기억하는 Shared Roms 파일 수 (9.0.23 `SPC_MAX`)
pub const SPC_MAX: usize = 256;
/// 이름 칸 (9.0.23 `rsh_name[..][64]`: 63 글자 + 끝)
const NAME_MAX: usize = 63;
/// 훑을 파일 크기 범위 (9.0.23 `sz < 8192 || sz > MSX_ROM_MAX` 는 건너뜀)
pub const SCAN_MIN: usize = 8192;
pub const SCAN_MAX: usize = 2 << 20;
/// 표 파일 (9.0.23 `RSH_PATH` = `0:\Databases\x86msx_romsha.txt`)
pub const PATH: &str = "\\Databases\\x86msx_romsha.txt";
/// 훑을 폴더
pub const SHARED: &str = "\\Machines\\Shared Roms";
/// 롬을 기억하는 최소 크기 (9.0.23 `rom_seen_cb`: `n < 1024` 이면 적지 않음)
const SEEN_MIN: usize = 1024;

/// 껍데기가 주는 파일 길 (경로는 펌웨어 꼴 `\Machines\...`)
pub trait ShaIo {
    /// 폴더 `dir` 의 파일 이름을 차례로 `f` 에 준다 (폴더는 안 줌, `f` 가 `false` 면 멈춤). 폴더를 못 열면 `false`
    fn list(&mut self, dir: &str, f: &mut dyn FnMut(&str) -> bool) -> bool;
    /// 파일을 `buf` 앞에 읽고 크기 (없거나 `buf` 보다 크면 `None`)
    fn read(&mut self, path: &str, buf: &mut [u8]) -> Option<usize>;
    /// 파일의 SHA-1 — 크기가 [`SCAN_MIN`] 이상 [`SCAN_MAX`] 이하일 때만 (아니면 `None`). 읽을 임시 메모리(2 MiB)는 구현이 쥔다(처음 훑을 때만 잡음)
    fn sha_of(&mut self, path: &str) -> Option<Hex>;
    /// 파일을 통째로 쓴다 (폴더는 만듦). 되었으면 `true`
    fn write(&mut self, path: &str, data: &[u8]) -> bool;
}

fn ieq(a: &[u8], b: &[u8]) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// 기억표 + Shared Roms 훑은 결과
pub struct RomSha {
    name: [[u8; 64]; RSH_MAX],
    name_n: [u8; RSH_MAX],
    sha: [Hex; RSH_MAX],
    n: usize,
    loaded: bool,
    // 훑은 결과 (9.0.23 `spc`): 파일 이름·SHA-1
    sp_name: [[u8; 64]; SPC_MAX],
    sp_name_n: [u8; SPC_MAX],
    sp_sha: [Hex; SPC_MAX],
    sp_n: usize,
    scanned: bool,
}

impl Default for RomSha {
    fn default() -> Self {
        Self::new()
    }
}

impl RomSha {
    pub const fn new() -> Self {
        Self {
            name: [[0; 64]; RSH_MAX],
            name_n: [0; RSH_MAX],
            sha: [[0; 40]; RSH_MAX],
            n: 0,
            loaded: false,
            sp_name: [[0; 64]; SPC_MAX],
            sp_name_n: [0; SPC_MAX],
            sp_sha: [[0; 40]; SPC_MAX],
            sp_n: 0,
            scanned: false,
        }
    }

    /// 표 글을 읽어 넣는다 (9.0.23 `rsh_load`): 줄마다 40 자 소문자 16진 + 공백 + 이름(`\r` 앞까지, 63 글자까지). 이름이 비면 줄을 버리고 128 줄까지
    pub fn parse(&mut self, text: &[u8]) {
        self.n = 0;
        for line in text.split(|&c| c == b'\n') {
            if self.n >= RSH_MAX {
                break;
            }
            if line.len() < 41
                || !line[..40]
                    .iter()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
                || line[40] != b' '
            {
                continue;
            }
            let nm = &line[41..];
            let k = nm
                .iter()
                .position(|&c| c == b'\r')
                .unwrap_or(nm.len())
                .min(NAME_MAX);
            if k == 0 {
                continue;
            }
            self.sha[self.n].copy_from_slice(&line[..40]);
            self.name[self.n][..k].copy_from_slice(&nm[..k]);
            self.name_n[self.n] = k as u8;
            self.n += 1;
        }
        self.loaded = true;
    }

    fn name_at(&self, i: usize) -> &[u8] {
        &self.name[i][..usize::from(self.name_n[i])]
    }

    /// 이름(대소문자 무시)의 마지막 줄 번호
    fn index_of(&self, base: &str) -> Option<usize> {
        (0..self.n)
            .rev()
            .find(|&i| ieq(self.name_at(i), base.as_bytes()))
    }

    /// 이름 `base` 로 기억해 둔 SHA-1
    pub fn find(&self, base: &str) -> Option<Hex> {
        self.index_of(base).map(|i| self.sha[i])
    }

    /// 읽은 롬 `data` 를 기억한다 (9.0.23 `rom_seen_cb`): 1 KiB 보다 작으면 안 적고, 같은 이름·같은 SHA-1 이면 그대로, 새 이름은 128 개까지.
    /// 표가 바뀌었으면 `true` (부르는 쪽이 [`RomSha::to_text`] 를 저장)
    pub fn seen(&mut self, base: &str, data: &[u8]) -> bool {
        if data.len() < SEEN_MIN {
            return false;
        }
        let hex = romdb::sha1_hex(data);
        let k = match self.index_of(base) {
            Some(k) if self.sha[k] == hex => return false,
            Some(k) => k,
            None => {
                if self.n >= RSH_MAX {
                    return false;
                }
                let k = self.n;
                self.n += 1;
                let l = base.len().min(NAME_MAX);
                self.name[k] = [0; 64];
                self.name[k][..l].copy_from_slice(&base.as_bytes()[..l]);
                self.name_n[k] = l as u8;
                k
            }
        };
        self.sha[k] = hex;
        true
    }

    /// 표를 글로 (줄마다 "sha1 이름\r\n", 9.0.23 `rsh_save`). 쓴 바이트 수
    pub fn to_text(&self, out: &mut [u8]) -> usize {
        let mut n = 0;
        for i in 0..self.n {
            let nm = self.name_at(i);
            if n + 40 + 1 + nm.len() + 2 > out.len() {
                break;
            }
            out[n..n + 40].copy_from_slice(&self.sha[i]);
            out[n + 40] = b' ';
            out[n + 41..n + 41 + nm.len()].copy_from_slice(nm);
            out[n + 41 + nm.len()..n + 43 + nm.len()].copy_from_slice(b"\r\n");
            n += 43 + nm.len();
        }
        n
    }

    /// 기억표를 파일에서 한 번 읽는다 (9.0.23 `rsh_load`, 없으면 빈 표)
    fn load(&mut self, io: &mut dyn ShaIo) {
        if self.loaded {
            return;
        }
        let mut text = [0u8; RSH_MAX * 112];
        let n = io.read(PATH, &mut text).unwrap_or(0);
        self.parse(&text[..n]);
    }

    /// Shared Roms 를 한 번 훑어 파일마다 SHA-1 을 잰다 (9.0.23 `sp_scan`: 8 KiB 이상 2 MiB 이하 파일, 256 개까지)
    fn scan(&mut self, io: &mut dyn ShaIo) {
        if self.scanned {
            return;
        }
        self.scanned = true;
        // 목록을 먼저 모으고(목록 도중에는 읽지 않으려고) 하나씩 읽는다
        let mut names = [[0u8; 64]; SPC_MAX];
        let mut lens = [0u8; SPC_MAX];
        let mut k = 0;
        io.list(SHARED, &mut |nm| {
            if nm.len() <= NAME_MAX && k < SPC_MAX {
                names[k][..nm.len()].copy_from_slice(nm.as_bytes());
                lens[k] = nm.len() as u8;
                k += 1;
            }
            k < SPC_MAX
        });
        for i in 0..k {
            let Ok(nm) = core::str::from_utf8(&names[i][..usize::from(lens[i])]) else {
                continue;
            };
            let mut path = [0u8; 160];
            let p = join(&mut path, &[SHARED, "\\", nm]);
            let Some(sha) = io.sha_of(p) else { continue };
            self.sp_sha[self.sp_n] = sha;
            self.sp_name[self.sp_n] = names[i];
            self.sp_name_n[self.sp_n] = lens[i];
            self.sp_n += 1;
        }
    }

    /// 이름이 `base` 인 롬이 기종 폴더에 없을 때 (9.0.23 `rom_find_cb`): 적어 둔 SHA-1 과 같은 Shared Roms 파일을 `buf` 에 읽고 크기를 돌려준다
    pub fn find_file(&mut self, io: &mut dyn ShaIo, base: &str, buf: &mut [u8]) -> Option<usize> {
        self.load(io);
        let want = self.find(base)?;
        self.scan(io);
        let i = (0..self.sp_n).find(|&i| self.sp_sha[i] == want)?;
        let nm = core::str::from_utf8(&self.sp_name[i][..usize::from(self.sp_name_n[i])]).ok()?;
        let mut path = [0u8; 160];
        let p = join(&mut path, &[SHARED, "\\", nm]);
        io.read(p, buf)
    }

    /// 읽은 롬을 기억하고 표가 바뀌면 파일에 쓴다 (9.0.23 `rom_seen_cb`: 표를 읽은 뒤 적용)
    pub fn remember(&mut self, io: &mut dyn ShaIo, base: &str, data: &[u8]) {
        if data.len() < SEEN_MIN {
            return;
        }
        self.load(io);
        if self.seen(base, data) {
            let mut text = [0u8; RSH_MAX * 112];
            let n = self.to_text(&mut text);
            let _ = io.write(PATH, &text[..n]);
        }
    }
}

/// 조각을 이어 붙인 글 (넘치면 잘림)
fn join<'a>(buf: &'a mut [u8], parts: &[&str]) -> &'a str {
    let mut n = 0;
    for p in parts {
        let k = p.len().min(buf.len() - n);
        buf[n..n + k].copy_from_slice(&p.as_bytes()[..k]);
        n += k;
    }
    core::str::from_utf8(&buf[..n]).unwrap_or("")
}

