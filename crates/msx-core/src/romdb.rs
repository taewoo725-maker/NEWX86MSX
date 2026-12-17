// made in Kim.T.W. 수정일 : 2026-12-06
//! ROM DB — 롬 파일의 SHA-1 로 이름이 달라도 카트리지 종류(매퍼)를 판별 (9.0.23 `kernel/romdb.c`·`sha1.c` + `kernel/fe.c` `cart_insert_file` 의 DB 판정 순서).
//!
//! 데이터는 외부 파일에서 읽는다 (릴리스 img 의 `Databases\` 폴더):
//! - `msxromdb.xml` (게임 롬 DB) — `<dump>` 안의 `<type>`·`<start>`
//! - `msxsysromdb.xml` (기종 롬 DB) — 디스크 롬(`MB8877A`·`WD2793`)이면 디스크 인터페이스로
//! - `x86msx_romdb.bin` (이진 합본 DB, "X86ROMDB" 22바이트 항목 / "X86ROMD2" 24바이트 항목, 해시 순 정렬)
//! - `x86msx_user_roms.txt` (사용자가 고른 종류 기억: SHA-1, 탭, 매퍼 이름, 탭, 파일 이름)
//!
//! 이 모듈은 순수 계산이다 (파일 읽기는 셸 몫). 판정 순서는 C 와 같다: 합본 DB 먼저 → 게임 롬 DB(XML) → (XML 에 없으면) 옛 표로 합본 DB 한 번 더 →
//! 서명으로 알아낸 큰 롬 종류(ASCII16-X·Yamanooto·NEO)가 DB 를 이김 → 사용자 DB 가 마지막으로 덮음.

use crate::cart::Mapper;

/// 소문자 16진 40자 (9.0.23 `sha1_hex`)
pub type Hex = [u8; 40];

fn rol(v: u32, n: u32) -> u32 {
    v.rotate_left(n)
}

fn block(h: &mut [u32; 5], p: &[u8]) {
    let mut w = [0u32; 80];
    for i in 0..16 {
        w[i] = u32::from_be_bytes([p[4 * i], p[4 * i + 1], p[4 * i + 2], p[4 * i + 3]]);
    }
    for i in 16..80 {
        w[i] = rol(w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16], 1);
    }
    let [mut a, mut b, mut c, mut d, mut e] = *h;
    for (i, wi) in w.iter().enumerate() {
        let (f, k) = match i {
            0..=19 => ((b & c) | (!b & d), 0x5A82_7999u32),
            20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
            40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
            _ => (b ^ c ^ d, 0xCA62_C1D6),
        };
        let t = rol(a, 5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
        e = d;
        d = c;
        c = rol(b, 30);
        b = a;
        a = t;
    }
    h[0] = h[0].wrapping_add(a);
    h[1] = h[1].wrapping_add(b);
    h[2] = h[2].wrapping_add(c);
    h[3] = h[3].wrapping_add(d);
    h[4] = h[4].wrapping_add(e);
}

