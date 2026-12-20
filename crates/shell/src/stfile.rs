// made in Kim.T.W. 수정일 : 2026-12-20
//! 상태 파일의 껍데기 덩이 `RFHD` (S2d-2) — 9.0.23 `FEHD`(기종·매체 경로를 맨 앞에)와 같은 자리, 내용은 `키=값` 줄.
//! 기계 상태(`msx_core::state`)는 디스크 이미지·롬 내용을 담지 않으므로, 불러오기 전에 **같은 기종·같은 매체**인지 이것으로 본다.
//! 파일은 9.0.23 처럼 부팅 USB `States\stateNNNN.sta`(저장할 때마다 아직 없는 가장 작은 번호), 빠른 저장은 `States\quicksave.sta`. 불러오기 창은 [`StList`] — 새것부터, 날짜와 기종 이름.
//!
//! 판 2 (대조 점검 28·29·35번): 9.0.23 `StHeader` 처럼 **모든 카트리지 슬롯**(`MSX_CART_SLOTS` = 8)의 롬 경로·매퍼·특수 카트리지 번호와 테이프,
//! 속도(`speed`·`speed_max`)·슬롯 확장을 적는다. 특수 카트리지 번호는 9.0.23 저장 번호(`sp_code`: 0 → 64, 1 → 65, 그 밖은 100 + kind — 마스터님 결정 2026-11-28).
//! 판 1 (그 전 R 파일): 슬롯 A 롬 하나, `cart1special` 은 spcat **kind** 값(25·62·65·75·76·SCSI 45·50~57), `cart2special` 은 158(Gfx9000)뿐 — 덩이 판 번호로 구별해 그 판의 칸만 비교한다.

/// 카트리지 슬롯 수 (9.0.23 `MSX_CART_SLOTS`)
pub const CART_N: usize = 8;
/// 덩이 이름·판
pub const TAG: [u8; 4] = *b"RFHD";
pub const VER: u32 = 2;

/// 상태 파일 폴더
pub const DIR: &str = "States";
/// 불러오기 창에 담는 수 (9.0.23 `st_list[64]`)
pub const LIST_MAX: usize = 64;
/// 파일 이름 길이 한도 (목록에 담는 것)
pub const NAME_MAX: usize = 64;

/// `States/<name>` 꼴의 경로
#[derive(Clone, Copy)]
pub struct Path {
    b: [u8; 8 + NAME_MAX],
    n: usize,
}

impl Path {
    pub fn new(name: &str) -> Self {
        let mut p = Self {
            b: [0; 8 + NAME_MAX],
            n: 0,
        };
        for part in [DIR, "/", name] {
            let k = part.len().min(p.b.len() - p.n);
            p.b[p.n..p.n + k].copy_from_slice(&part.as_bytes()[..k]);
            p.n += k;
        }
        p
    }
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.b[..self.n]).unwrap_or("")
    }
    /// 파일 이름만
    pub fn name(&self) -> &str {
        self.as_str().get(DIR.len() + 1..).unwrap_or("")
    }
}

/// 폴더 목록 꾸러미에서 아직 없는 `stateNNNN.sta` 의 첫 번호 (9.0.23 `next_free_name`: 1~9999, 대소문자 무시)
pub fn next_free(packed: &[u8]) -> Option<Path> {
    let mut used = [0u64; 157];
    for e in io_svc::dirent::entries(packed) {
        let b = e.name.as_bytes();
        if b.len() == 13
            && b[..5].eq_ignore_ascii_case(b"state")
            && b[9..].eq_ignore_ascii_case(b".sta")
            && b[5..9].iter().all(u8::is_ascii_digit)
        {
            let k = b[5..9]
                .iter()
                .fold(0usize, |a, &d| a * 10 + usize::from(d - b'0'));
            used[k / 64] |= 1 << (k % 64);
        }
    }
    let k = (1..10_000usize).find(|&k| used[k / 64] & (1 << (k % 64)) == 0)?;
    let mut name = *b"state0000.sta";
    for (i, d) in [1000, 100, 10, 1].into_iter().enumerate() {
        name[5 + i] = b'0' + (k / d % 10) as u8;
    }
    Some(Path::new(core::str::from_utf8(&name).ok()?))
}

