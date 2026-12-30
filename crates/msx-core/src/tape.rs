// made in Kim.T.W. 수정일 : 2026-12-30
//! 카세트 테이프 (9.0.23 `msx.c` 의 `tape_trap`): BIOS 테이프 루틴(00E1h~00F3h)을 대신 처리하고 RET 한다.
//! 테이프는 `.cas` 바이트 덩이 — 8바이트 경계에 머리표(`1F A6 DE BA CC 13 7D 74`)가 붙은 블록들.
//! 소리(아날로그 신호)는 만들지 않는다 — BIOS 루틴을 가로채 파일을 바로 읽고 쓴다.

use crate::mem::MemoryMap;
use crate::z80::Z80;

/// `.cas` 블록 머리표
pub const CAS_HEADER: [u8; 8] = [0x1F, 0xA6, 0xDE, 0xBA, 0xCC, 0x13, 0x7D, 0x74];

/// 테이프 안 파일 하나 (9.0.23 `tape_fpos`·`tape_ftype`·`tape_fname`)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TapeFile {
    /// 파일 머리 블록의 바이트 자리
    pub pos: u32,
    /// 종류 (D3h BASIC · EAh ASCII · D0h BIN)
    pub kind: u8,
    /// 이름 6글자 (인쇄할 수 없는 바이트는 `?`)
    pub name: [u8; 6],
}

/// 테이프 안 파일 목록 한도 (9.0.23 `TAPE_POS_N`)
pub const TAPE_FILES_MAX: usize = 16;

/// 끼운 테이프
#[derive(Default)]
pub struct Tape<'a> {
    buf: Option<&'a mut [u8]>,
    size: usize,
    pos: usize,
    motor: bool,
    dirty: bool,
    /// 사용자가 정지 단추를 눌러 둠: BIOS 가 읽거나 쓰려 하면 그 자리에서 기다린다 (상태 파일에는 안 넣음)
    stop: bool,
    /// 방금 `trap` 이 정지 때문에 명령을 미뤘다
    waiting: bool,
    frame: u64,
    last_frame: u64,
}

// 프레임 세기(`frame`·`last_frame`)는 모터 자동 끔용 장식이라 상태에도 비교에도 넣지 않는다
impl core::fmt::Debug for Tape<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Tape").field("loaded", &self.buf.is_some()).field("size", &self.size).field("pos", &self.pos).field("motor", &self.motor).field("dirty", &self.dirty).finish()
    }
}

impl crate::state::Field for Tape<'_> {
    /// 자리와 모터만 (내용은 셸이 끼운 것 그대로)
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; pos, motor);
        v.leave();
        if v.loading() {
            self.pos = self.pos.min(self.size); // 다른 테이프를 끼운 채 불러와도 끝을 넘지 않게
            self.last_frame = if self.motor { self.frame } else { 0 };
            self.stop = false; // 저장할 때는 돌던 테이프
            self.waiting = false;
        }
    }
}

impl<'a> Tape<'a> {
    /// 테이프를 끼운다(`buf` 전체가 용량, 앞 `size` 바이트가 내용). `None` = 빼기.
    pub fn insert(&mut self, buf: Option<&'a mut [u8]>, size: usize) {
        self.size = buf.as_ref().map_or(0, |b| size.min(b.len()));
        self.buf = buf;
        self.pos = 0;
        self.dirty = false;
        self.motor = false;
        self.stop = false;
        self.waiting = false;
        self.last_frame = 0;
    }

    /// 끼워져 있는가
    pub fn loaded(&self) -> bool {
        self.buf.is_some()
    }

    /// 모터가 켜져 있는가
    pub fn motor(&self) -> bool {
        self.motor
    }

    /// 읽거나 쓰는 중인가: BASIC 은 블록 사이마다 모터를 잠깐 끄므로 마지막으로 건드린 뒤 1 초까지는 이어지는 것으로 친다
    pub fn active(&self) -> bool {
        self.motor || (self.last_frame != 0 && self.frame - self.last_frame < 60)
    }

    /// 정지 단추가 눌려 있는가
    pub fn stopped(&self) -> bool {
        self.stop
    }