/// 데이터의 SHA-1 (소문자 16진 40자)
pub fn sha1_hex(data: &[u8]) -> Hex {
    let mut h = [0x6745_2301u32, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let mut i = 0;
    while i + 64 <= data.len() {
        block(&mut h, &data[i..i + 64]);
        i += 64;
    }
    let mut tail = [0u8; 128];
    let r = data.len() - i;
    tail[..r].copy_from_slice(&data[i..]);
    tail[r] = 0x80;
    let n = if r + 1 + 8 <= 64 { 64 } else { 128 };
    let bits = (data.len() as u64).wrapping_mul(8);
    for k in 0..8 {
        tail[n - 1 - k] = (bits >> (8 * k)) as u8;
    }
    block(&mut h, &tail[..64]);
    if n == 128 {
        block(&mut h, &tail[64..]);
    }
    const HX: &[u8; 16] = b"0123456789abcdef";
    let mut out = [0u8; 40];
    for k in 0..20 {
        let b = (h[k / 4] >> (24 - 8 * (k % 4))) as u8;
        out[2 * k] = HX[usize::from(b >> 4)];
        out[2 * k + 1] = HX[usize::from(b & 15)];
    }
    out
}

/// XML DB 에서 찾은 항목 (9.0.23 `RomDbInfo`)
#[derive(Clone, Copy, Debug)]
pub struct Info {
    ty: [u8; 32],
    ty_len: usize,
    /// `<start>` 주소 (없으면 -1)
    pub start: i32,
    fix: [u8; 16],
    fix_len: usize,
}

impl Info {
    /// 우리가 고쳐 적은 `<x86msxtype>` 글자 (없으면 "") — 있으면 합본 이진 DB·`<type>` 보다 앞선다
    pub fn fix(&self) -> &str {
        core::str::from_utf8(&self.fix[..self.fix_len]).unwrap_or("")
    }
    /// `<type>` 글자 (없으면 "")
    pub fn ty(&self) -> &str {
        core::str::from_utf8(&self.ty[..self.ty_len]).unwrap_or("")
    }
}

fn at(db: &[u8], i: usize, s: &[u8]) -> bool {
    i + s.len() <= db.len() && &db[i..i + s.len()] == s
}

/// `[a, b)` 안에서 `open` 뒤 글자(다음 `<` 전까지)를 `out` 에 (최대 `out.len()-1` 글자). 찾으면 길이
fn field(db: &[u8], a: usize, b: usize, open: &[u8], out: &mut [u8]) -> Option<usize> {
    let n = open.len();
    let mut k = a;
    while k + n < b {
        if &db[k..k + n] == open {
            let mut m = 0;
            let mut j = k + n;
            while j < b && db[j] != b'<' && m < out.len() - 1 {
                out[m] = db[j];
                m += 1;
                j += 1;
            }
            return Some(m);
        }
        k += 1;
    }
    None
}

/// 9.0.23 `romdb_find`: SHA-1 을 담은 `<dump>` 항목을 찾아 그 안의 `<type>`·`<start>` 를 읽는다. 항목이 없으면 `None`
/// (찾았어도 `<type>` 이 없으면 `ty()` 가 "" — 부르는 쪽이 검사)
pub fn find(db: &[u8], hex: &Hex) -> Option<Info> {
    let len = db.len();
    let mut out = Info { ty: [0; 32], ty_len: 0, start: -1, fix: [0; 16], fix_len: 0 };
    if len == 0 {
        return None;
    }
    let mut i = 1usize;
    while i + 40 <= len {
        if db[i] != hex[0] || db[i - 1] != b'>' || db[i..i + 40] != hex[..] {
            i += 1;
            continue;
        }
        let mut a = i;
        let mut b = i;
        while a > 0 && !at(db, a, b"<dump>") && i - a < 4096 {
            a -= 1;
        }
        while b < len && !at(db, b, b"</dump>") && b - i < 4096 {
            b += 1;
        }
        if !at(db, a, b"<dump>") || !at(db, b, b"</dump>") {
            return None;
        }
        if let Some(m) = field(db, a, b, b"<type>", &mut out.ty) {
            out.ty_len = m;
        }
        if let Some(m) = field(db, a, b, b"<x86msxtype>", &mut out.fix) {
            out.fix_len = m;
        }
        let mut st = [0u8; 16];
        if let Some(m) = field(db, a, b, b"<start>", &mut st) {
            let s = &st[..m];
            let digits = if s.len() >= 2 && s[0] == b'0' && (s[1] == b'x' || s[1] == b'X') { &s[2..] } else { s };
            let mut v: i32 = 0;
            for &c in digits {
                let d = match c {
                    b'0'..=b'9' => c - b'0',
                    b'a'..=b'f' => c - b'a' + 10,
                    b'A'..=b'F' => c - b'A' + 10,
                    _ => break,
                };
                v = v.wrapping_mul(16).wrapping_add(i32::from(d));
            }
            out.start = v;
        }
        return Some(out);
    }
    None
}

fn hexv(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        b'A'..=b'F' => c - b'A' + 10,
        _ => 0,
    }
}