/// 불러오기 창의 한 항목
#[derive(Clone, Copy)]
pub struct StEnt {
    name: [u8; NAME_MAX],
    len: u8,
    /// FAT 꼴 `날짜 << 16 | 시각`
    pub mtime: u32,
    /// 파일 머리의 기종 이름 (아직 안 읽었거나 상태 파일이 아니면 빈 글)
    machine: Text,
}

impl StEnt {
    const EMPTY: StEnt = StEnt {
        name: [0; NAME_MAX],
        len: 0,
        mtime: 0,
        machine: Text::new(),
    };
    pub fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..usize::from(self.len)]).unwrap_or("")
    }
    pub fn machine(&self) -> &str {
        self.machine.as_str()
    }
    /// 파일 앞부분에서 기종 이름을 읽는다 (R 은 `RFHD`, 9.0.23 파일은 `FEHD` — 둘 다 파일 맨 앞 덩이)
    pub fn set_head(&mut self, head: &[u8]) {
        if head.starts_with(msx_core::state_c::MAGIC_C) {
            // 9.0.23: 파일 머리 8 + 덩이 머리 12 + `build[16]` 뒤가 `machine[128]`
            if head.get(8..12) == Some(b"FEHD".as_slice()) {
                let d = head.get(36..head.len().min(36 + 64)).unwrap_or(&[]);
                let n = d.iter().position(|&c| c == 0).unwrap_or(d.len());
                self.machine
                    .set(core::str::from_utf8(&d[..n]).unwrap_or(""));
            }
        } else if let Some((ver, d)) = msx_core::state::find_chunk(head, TAG) {
            self.machine = Media::decode(d, ver).machine;
        }
    }
    /// 9.0.23 목록의 날짜 글 `YYYY-MM-DD  HH:MM`
    pub fn date_text(&self) -> [u8; 17] {
        let (d, t) = (self.mtime >> 16, self.mtime & 0xFFFF);
        let mut out = *b"0000-00-00  00:00";
        for (at, w, v) in [
            (0, 4, 1980 + (d >> 9)),
            (5, 2, (d >> 5) & 15),
            (8, 2, d & 31),
            (12, 2, t >> 11),
            (15, 2, (t >> 5) & 63),
        ] {
            let mut v = v;
            for k in (0..w).rev() {
                out[at + k] = b'0' + (v % 10) as u8;
                v /= 10;
            }
        }
        out
    }
}

/// 불러오기 창의 목록 (9.0.23 `open_state_list`: `States` 의 `.sta`, 새것부터, 64 개까지 — 폴더에 나온 순서로 먼저 채움)
pub struct StList {
    ents: [StEnt; LIST_MAX],
    n: usize,
}

impl StList {
    pub fn collect(packed: &[u8]) -> Self {
        let mut l = Self {
            ents: [StEnt::EMPTY; LIST_MAX],
            n: 0,
        };
        for e in io_svc::dirent::entries(packed) {
            let b = e.name.as_bytes();
            if l.n >= LIST_MAX
                || e.kind == io_svc::dirent::Kind::Dir
                || b.len() < 5
                || b.len() > NAME_MAX
                || !b[b.len() - 4..].eq_ignore_ascii_case(b".sta")
            {
                continue;
            }
            let mut ent = StEnt {
                mtime: e.mtime,
                len: b.len() as u8,
                ..StEnt::EMPTY
            };
            ent.name[..b.len()].copy_from_slice(b);
            l.ents[l.n] = ent;
            l.n += 1;
        }
        // 새것부터 (분까지 비교, 같으면 나온 순서 — 9.0.23 `st_date_key`)
        for i in 1..l.n {
            let mut j = i;
            while j > 0 && l.ents[j].mtime >> 5 > l.ents[j - 1].mtime >> 5 {
                l.ents.swap(j, j - 1);
                j -= 1;
            }
        }
        l
    }
    pub fn items(&self) -> &[StEnt] {
        &self.ents[..self.n]
    }
    pub fn item_mut(&mut self, i: usize) -> Option<&mut StEnt> {
        self.ents[..self.n].get_mut(i)
    }
}

const LEN: usize = 128;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Text {
    b: [u8; LEN],
    n: usize,
}

impl Text {
    const fn new() -> Self {
        Self { b: [0; LEN], n: 0 }
    }
    fn set(&mut self, s: &str) {
        let s = s.trim();
        let n = s.len().min(LEN);
        // 글자 경계에서 자름
        let n = (0..=n).rev().find(|&k| s.is_char_boundary(k)).unwrap_or(0);
        self.b[..n].copy_from_slice(&s.as_bytes()[..n]);
        self.n = n;
    }
    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.b[..self.n]).unwrap_or("")
    }
}