    /// 정지·재생 단추
    pub fn set_stop(&mut self, on: bool) {
        self.stop = on;
        if self.motor {
            self.last_frame = self.frame;
        }
    }

    /// 정지 때문에 MSX 가 테이프 루틴에서 기다리는 중인가
    pub fn waiting(&self) -> bool {
        self.waiting
    }

    /// 읽기·쓰기 자리(바이트)
    pub fn pos(&self) -> usize {
        self.pos
    }

    /// 내용 길이(바이트)
    pub fn size(&self) -> usize {
        self.size
    }

    /// 쓴 적이 있는가(저장할 것이 있는가)
    pub fn dirty(&self) -> bool {
        self.dirty
    }

    /// 지금 내용(저장용)
    pub fn data(&self) -> &[u8] {
        self.buf.as_deref().map_or(&[], |b| &b[..self.size])
    }

    /// 테이프 안 파일 목록 (9.0.23 `tape_scan`): 8바이트 경계의 블록 머리표 뒤 10바이트가 같은 종류 바이트(D3h·EAh·D0h)면 파일 머리.
    /// `out` 에 앞에서부터 채우고 개수를 돌려준다(최대 [`TAPE_FILES_MAX`]).
    pub fn scan(&self, out: &mut [TapeFile; TAPE_FILES_MAX]) -> usize {
        let b = self.data();
        let mut n = 0usize;
        let mut p = 0usize;
        while p + 24 <= b.len() && n < TAPE_FILES_MAX {
            if b[p..p + 8] == CAS_HEADER {
                let h = &b[p + 8..];
                let t = h[0];
                if matches!(t, 0xD3 | 0xEA | 0xD0) && h[1..10].iter().all(|&x| x == t) {
                    let mut name = [0u8; 6];
                    for (d, &c) in name.iter_mut().zip(&h[10..16]) {
                        *d = if (32..127).contains(&c) { c } else { b'?' };
                    }
                    out[n] = TapeFile { pos: p as u32, kind: t, name };
                    n += 1;
                    p += 16;
                }
            }
            p += 8;
        }
        n
    }

    /// 읽기 자리를 옮긴다 (테이프 안 파일 고르기, 9.0.23 `M->tape_pos = tape_fpos[i]`). 내용 밖이면 끝으로
    pub fn seek(&mut self, pos: usize) {
        self.pos = pos.min(self.size);
    }

    /// 빨리 감기로 갈 자리: 다음에 읽을 파일 머리 바로 앞. 뒤에 파일이 없으면 다음 블록 머리표 앞, 그것도 없으면 끝
    pub fn next_read(&self) -> usize {
        let b = self.data();
        let mut block = None;
        let mut p = (self.pos / 8 + 1) * 8;
        while p + 8 <= b.len() {
            if b[p..p + 8] == CAS_HEADER {
                if file_head(&b[p + 8..]) {
                    return p;
                }
                block.get_or_insert(p);
            }
            p += 8;
        }
        block.unwrap_or(self.size)
    }

    /// 뒤로 감기로 갈 자리: 지금 읽는 파일의 머리 (이미 머리에 있으면 그 앞 파일), 없으면 맨 앞
    pub fn prev_read(&self) -> usize {
        let b = self.data();
        let mut p = self.pos.div_ceil(8) * 8;
        while p >= 8 {
            p -= 8;
            if p + 8 <= b.len() && b[p..p + 8] == CAS_HEADER && file_head(&b[p + 8..]) {
                return p;
            }
        }
        0
    }

    /// 테이프를 맨 앞으로 감는다
    pub fn rewind(&mut self) {
        self.pos = 0;
    }

    fn put(&mut self, v: u8) {
        let Some(b) = self.buf.as_deref_mut() else { return };
        if self.pos >= b.len() {
            return;
        }
        b[self.pos] = v;
        self.pos += 1;
        self.size = self.pos; // 쓰면 그 뒤는 지워진 것으로
        self.dirty = true;
    }

    fn cap(&self) -> usize {
        self.buf.as_deref().map_or(0, <[u8]>::len)
    }