/// 9.0.23 `romdb_bin_find`: 이진 DB 이분 찾기. 찾으면 `(종류, 시작 페이지)` — 종류 1 일반 2 Konami 3 Konami SCC 4 ASCII8 5 ASCII16 6 ASCII8+SRAM 7 ASCII16+SRAM …
pub fn bin_find(db: &[u8], hex: &Hex) -> Option<(u8, u8)> {
    if db.len() < 12 {
        return None;
    }
    let esz: usize = if &db[..8] == b"X86ROMDB" {
        22
    } else if &db[..8] == b"X86ROMD2" {
        24
    } else {
        return None;
    };
    let n = u32::from_le_bytes([db[8], db[9], db[10], db[11]]) as usize;
    if 12 + (n as u64) * (esz as u64) > db.len() as u64 {
        return None;
    }
    let mut key = [0u8; 20];
    for (i, k) in key.iter_mut().enumerate() {
        *k = (hexv(hex[2 * i]) << 4) | hexv(hex[2 * i + 1]);
    }
    let (mut lo, mut hi) = (0usize, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let e = &db[12 + mid * esz..12 + (mid + 1) * esz];
        match e[..20].cmp(&key[..]) {
            core::cmp::Ordering::Equal => return Some((e[20], e[21])),
            core::cmp::Ordering::Less => lo = mid + 1,
            core::cmp::Ordering::Greater => hi = mid,
        }
    }
    None
}

/// 9.0.23 `bin_mapper` (판 2, 종류 1~23): 합본 DB 종류 번호 → 매퍼
pub fn bin_mapper(bt: u8) -> Mapper {
    use Mapper::*;
    const BM: [Mapper; 24] = [
        Plain, Plain, Konami, KonamiScc, Ascii8, Ascii16, Ascii8Sram, Ascii16Sram, RType, HarryFox, Zemina80, Zemina90, Zemina126, CrossBlaim, LodeRunner,
        Quran, Yamanooto, Dos2, GameMaster2, MatraInk, Nettou, Ascii16X, Neo8, Neo16,
    ];
    BM[if (1..=23).contains(&bt) { usize::from(bt) } else { 0 }]
}

/// 옛 표 (`fe.c` 의 `bm[17]`, 종류 1~16 — 합본 판 2 가 아니라 openMSX 이진 DB 판 1 용)
fn bin_mapper_old(bt: u8) -> Mapper {
    use Mapper::*;
    const BM: [Mapper; 17] = [
        Plain, Plain, Konami, KonamiScc, Ascii8, Ascii16, Ascii8Sram, Ascii16Sram, RType, HarryFox, Zemina80, Zemina90, Zemina126, CrossBlaim, LodeRunner, Quran,
        Yamanooto,
    ];
    BM[usize::from(bt)]
}

/// 9.0.23 `db_num`: 종류 이름 뒤 숫자 (SRAM KB)
fn db_num(s: &str) -> i32 {
    let mut v = 0i32;
    for c in s.bytes() {
        if !c.is_ascii_digit() {
            break;
        }
        v = v.wrapping_mul(10).wrapping_add(i32::from(c - b'0'));
    }
    v
}

/// 게임 롬 DB 의 `<type>` 글자 → (매퍼, ASCII8 SRAM KB, `Normal` 이면 시작 주소 사용). 모르는 글자는 `None` (C 는 매퍼를 그대로 둠)
fn xml_mapper(t: &str) -> Option<(Mapper, i32, bool)> {
    use Mapper::*;
    let sw = |p: &str| t.starts_with(p);
    Some(if t == "YAMANOOTO" || t == "Yamanooto" {
        (Yamanooto, 0, false)
    } else if t == "KonamiSCC" {
        (KonamiScc, 0, false)
    } else if t == "Konami" || t == "GenericKonami" {
        (Konami, 0, false)
    } else if t == "MSXWrite" {
        (MsxWrite, 0, false)
    } else if t == "AlAlamiah30" {
        (Multi30, 0, false)
    } else if t == "Zemina25in1" {
        (Multi25, 0, false)
    } else if t == "Mirrored" {
        (Mirrored, 0, false)
    } else if t == "Generic8K" {
        (Generic8, 0, false)
    } else if t == "Generic16K" {
        (Generic16, 0, false)
    } else if sw("ASCII8SRAM") {
        (Ascii8Sram, db_num(&t[10..]), false)
    } else if sw("ASCII16SRAM") {
        (Ascii16Sram, 0, false)
    } else if sw("ASCII8") {
        (Ascii8, 0, false)
    } else if sw("KoeiSRAM") {
        (Ascii8Sram, db_num(&t[8..]), false)
    } else if sw("ASCII16") {
        (Ascii16, 0, false)
    } else if t == "Normal" {
        (Plain, 0, true)
    } else if t == "MSXDOS2" {
        (Dos2, 0, false)
    } else if t == "R-Type" || t == "RType" {
        (RType, 0, false)
    } else if t == "HarryFox" {
        (HarryFox, 0, false)
    } else if t == "GameMaster2" {
        (GameMaster2, 0, false)
    } else if t == "Zemina80in1" {
        (Zemina80, 0, false)
    } else if t == "Zemina90in1" {
        (Zemina90, 0, false)
    } else if t == "Zemina126in1" {
        (Zemina126, 0, false)
    } else if t == "CrossBlaim" {
        (CrossBlaim, 0, false)
    } else if t == "SuperLodeRunner" {
        (LodeRunner, 0, false)
    } else if t == "NettouYakyuu" {
        (Nettou, 0, false)
    } else if t == "MatraInk" {
        (MatraInk, 0, false)
    } else if t == "SuperPierrot" {
        (Ascii16, 0, false)
    } else if t == "HolyQuran" {
        (Quran, 0, false)
    } else {
        return None;
    })
}