impl core::fmt::Debug for Text {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:?}", self.as_str())
    }
}

/// 경로 비교: 드라이브 `0:`·앞 구분자를 떼고 `\` 와 `/` 를 같게, 대소문자 무시 (FAT — 9.0.23 경로 `0:\ROMS\A.ROM` 와 R 경로 `ROMS/A.ROM` 이 같음)
fn path_eq(a: &str, b: &str) -> bool {
    fn norm(s: &str) -> &str {
        let s = s.strip_prefix("0:").unwrap_or(s);
        s.trim_start_matches(['\\', '/'])
    }
    let (a, b) = (norm(a), norm(b));
    a.len() == b.len()
        && a.bytes().zip(b.bytes()).all(|(x, y)| {
            x == y
                || (matches!(x, b'\\' | b'/') && matches!(y, b'\\' | b'/'))
                || x.eq_ignore_ascii_case(&y)
        })
}

/// 상태 불러오기 앞에서 다시 꽂을 것 ([`Media::reinsert_plan`])
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reinsert {
    /// 슬롯 확장을 파일 값으로 바꿈
    pub expand: bool,
    /// 빼고 다시 꽂을(또는 빼기만 할) 카트리지 칸
    pub cart: [bool; CART_N],
    pub disk: [bool; 2],
    pub tape: bool,
}

/// 기종·매체 (경로는 USB 안, `/` 꼴)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Media {
    machine: Text,
    /// 슬롯마다 롬 파일 경로 (9.0.23 `cart_path[n]` — 특수 카트리지·빈 칸은 빈 글)
    cart: [Text; CART_N],
    /// 슬롯마다 롬 카트리지 매퍼 번호 (`Mapper as u8`, 롬이 아니면 255)
    pub cart_mapper: [u8; CART_N],
    /// 슬롯마다 특수 카트리지 9.0.23 저장 번호 (`sp_code` — 158 = Gfx9000, 176 = Makoto, 0 = 없음)
    pub special: [u8; CART_N],
    disk_a: Text,
    disk_b: Text,
    hard: Text,
    /// 카세트 파일 (9.0.23 `tape_path`, 꽂혀 있을 때만)
    tape: Text,
    /// 저장 때 본체 VDP 가 V9968 이었다 (옵션>화면>VDP 종류 설정 — 슬롯 칸이 아님). 불러올 때 이 파일에 맞춰 VDP 종류를 바꾼 뒤 읽는다 (바꿀 수 없으면 거절)
    pub v9968: bool,
    /// FM Towns 음원이 켜져 있음 (슬롯 안 씀, F3)
    pub fmtown: bool,
    /// Makoto·Dual PSG 칩이 켜져 있음 (시작 때는 슬롯 없이 켬)
    pub makoto: bool,
    pub dual_psg: bool,
    /// Gfx9000 (V9990) 이 켜져 있음
    pub gfx9000: bool,
    /// 슬롯 확장 (9.0.23 `slot_expand` = 기종 기본값과 다른 비트 — 다르면 [`Media::expand_only_differs`] 일 때만 바꿔 불러옴)
    pub slot_expand: u8,
    /// 속도 % (9.0.23 `speed`, 0 = 적지 않음)·최대 속도 (`speed_max`) — 비교하지 않고 불러온 뒤 되살린다
    pub speed: u16,
    pub speed_max: bool,
    /// 판 1 꼴의 슬롯 A 특수 카트리지 (spcat kind: 25·62·65·75·76·SCSI) — 판 1 파일과 비교할 때만
    pub old_special_a: u8,
    /// 이 머리의 판 (읽은 파일의 덩이 판, 지금 기계는 [`VER`])
    pub ver: u32,
}

impl Default for Media {
    fn default() -> Self {
        Self::new()
    }
}