    /// 프레임 끝: 4 초 넘게 테이프를 안 건드리면 모터를 끈다(9.0.23 4.0.34 — 다 읽은 뒤 모터가 켜진 채 남는 것 막기)
    pub fn frame_end(&mut self) {
        self.frame += 1;
        if self.motor && self.frame - self.last_frame > 240 {
            self.motor = false;
        }
    }

    /// 명령 실행 전에 부른다: PC 가 BIOS 테이프 루틴이면 대신 처리하고 RET 한 뒤 `true`(그 명령은 실행하지 않음, 100 사이클 씀).
    /// 정지 단추가 눌려 있으면 읽기·쓰기는 PC 를 그대로 두고 `true` — 다시 재생하거나 `brk`(Ctrl+STOP)일 때까지 기다린다.
    pub fn trap(&mut self, cpu: &mut Z80, mem: &MemoryMap<'_>, brk: bool) -> bool {
        self.waiting = false;
        let pc = cpu.pc;
        if self.buf.is_none() || !matches!(pc, 0x00E1 | 0x00E4 | 0x00E7 | 0x00EA | 0x00ED | 0x00F0 | 0x00F3) {
            return false;
        }
        // 페이지 0 이 BIOS 일 때만
        if mem.primary & 3 != 0 || (mem.subslotted[0] && mem.subslot[0] & 3 != 0) {
            return false;
        }
        let a = cpu.a();
        if pc != 0x00F3 {
            self.last_frame = self.frame;
        }
        let mut carry = false;
        let hold = self.stop && matches!(pc, 0x00E1 | 0x00E4 | 0x00EA | 0x00ED);
        if hold && !brk {
            self.waiting = true;
            self.motor = true; // MSX 쪽은 모터를 켜 둔 채 기다린다
            return true;
        }
        match pc {
            _ if hold => {
                carry = true; // Ctrl+STOP: BIOS 처럼 캐리로 끝냄
                self.motor = false;
            }
            0x00E1 => {
                // TAPION: 다음 블록 머리표 찾기
                let mut p = (self.pos + 7) & !7;
                carry = true;
                let b = self.buf.as_deref().unwrap_or(&[]);
                while p + 8 <= self.size {
                    if b[p..p + 8] == CAS_HEADER {
                        self.pos = p + 8;
                        carry = false;
                        break;
                    }
                    p += 8;
                }
                self.motor = true;
            }
            0x00E4 => {
                // TAPIN: 한 바이트 읽기
                if self.pos < self.size {
                    let v = self.buf.as_deref().map_or(0, |b| b[self.pos]);
                    self.pos += 1;
                    cpu.af = (cpu.af & 0x00FF) | (u16::from(v) << 8);
                } else {
                    carry = true;
                }
            }
            0x00EA => {
                // TAPOON: 8바이트 경계까지 채우고 머리표 쓰기
                while self.pos & 7 != 0 {
                    self.put(0);
                }
                for h in CAS_HEADER {
                    self.put(h);
                }
                self.motor = true;
                carry = self.pos + 8 > self.cap();
            }
            0x00ED => {
                // TAPOUT: 한 바이트 쓰기
                self.put(a);
                carry = self.pos >= self.cap();
            }
            0x00E7 | 0x00F0 => self.motor = false, // TAPIOF / TAPOOF
            _ => {
                // STMOTR: 0 끄기, 1 켜기, FF 바꾸기 — BIOS 원래 코드도 실행(PPI 모터 비트)
                self.motor = if a == 0xFF { !self.motor } else { a != 0 };
                if self.motor {
                    self.last_frame = self.frame;
                }
                return false;
            }
        }
        cpu.af = (cpu.af & !1) | u16::from(carry);
        let sp = cpu.sp;
        cpu.pc = u16::from(mem.read_table(sp)) | (u16::from(mem.read_table(sp.wrapping_add(1))) << 8);
        cpu.sp = sp.wrapping_add(2);
        true
    }
}

/// 블록 머리표 뒤가 파일 머리인가 (같은 종류 바이트 10개와 이름 6글자)
fn file_head(h: &[u8]) -> bool {
    h.len() >= 16 && matches!(h[0], 0xD3 | 0xEA | 0xD0) && h[1..10].iter().all(|&x| x == h[0])
}