/// 9.0.23 `name_mapper`: 1~16 MiB 롬은 파일 경로에 "yamanooto"(대소문자 무시)가 있으면 Yamanooto
pub fn name_mapper(path: &str, size: usize, mt: Mapper) -> Mapper {
    if !((1 << 20)..=(16 << 20)).contains(&size) || matches!(mt, Mapper::Yamanooto | Mapper::Ascii16X | Mapper::Neo8 | Mapper::Neo16) {
        return mt;
    }
    let p = path.as_bytes();
    let w = b"yamanooto";
    if p.len() >= w.len() && p.windows(w.len()).any(|x| x.iter().zip(w).all(|(a, b)| (a | 0x20) == *b)) {
        return Mapper::Yamanooto;
    }
    mt
}

/// 읽어 둔 DB 파일 내용 (없으면 빈 조각)
#[derive(Clone, Copy, Default)]
pub struct Dbs<'a> {
    /// `msxromdb.xml`
    pub xml: &'a [u8],
    /// `msxsysromdb.xml`
    pub sys: &'a [u8],
    /// `x86msx_romdb.bin`
    pub bin: &'a [u8],
}

impl Dbs<'_> {
    /// DB 가 하나도 없나 (없으면 판정을 건너뜀 — 서명 추정만)
    pub fn is_empty(&self) -> bool {
        self.xml.is_empty() && self.sys.is_empty() && self.bin.is_empty()
    }
}

/// DB 판정 결과
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pick {
    /// 꽂을 매퍼
    pub mapper: Mapper,
    /// `Normal` 일반 롬의 시작 주소 (-1 = 정하지 않음 — 9.0.23 `db_start`)
    pub start: i32,
    /// ASCII8+SRAM 의 SRAM KB (0 = 정하지 않음 — 9.0.23 `db_sram`)
    pub sram_kb: i32,
    /// DB 에 있는 롬인가 (9.0.23 `db_known` — 아니면 종류를 묻는 메뉴가 뜸)
    pub known: bool,
    /// 기종 롬 DB 에서 디스크 롬(MB8877A → 64, WD2793 → 65)이면 디스크 인터페이스 종류
    pub disk_if: Option<u8>,
}