impl Media {
    pub const fn new() -> Self {
        Self {
            machine: Text::new(),
            cart: [Text::new(); CART_N],
            cart_mapper: [255; CART_N],
            special: [0; CART_N],
            disk_a: Text::new(),
            disk_b: Text::new(),
            hard: Text::new(),
            tape: Text::new(),
            v9968: false,
            fmtown: false,
            makoto: false,
            dual_psg: false,
            gfx9000: false,
            slot_expand: 0,
            speed: 0,
            speed_max: false,
            old_special_a: 0,
            ver: VER,
        }
    }
    pub fn set_machine(&mut self, s: &str) {
        self.machine.set(s);
    }
    /// 슬롯 `n` 을 롬 카트리지로 (특수 번호는 지움)
    pub fn set_cart(&mut self, n: usize, path: &str, mapper: u8) {
        if n < CART_N {
            self.cart[n].set(path);
            self.cart_mapper[n] = mapper;
            self.special[n] = 0;
        }
    }
    /// 슬롯 `n` 을 특수 카트리지로 (9.0.23 저장 번호, 경로·매퍼는 지움)
    pub fn set_special(&mut self, n: usize, code: u8) {
        if n < CART_N {
            self.cart[n].set("");
            self.cart_mapper[n] = 255;
            self.special[n] = code;
        }
    }
    /// 슬롯 `n` 을 비움
    pub fn clear_slot(&mut self, n: usize) {
        self.set_special(n, 0);
    }
    pub fn set_disk_a(&mut self, s: &str) {
        self.disk_a.set(s);
    }
    pub fn set_disk_b(&mut self, s: &str) {
        self.disk_b.set(s);
    }
    pub fn set_hard(&mut self, s: &str) {
        self.hard.set(s);
    }
    pub fn set_tape(&mut self, s: &str) {
        self.tape.set(s);
    }
    pub fn machine(&self) -> &str {
        self.machine.as_str()
    }
    /// 슬롯 `n` 의 롬 경로
    pub fn cart(&self, n: usize) -> &str {
        self.cart.get(n).map_or("", Text::as_str)
    }
    pub fn disk_a(&self) -> &str {
        self.disk_a.as_str()
    }
    pub fn disk_b(&self) -> &str {
        self.disk_b.as_str()
    }
    pub fn hard(&self) -> &str {
        self.hard.as_str()
    }
    pub fn tape(&self) -> &str {
        self.tape.as_str()
    }

    /// 덩이 내용(`키=값` 줄, 판 [`VER`])을 `out` 에 쓰고 길이를 돌려준다
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut n = 0usize;
        let mut put = |s: &str| -> Option<()> {
            out.get_mut(n..n + s.len())?.copy_from_slice(s.as_bytes());
            n += s.len();
            Some(())
        };
        let mut nb = [0u8; 5];
        let num = |v: u32, b: &mut [u8; 5]| -> usize {
            // 10 진수 (최대 5 자리) — 앞 자리를 비운 길이
            let mut x = v.min(99_999);
            let mut i = b.len();
            loop {
                i -= 1;
                b[i] = b'0' + (x % 10) as u8;
                x /= 10;
                if x == 0 || i == 0 {
                    break;
                }
            }
            i
        };
        for (k, v) in [
            ("machine", self.machine.as_str()),
            ("diska", self.disk_a.as_str()),
            ("diskb", self.disk_b.as_str()),
            ("hard", self.hard.as_str()),
            ("tape", self.tape.as_str()),
        ] {
            put(k)?;
            put("=")?;
            put(v)?;
            put("\n")?;
        }
        // 슬롯마다 (빈 칸은 줄을 안 씀): cart<n>= 롬 경로, cart<n>mapper=, cart<n>special= 9.0.23 저장 번호
        for s in 0..CART_N {
            let d = [b'1' + s as u8];
            let d = core::str::from_utf8(&d).unwrap_or("1");
            if !self.cart[s].as_str().is_empty() {
                put("cart")?;
                put(d)?;
                put("=")?;
                put(self.cart[s].as_str())?;
                put("\n")?;
            }
            if self.cart_mapper[s] != 255 {
                let i = num(u32::from(self.cart_mapper[s]), &mut nb);
                put("cart")?;
                put(d)?;
                put("mapper=")?;
                put(core::str::from_utf8(&nb[i..]).unwrap_or("255"))?;
                put("\n")?;
            }
            if self.special[s] != 0 {
                let i = num(u32::from(self.special[s]), &mut nb);
                put("cart")?;
                put(d)?;
                put("special=")?;
                put(core::str::from_utf8(&nb[i..]).unwrap_or("0"))?;
                put("\n")?;
            }
        }
        for (k, on) in [
            ("v9968=1\n", self.v9968),
            ("fmtown=1\n", self.fmtown),
            ("makoto=1\n", self.makoto),
            ("dualpsg=1\n", self.dual_psg),
            ("gfx9000=1\n", self.gfx9000),
            ("speedmax=1\n", self.speed_max),
        ] {
            if on {
                put(k)?;
            }
        }
        if self.slot_expand != 0 {
            let i = num(u32::from(self.slot_expand), &mut nb);
            put("slotexpand=")?;
            put(core::str::from_utf8(&nb[i..]).unwrap_or("0"))?;
            put("\n")?;
        }
        if self.speed != 0 {
            let i = num(u32::from(self.speed), &mut nb);
            put("speed=")?;
            put(core::str::from_utf8(&nb[i..]).unwrap_or("100"))?;
            put("\n")?;
        }
        Some(n)
    }

    /// 덩이 내용 읽기 — `ver` = 덩이 판 (1 = 옛 R 파일: `cart`·`cartmapper` 는 슬롯 A, `cart1special` 은 spcat kind)
    pub fn decode(data: &[u8], ver: u32) -> Self {
        let mut m = Self::new();
        m.ver = ver;
        for line in data.split(|&b| b == b'\n') {
            let Ok(line) = core::str::from_utf8(line) else {
                continue;
            };
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let num = |d: u8| -> u8 { v.trim().parse().unwrap_or(d) };
            match k {
                "machine" => m.machine.set(v),
                "diska" => m.disk_a.set(v),
                "diskb" => m.disk_b.set(v),
                "hard" => m.hard.set(v),
                "tape" => m.tape.set(v),
                "v9968" => m.v9968 = v.trim() == "1",
                "fmtown" => m.fmtown = v.trim() == "1",
                "makoto" => m.makoto = v.trim() == "1",
                "dualpsg" => m.dual_psg = v.trim() == "1",
                "gfx9000" => m.gfx9000 = v.trim() == "1",
                "speedmax" => m.speed_max = v.trim() == "1",
                "slotexpand" => m.slot_expand = num(0),
                "speed" => m.speed = v.trim().parse().unwrap_or(0),
                // 판 1
                "cart" if ver == 1 => m.cart[0].set(v),
                "cartmapper" if ver == 1 => m.cart_mapper[0] = num(255),
                "cart1special" if ver == 1 => m.old_special_a = num(0),
                "cart2special" if ver == 1 => m.special[1] = num(0),
                _ if ver >= 2 => {
                    // cart<n>, cart<n>mapper, cart<n>special (n = 1~8)
                    let Some(r) = k.strip_prefix("cart") else {
                        continue;
                    };
                    let Some(&d) = r.as_bytes().first() else {
                        continue;
                    };
                    if !(b'1'..=b'8').contains(&d) {
                        continue;
                    }
                    let s = usize::from(d - b'1');
                    match &r[1..] {
                        "" => m.cart[s].set(v),
                        "mapper" => m.cart_mapper[s] = num(255),
                        "special" => m.special[s] = num(0),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        m.forget_old_v9968()
    }

    /// 없앤 V9968 롬팩(종류 71 = 설정 값 171)이 든 슬롯 칸은 비운 것으로 본다 — 옛 상태 파일의 171 이 "쓰인 칸"으로 읽혀 같은 기종 판정·다시 꽂기를 틀어지게 하지 않도록 (2026-12-20).
    /// V9968 은 이제 옵션>화면>VDP 종류 설정이라 슬롯 칸이 아니다
    fn forget_old_v9968(mut self) -> Self {
        for s in &mut self.special {
            if *s == 171 {
                *s = 0;
            }
        }
        self
    }

    /// 9.0.23 `.sta` 의 `FEHD` 덩이 (`StHeader` — 뒤가 모자란 옛 파일은 0 으로 읽음, 9.0.23 `memset`·`memcpy(h, hp, hl)` 처럼). `ver` 는 0 으로 둔다.
    pub fn from_c_fehd(d: &[u8]) -> Self {
        // 9.0.23 kernel\fe_state.inc StHeader: build[16] machine[128] slot_expand i32 cart_path[8][1024] cart_name[8][64] cart_special[8] cart_mapper[8]
        // disk_path[2][1024] disk_name[2][64] disk_wp[2] tape_path[1024] tape_name[64] hd_path[1024] hd_name[64] pana_front pana_pause speed speed_max …
        const PATH: usize = 1024;
        const MACH: usize = 16;
        const EXP: usize = MACH + 128;
        const CPATH: usize = EXP + 4;
        const CSPEC: usize = CPATH + CART_N * PATH + CART_N * 64;
        const DPATH: usize = CSPEC + CART_N * 8;
        const TPATH: usize = DPATH + 2 * PATH + 2 * 64 + 8;
        const HPATH: usize = TPATH + PATH + 64;
        const SPEED: usize = HPATH + PATH + 64 + 8;
        let byte = |i: usize| d.get(i).copied().unwrap_or(0);
        let int =
            |at: usize| i32::from_le_bytes([byte(at), byte(at + 1), byte(at + 2), byte(at + 3)]);
        let text = |at: usize, max: usize| -> &str {
            let s = d
                .get(at.min(d.len())..(at + max).min(d.len()))
                .unwrap_or(&[]);
            let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
            core::str::from_utf8(&s[..n]).unwrap_or("")
        };
        let mut m = Self::new();
        m.ver = 0;
        m.machine.set(text(MACH, 128));
        m.slot_expand = int(EXP).clamp(0, 255) as u8;
        for s in 0..CART_N {
            m.cart[s].set(text(CPATH + s * PATH, PATH));
            m.special[s] = int(CSPEC + s * 4).clamp(0, 255) as u8;
        }
        m.disk_a.set(text(DPATH, PATH));
        m.disk_b.set(text(DPATH + PATH, PATH));
        m.tape.set(text(TPATH, PATH));
        m.hard.set(text(HPATH, PATH));
        m.speed = int(SPEED).clamp(0, 65_535) as u16;
        m.speed_max = int(SPEED + 4) != 0;
        m.forget_old_v9968()
    }

    /// 지금 기계(`self`)를 파일 머리(`f`)와 같게 하려면 다시 꽂을 것 (9.0.23 `state_load_from` 의 "매체를 저장 때와 같게").
    /// `None` = 다시 꽂아서 맞출 수 없음 (기종·하드·본체에 든 칩이 다르거나, 판 1 파일). `f.ver == 0` 은 9.0.23 `.sta` 머리 (매퍼 번호는 안 봄)
    pub fn reinsert_plan(&self, f: &Media) -> Option<Reinsert> {
        fn base(s: &str) -> &str {
            s.rsplit(['/', '\\']).next().unwrap_or("")
        }
        let machine = if f.ver == 0 {
            self.machine.as_str().is_empty()
                || base(f.machine.as_str()).eq_ignore_ascii_case(base(self.machine.as_str()))
        } else {
            self.machine
                .as_str()
                .eq_ignore_ascii_case(f.machine.as_str())
        };
        if f.ver == 1
            || !machine
            || !path_eq(self.hard.as_str(), f.hard.as_str())
            || (f.ver > 1 && self.fmtown != f.fmtown)
        {
            return None;
        }
        let used = |m: &Media, s: usize| {
            m.special[s] != 0 || !m.cart[s].as_str().is_empty() || m.cart_mapper[s] != 255
        };
        let mut p = Reinsert {
            expand: self.slot_expand != f.slot_expand,
            ..Reinsert::default()
        };
        for s in 0..CART_N {
            let (a, b) = (self.special[s], f.special[s]);
            // 9.0.23 머리: Makoto·Dual PSG 를 슬롯 없이 켠 것은 같다고 본다 ([`Media::same_c`])
            let slotless = f.ver == 0
                && a == 0
                && self.cart[s].as_str().is_empty()
                && self.cart_mapper[s] == 255
                && ((b == 176 && self.makoto) || (b == 175 && self.dual_psg));
            let differs = a != b
                || (a == 0
                    && (!path_eq(self.cart[s].as_str(), f.cart[s].as_str())
                        || (f.ver > 1 && self.cart_mapper[s] != f.cart_mapper[s])));
            p.cart[s] = if p.expand {
                used(self, s) || used(f, s)
            } else {
                differs && !slotless
            };
        }
        p.disk = [
            !path_eq(self.disk_a.as_str(), f.disk_a.as_str()),
            !path_eq(self.disk_b.as_str(), f.disk_b.as_str()),
        ];
        p.tape = !path_eq(self.tape.as_str(), f.tape.as_str());
        Some(p)
    }

    /// 상태 불러오기 앞 검사 (기계를 바꾸지 않음, 2026-12-20): 파일 머리 `f` 를 읽을 수 있는가.
    /// `can_set` = 파일의 VDP 종류로 바꿀 수 있음(`msx::can_set_vdp_v9968`). `Some(true)` = VDP 종류를 바꾼 뒤 읽어야 함, `Some(false)` = 바꿀 것 없이 읽음, `None` = 거절.
    /// 거절될 파일이 실행 중인 VDP 를 초기화하지 않도록, VDP 를 바꾸기 **전에** 이것으로 기종·매체까지 검사한다.
    pub fn load_plan(&self, f: &Media, can_set: bool) -> Option<bool> {
        let mut want = *self;
        let change = f.ver > 1 && f.v9968 != self.v9968;
        if change {
            if !can_set {
                return None;
            }
            want.v9968 = f.v9968;
        }
        want.same(f).then_some(change)
    }

    /// 지금 기계(`self`)와 파일 머리(`f`)가 같은 기종·매체인가 (경로는 [`path_eq`]). 판 1 파일은 그 판에 있던 칸만 본다.
    pub fn same(&self, f: &Media) -> bool {
        let eq = |a: &Text, b: &Text| path_eq(a.as_str(), b.as_str());
        let common = self
            .machine
            .as_str()
            .eq_ignore_ascii_case(f.machine.as_str())
            && eq(&self.disk_a, &f.disk_a)
            && eq(&self.disk_b, &f.disk_b)
            && eq(&self.hard, &f.hard)
            && self.v9968 == f.v9968
            && self.fmtown == f.fmtown;
        if f.ver <= 1 {
            // 판 1: 슬롯 A 롬·매퍼, 슬롯 A 특수(kind), Gfx9000(158)
            return common
                && eq(&self.cart[0], &f.cart[0])
                && self.cart_mapper[0] == f.cart_mapper[0]
                && self.old_special_a == f.old_special_a
                && self.gfx9000 == (f.special[1] == 158);
        }
        common
            && (0..CART_N).all(|s| {
                eq(&self.cart[s], &f.cart[s])
                    && self.cart_mapper[s] == f.cart_mapper[s]
                    && self.special[s] == f.special[s]
            })
            && eq(&self.tape, &f.tape)
            && self.makoto == f.makoto
            && self.dual_psg == f.dual_psg
            && self.gfx9000 == f.gfx9000
            && self.slot_expand == f.slot_expand
    }

    /// 9.0.23 `.sta` 머리(`c` = [`Media::from_c_fehd`])와 같은 매체인가 — 카트리지·디스크·테이프는 부르기 전에 [`Media::reinsert_plan`] 대로 다시 꽂고,
    /// 그래도 다르면(하드 디스크 포함) 가져오지 않는다.
    /// 기종은 폴더 이름(마지막 마디)으로 비교하고, 지금 기종 이름이 비었으면 보지 않는다. 9.0.23 매퍼 번호는 이 판과 체계가 달라 보지 않는다.
    /// Makoto(176)·Dual PSG(175) 는 이 판이 시작 때 슬롯 없이 켜므로, 그 칸이 비었고 칩이 켜져 있으면 같다고 본다.
    pub fn same_c(&self, c: &Media) -> bool {
        fn base(s: &str) -> &str {
            s.rsplit(['/', '\\']).next().unwrap_or("")
        }
        let cur = self.machine.as_str();
        if !cur.is_empty() && !base(c.machine.as_str()).eq_ignore_ascii_case(base(cur)) {
            return false;
        }
        let slots = (0..CART_N).all(|s| {
            let (a, b) = (self.special[s], c.special[s]);
            if a != b {
                let slotless = a == 0
                    && self.cart[s].as_str().is_empty()
                    && self.cart_mapper[s] == 255
                    && ((b == 176 && self.makoto) || (b == 175 && self.dual_psg));
                return slotless;
            }
            a != 0 || path_eq(self.cart[s].as_str(), c.cart[s].as_str())
        });
        let eq = |a: &Text, b: &Text| path_eq(a.as_str(), b.as_str());
        slots
            && eq(&self.disk_a, &c.disk_a)
            && eq(&self.disk_b, &c.disk_b)
            && eq(&self.tape, &c.tape)
            && eq(&self.hard, &c.hard)
    }
}