/// 9.0.23 `cart_insert_file` 의 DB 판정을 해시로 (`guess` = 서명·크기·이름으로 알아낸 매퍼, `user_type` = 사용자가 종류를 직접 지정)
pub fn pick_hash(dbs: &Dbs<'_>, hex: &Hex, guess: Mapper, user_type: bool) -> Pick {
    let mut p = Pick { mapper: guess, start: -1, sram_kb: 0, known: false, disk_if: None };
    if dbs.is_empty() {
        return p;
    }
    if let Some(si) = find(dbs.sys, hex) {
        match si.ty() {
            "MB8877A" => p.disk_if = Some(64),
            "WD2793" => p.disk_if = Some(65),
            _ => {}
        }
    }
    if !user_type {
        let mut bin_hit = false;
        if !dbs.bin.is_empty()
            && let Some((bt, bp)) = bin_find(dbs.bin, hex)
            && (1..=23).contains(&bt)
        {
            p.mapper = bin_mapper(bt);
            if bt == 1 && bp <= 3 {
                p.start = i32::from(bp) * 0x4000;
            }
            if bt == 6 {
                p.sram_kb = i32::from(bp);
            }
            bin_hit = true;
            p.known = true;
        }
        if !bin_hit {
            match find(dbs.xml, hex).filter(|r| !r.ty().is_empty()) {
                Some(ri) => {
                    p.known = true;
                    if let Some((m, kb, normal)) = xml_mapper(ri.ty()) {
                        p.mapper = m;
                        if kb != 0 {
                            p.sram_kb = kb;
                        }
                        if normal {
                            p.start = ri.start;
                        }
                    }
                }
                None => {
                    if let Some((bt, bp)) = bin_find(dbs.bin, hex) {
                        p.known = true;
                        if (1..=16).contains(&bt) {
                            p.mapper = bin_mapper_old(bt);
                            if bt == 1 && bp <= 3 {
                                p.start = i32::from(bp) * 0x4000;
                            }
                            if bt == 6 {
                                p.sram_kb = i32::from(bp);
                            }
                        }
                    }
                }
            }
        }
        // 서명으로 알아낸 큰 롬 종류는 DB 가 덮어쓰지 못한다
        if matches!(guess, Mapper::Ascii16X | Mapper::Yamanooto | Mapper::Neo8 | Mapper::Neo16) {
            p.mapper = guess;
        }
        // 우리가 시험해 고친 종류 (9.0.23 에 없음, 2026-12-06) — 가장 앞선다. `종류@8000` 은 일반 롬의 시작 주소(16진)까지
        if let Some(r) = find(dbs.xml, hex) {
            let (ty, at) = r.fix().split_once('@').map_or((r.fix(), None), |(t, a)| (t, i32::from_str_radix(a, 16).ok()));
            if let Some((m, ..)) = xml_mapper(ty) {
                p.mapper = m;
                p.start = at.unwrap_or(-1);
                p.known = true;
            }
        }
    }
    p
}

/// 롬 데이터로 DB 판정 (`path` = 롬 파일 경로 — "yamanooto" 이름 규칙에 씀). `user_type` 이면 DB 는 디스크 롬 검사만
pub fn pick(dbs: &Dbs<'_>, path: &str, data: &[u8], sig_guess: Mapper, user_type: bool) -> Pick {
    let guess = name_mapper(path, data.len(), sig_guess);
    pick_hash(dbs, &sha1_hex(data), guess, user_type)
}

/// 9.0.23 `usrdb_find`: 사용자 DB(`x86msx_user_roms.txt`)에서 해시의 매퍼. 없거나 이름을 모르면 `None`
pub fn usr_find(usr: &[u8], hex: &Hex) -> Option<Mapper> {
    let mut l = 0usize;
    while l < usr.len() && usr[l] != 0 {
        let mut e = l;
        while e < usr.len() && usr[e] != b'\n' && usr[e] != 0 {
            e += 1;
        }
        if e - l > 41 && usr[l..l + 40] == hex[..] && usr[l + 40] == b'\t' {
            let mut k = 0;
            while l + 41 + k < e && usr[l + 41 + k] != b'\t' && usr[l + 41 + k] != b'\r' && k < 23 {
                k += 1;
            }
            let nm = &usr[l + 41..l + 41 + k];
            return (0..52u32).filter_map(Mapper::from_number).find(|m| m.name().as_bytes() == nm);
        }
        l = if e < usr.len() && usr[e] == b'\n' { e + 1 } else { e };
    }
    None
}

/// 사용자 DB 에 더할 한 줄 (`SHA-1 탭 매퍼 이름 탭 파일 이름 CR LF`, 이름 안의 탭·줄바꿈은 공백, 이름은 95자까지). 돌려주는 값 = 쓴 길이
pub fn usr_line(hex: &Hex, m: Mapper, name: &str, out: &mut [u8]) -> usize {
    let mut n = 0;
    let mut put = |b: u8, n: &mut usize| {
        if *n < out.len() {
            out[*n] = b;
            *n += 1;
        }
    };
    for &b in hex {
        put(b, &mut n);
    }
    put(b'\t', &mut n);
    for b in m.name().bytes() {
        put(b, &mut n);
    }
    put(b'\t', &mut n);
    for b in name.bytes().take(95) {
        put(if matches!(b, b'\t' | b'\r' | b'\n') { b' ' } else { b }, &mut n);
    }
    put(b'\r', &mut n);
    put(b'\n', &mut n);
    n
}

/// 9.0.23 `noexp_sha`(fe.c:2641) — 슬롯 확장기 안에 꽂으면 못 도는 것으로 확인된 롬 (메탈기어2 원본 덤프 대부분)
const NOEXP_SHA: [&[u8; 40]; 35] = [
    b"08166c71ff85c958d2d1249f4b9ba755b313e206",
    b"28b140ac48838aa720ae1c8b5d67138321f699c3",
    b"3033225b0895bf552b2160eb4dd826056a4fd5ec",
    b"337fb6f52c117106db02440a95b7d698ebd3da35",
    b"360fe420d71dabfacbf8855ae92ea6b6e4c0d2ae",
    b"4b78514753008cabda2ff3d3cb537b2429efd7d2",
    b"4c98fef02840e7c39051fc21ee0dbffc9e27f98d",
    b"53e1fb8ee77757cd20bf4c7aa4a5c6c786c664d6",
    b"54c9da6ef45c3086c92414dfb95bf82832820857",
    b"5bb1be67984903649f2e8ec5bb3e559945a36f43",
    b"644ee67d4e32060354f4f858cc6da7749f2adf1c",
    b"732f7f3d60865449d52ea24d8cdbf6a6a1d8b65a",
    b"7681b0dde4d2c40512e33afe9abc72b7ef591294",
    b"78560a5c2e6de02896a56c5662b1aaccaf9d386f",
    b"78c16176b9836880a984e0d86bb22714a917aede",
    b"7be2f14fd0df5718cdb69b972c5f7c1f284b03e6",
    b"89b1f403fac335344a54f23be5b30815449f3173",
    b"8a33f75e1a11e11d5935f78fb2552aec11f29672",
    b"8cc81bb1e5d9477e08b2a4728eb997c5890f405d",
    b"983eb5deeb61af5ce82ad598692192b8ae8a2a08",
    b"9eab209920e78e05746e5a3e74fe452f289c2cfe",
    b"a38dff1197ce0b8850d907a961e82bbdbe0c5b9f",
    b"a5245bf246e42a17dc5825a2337c45293fad29e4",
    b"a7b196f7e934faa76602c8c00bd2f6e6d2d70787",
    b"ac71117eb20ec8a84035acbbd380df8235a5c665",
    b"b0ac664a2d5619097c0ab95989b886823f5eeb3f",
    b"b65cd6d9b26ec10e57e6a0117e21074dd3bb4f05",
    b"c0455b9c0a7306f46d8a28bca5c32f1ae27f72a2",
    b"c18adae0ca1243e13a15d381a431cc0dfc68223b",
    b"d3be700ef457614514084d97e13b71368776db4d",
    b"d5a2b277bbe6c419ead5daa2ed6e560cbbbc0e5c",
    b"d8cd8c87d720cf0bf52a7f432999979de5438bd5",
    b"e9e778c3d103cc8c32093cd6880fa8d7238bbd9e",
    b"ea0824ea0692d2cdff816a2b3c3eb9a587a5f536",
    b"f9bc911ad3d1bc042fc18e74b1987a5d8464fb3e",
];

/// 9.0.23 `noexp_rom`(fe.c:2678): 크기가 512 KiB 나 1 MiB 이고 SHA-1 이 [`NOEXP_SHA`] 에 있으면 확장 슬롯에서 안 도는 롬
pub fn noexp_rom(data: &[u8]) -> bool {
    if data.len() != 512 << 10 && data.len() != 1 << 20 {
        return false;
    }
    let hx = sha1_hex(data);
    NOEXP_SHA.iter().any(|s| **s == hx)
}

