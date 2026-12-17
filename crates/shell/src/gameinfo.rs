// made in Kim.T.W. 수정일 : 2026-12-17
//! 파일 고르기 창의 정보 칸이 쓰는 자료: PC 의 msxsort 가 만든 `Databases\x86msx_gamedb.tsv` 를 읽는다.
//! 꼴(기획서 3절): 첫 줄 `x86msx_gamedb<TAB>판`, 그 뒤 파일 하나에 한 줄, 탭으로 19칸(msxsort 의 20번째 "넣은것" 칸은 읽지 않음) —
//! sha1 · 크기 · 경로(`Storage Device` 아래) · 매체 · 제목 · 세대 · 음원 · 매퍼 · 연도 · 회사 · 국가 · 분류 · 꼬리표 ·
//! 되는기종 · 묶음 · 디스크번호 · 원래게임sha1 · 스크린샷 · 고친날짜. 모르는 값은 `-`.
//! msxsort V1.18.0 부터 21번째 칸 = 스크린샷 파일 이름(`게임 제목.png`, [`shot_path`]). 없는 DB 도 읽는다.
//! 새 DB 가 없거나 빈 칸이 있으면 지금 있는 DB([`XML_FILES`])를 SHA-1 로 찾아 채운다 (마스터님 2026-12-13).
//! 값을 새 DB 로 옮겨 담지는 않는다 — 볼 때마다 곁에서 찾는다.

use crate::toolwin::Txt;

pub const DB_PATH: &str = "Databases/x86msx_gamedb.tsv";
/// 새 DB 를 읽어 두는 자리 (한 줄 200 바이트면 80 000 줄 남짓. 2026-12-14 의 DB 는 16 364 줄·3.3 MB)
pub const DB_CAP: usize = 16 << 20;
/// 지금 있는 DB. 앞의 것이 먼저 (한 자리에 이어 붙여 읽고 앞에서부터 찾는다)
pub const XML_FILES: [&str; 5] = [
    "Databases/msxromdb.xml",
    "Databases/msxcaswavdb.xml",
    "Databases/colecodb.xml",
    "Databases/segadb.xml",
    "Databases/svidb.xml",
];
/// 위 파일을 모두 읽어 두는 자리 (지금 합쳐 3.4 MB)
pub const XML_CAP: usize = 6 << 20;
/// 스크린샷 폴더 (`Storage Device` 바로 아래, msxsort V1.29.0 부터). 파일 이름은 [`shot_path`]
pub const SHOT_DIR: &str = "Storage Device/GameShots/";
/// 그림 파일 크기 한도
pub const SHOT_FILE_MAX: usize = 512 * 1024;
/// 그림 크기 한도 (openMSX 는 320×240, 두 배 캡처는 640×480)
pub const SHOT_W: u32 = 640;
pub const SHOT_H: u32 = 480;
const COLS: usize = 19;

/// 정보 칸에 보일 한 게임
#[derive(Clone, Copy, Default)]
pub struct Info {
    pub title: Txt<160>,
    /// 지금 DB(XML)의 원래 제목 — `title` 과 다를 때만
    pub orig: Txt<160>,
    pub generation: Txt<24>,
    pub sound: Txt<48>,
    pub mapper: Txt<24>,
    pub year: Txt<8>,
    pub company: Txt<40>,
    pub country: Txt<24>,
    pub tag: Txt<24>,
    /// turboR·MSX2+·MSX2·MSX1 차례로 `O`(됨)·`X`(안 됨)·`?`(모름)
    pub compat: [u8; 4],
    /// 소문자 16진 40글자 (모르면 빈 글) — 스크린샷 이름과 지금 DB 를 찾는 열쇠
    pub sha: Txt<40>,
    /// 지금 DB 에서 원래 제목을 찾을 열쇠 (해킹·개량판은 원래 게임의 SHA)
    pub ref_sha: Txt<40>,
    /// DB 21번째 칸의 그림 파일 이름. 비면 `<SHA1>.png`. 제목 100글자(한글 3바이트)+`_2.png` 가 들어가야 한다
    pub shot: Txt<320>,
}

/// 그림 파일 경로의 가장 긴 꼴이 들어가는 자리
pub type ShotPath = Txt<384>;

/// 스크린샷 파일 경로: DB 에 이름이 있으면 그것, 없으면 `<SHA1>.png`
pub fn shot_path(name: &str, sha: &str) -> ShotPath {
    let mut p = ShotPath::from(SHOT_DIR);
    if name.is_empty() {
        p.push(sha).push(".png");
    } else {
        p.push(name);
    }
    p
}

/// `n` 번째로 찾아볼 그림 파일: 0 = 게임 옆의 같은 이름 `.png`, 1 = [`SHOT_DIR`] 의 같은 이름, 2 = [`shot_path`]
/// (DB 의 이름이나 SHA-1). 더 없으면 `None`
pub fn shot_try(n: u8, game: &str, db_name: &str, sha: &str) -> Option<ShotPath> {
    let file = game.rfind('/').map_or(0, |i| i + 1);
    // 확장자를 뺀 것 (이름이 점으로 시작하면 그대로)
    let end = game[file..].rfind('.').filter(|&i| i > 0).map_or(game.len(), |i| file + i);
    let mut p = ShotPath::new();
    match n {
        0 => _ = p.push(&game[..end]).push(".png"),
        1 => _ = p.push(SHOT_DIR).push(&game[file..end]).push(".png"),
        2 if !db_name.is_empty() || !sha.is_empty() => p = shot_path(db_name, sha),
        _ => return None,
    }
    Some(p)
}

fn text<const N: usize>(s: &str) -> Txt<N> {
    let mut t = Txt::new();
    if s != "-" {
        t.push(s);
    }
    t
}

/// `_` 를 빈칸으로 (msxsort 는 파일 이름의 빈칸을 `_` 로 씀)
fn spaced<const N: usize>(s: &str) -> Txt<N> {
    let mut t: Txt<N> = Txt::new();
    for (i, part) in s.split('_').filter(|p| !p.is_empty()).enumerate() {
        if i > 0 {
            t.push(" ");
        }
        t.push(part);
    }
    t
}

fn gen_name(g: &str) -> Txt<24> {
    let mut t: Txt<24> = Txt::new();
    if g == "-" || g.is_empty() {
        return t;
    }
    for (i, p) in g.split('+').enumerate() {
        if i > 0 {
            t.push(" + ");
        }
        t.push(match p {
            "msx1" => "MSX1",
            "msx2" => "MSX2",
            "msx2p" => "MSX2+",
            "TR" | "tr" => "turbo R",
            "V90" => "V9990",
            "V68" => "V9968",
            other => other,
        });
    }
    t
}

pub fn mapper_name(code: &str) -> &str {
    match code {
        "-" => "",
        "P" => "Plain",
        "KON" => "Konami",
        "KSCC" => "Konami SCC",
        "A8" => "ASCII8",
        "A16" => "ASCII16",
        "A8S" => "ASCII8 SRAM",
        "A16S" => "ASCII16 SRAM",
        "RT" => "R-Type",
        "DOS2" => "MSX-DOS2",
        "A16X" => "ASCII16-X",
        "N8" => "NEO-8",
        "N16" => "NEO-16",
        "GM2" => "Game Master 2",
        other => other,
    }
}

/// 회사 세 글자 → 이름 (msxsort `mappers.rs` 의 표 가운데 자주 나오는 것. 없으면 글자 그대로)
pub fn company_name(code: &str) -> &str {
    const T: &[(&str, &str)] = &[
        ("KON", "Konami"), ("ASC", "Ascii"), ("IRE", "Irem"), ("ACC", "Access Software"), ("USG", "US Gold"), ("FAL", "Falcom"),
        ("DIN", "Dinamic"), ("ALA", "al Alamiah"), ("ZEM", "Zemina"), ("CMP", "Compile"), ("KDL", "KdL"), ("XL2", "XL2S Entertainment"),
        ("NKO", "N.Komabune"), ("PNY", "Pony Canyon"), ("EUR", "Eurosoft"), ("TOP", "Topo Soft"), ("MAS", "Mastertronic"), ("SNY", "Sony"),
        ("HUD", "Hudson"), ("HAL", "Hal"), ("NMC", "Namcot"), ("KAR", "Karoshi Corp."), ("AAC", "Aackosoft"), ("CAS", "Casio"),
        ("OPE", "Opera Soft"), ("ZIG", "Zigurat"), ("TAI", "Taito"), ("JAL", "Jaleco"), ("GRM", "Gremlin"), ("ACT", "Activision"),
        ("TEM", "Toshiba Emi"), ("KOE", "Koei"), ("YMH", "Yamaha"), ("OCE", "Ocean"), ("TNE", "T&E Soft"), ("MCB", "Micro Cabin"),
        ("SEG", "Sega"), ("INF", "Infogrames"), ("VIC", "Victor"), ("PHI", "Philips"), ("ENX", "Enix"), ("BOT", "Bothtec"),
    ];
    if code == "-" {
        return "";
    }
    T.iter().find(|x| x.0 == code).map_or(code, |x| x.1)
}

fn country_name(code: &str) -> &str {
    let l = crate::lang::get();
    let k = |ko: &'static str, en: &'static str, ja: &'static str| match l {
        0 => ko,
        2 => ja,
        _ => en,
    };
    match code {
        "-" => "",
        "JP" => k("일본", "Japan", "日本"),
        "KR" => k("한국", "Korea", "韓国"),
        "US" => k("미국", "USA", "アメリカ"),
        "GB" => k("영국", "UK", "イギリス"),
        "ES" => k("스페인", "Spain", "スペイン"),
        "NL" => k("네덜란드", "Netherlands", "オランダ"),
        "BR" => k("브라질", "Brazil", "ブラジル"),
        "FR" => k("프랑스", "France", "フランス"),
        "IT" => k("이탈리아", "Italy", "イタリア"),
        "KW" => k("쿠웨이트", "Kuwait", "クウェート"),
        other => other,
    }
}

fn tag_name(code: &str) -> &str {
    let l = crate::lang::get();
    let k = |ko: &'static str, en: &'static str, ja: &'static str| match l {
        0 => ko,
        2 => ja,
        _ => en,
    };
    match code {
        "-" => "",
        "imp" => k("개량", "Improved", "改良"),
        "hack" => k("해킹", "Hack", "ハック"),
        "tr" => k("번역", "Translation", "翻訳"),
        "remake" => k("리메이크", "Remake", "リメイク"),
        "new" => k("신작", "New", "新作"),
        "inv" => k("무적", "Invincible", "無敵"),
        "port" => k("이식", "Port", "移植"),
        other => other,
    }
}

fn hex40(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

/// 머리줄을 뺀 줄들 (새 DB 가 아니면 없음)
fn lines(db: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut lines = db.split(|&c| c == b'\n');
    let head = lines.next().unwrap_or(b"");
    let ok = is_db(head);
    lines.filter(move |_| ok)
}

/// 한 줄을 (앞 19칸, 21번째 칸) 으로
fn row(l: &[u8]) -> Option<([&str; COLS], &str)> {
    let l = core::str::from_utf8(l.strip_suffix(b"\r").unwrap_or(l)).ok()?;
    let mut f = [""; COLS];
    let mut n = 0;
    let mut cols = l.split('\t');
    for (slot, v) in f.iter_mut().zip(cols.by_ref()) {
        *slot = v;
        n += 1;
    }
    // 20번째("넣은것")는 건너뛴다. 폴더를 벗어나는 이름은 쓰지 않는다
    let shot = cols.nth(1).filter(|s| *s != "-" && !s.contains(['/', '\\'])).unwrap_or("");
    (n == COLS && hex40(f[0])).then_some((f, shot))
}

/// 새 DB 인가 (첫 줄)
pub fn is_db(db: &[u8]) -> bool {
    db.strip_prefix("\u{feff}".as_bytes()).unwrap_or(db).starts_with(b"x86msx_gamedb")
}

fn from_row((f, shot): ([&str; COLS], &str)) -> Info {
    let mut compat = [b'?'; 4];
    for (d, s) in compat.iter_mut().zip(f[13].bytes()) {
        if matches!(s, b'O' | b'X') {
            *d = s;
        }
    }
    let mut sha: Txt<40> = Txt::new();
    for c in f[0].bytes() {
        let mut one = [0u8; 4];
        sha.push(char::from(c.to_ascii_lowercase()).encode_utf8(&mut one));
    }
    let ref_sha = if hex40(f[16]) { Txt::from(f[16]) } else { sha };
    Info {
        title: spaced(f[4]),
        orig: Txt::new(),
        generation: gen_name(f[5]),
        sound: text(f[6]),
        mapper: Txt::from(mapper_name(f[7])),
        year: text(f[8]),
        company: Txt::from(company_name(f[9])),
        country: Txt::from(country_name(f[10])),
        tag: Txt::from(tag_name(f[12])),
        compat,
        sha,
        ref_sha,
        shot: Txt::from(shot),
    }
}

fn same_path(a: &str, dir: &str, name: &str) -> bool {
    let slash = |c: u8| if c == b'\\' { b'/' } else { c.to_ascii_lowercase() };
    let a = a.bytes().map(slash);
    let sep = (!dir.is_empty()).then_some(b'/');
    a.eq(dir.bytes().chain(sep).chain(name.bytes()).map(slash))
}

/// 폴더 `dir` (`Storage Device/ROMS/msx2`) 의 파일 `name` 을 경로와 크기로 찾는다 — 파일을 읽지 않는다
pub fn by_path(db: &[u8], dir: &str, name: &str, size: u64) -> Option<Info> {
    const TOP: &str = "Storage Device";
    let rel = match dir.get(..TOP.len()) {
        Some(h) if h.eq_ignore_ascii_case(TOP) => dir[TOP.len()..].trim_start_matches('/'),
        _ => return None,
    };
    // 줄이 수만 개라, 크기 칸이 같은 줄만 나눠 본다
    let mut digits: Txt<24> = Txt::new();
    let _ = core::fmt::Write::write_fmt(&mut digits, format_args!("{size}"));
    lines(db)
        .filter(|l| l.split(|&c| c == b'\t').nth(1) == Some(digits.as_str().as_bytes()))
        .filter_map(row)
        .find(|(f, _)| same_path(f[2], rel, name))
        .map(from_row)
}

/// 내용의 SHA-1 로 찾는다
pub fn by_sha(db: &[u8], sha: &[u8]) -> Option<Info> {
    lines(db)
        .filter(|l| l.get(..sha.len()).is_some_and(|h| h.eq_ignore_ascii_case(sha)))
        .filter_map(row)
        .find(|(f, _)| f[0].len() == sha.len())
        .map(from_row)
}

/// msxsort 이름표 `[세대,음원,매퍼,연도,회사,국가(,꼬리표)]` 를 떼어 `(제목, 이름표 속, 꼬리 "_b")`
fn split_tags(name: &str) -> Option<(&str, &str, &str)> {
    let stem = name.rfind('.').map_or(name, |d| &name[..d]);
    let open = stem.rfind('[')?;
    let close = open + stem[open..].find(']')?;
    let inner = &stem[open + 1..close];
    let first = inner.split(',').next()?;
    let known = first == "-" || first.starts_with("msx") || first.starts_with("TR");
    let commas = inner.bytes().filter(|&c| c == b',').count();
    (open > 0 && known && (5..=6).contains(&commas)).then(|| (&stem[..open], inner, &stem[close + 1..]))
}

/// 목록에 보일 이름: 이름표가 있으면 제목만 (같은 이름의 둘째 판은 뒤에 `(b)`), 없으면 파일 이름 그대로
pub fn clean_name(name: &str) -> Txt<240> {
    match split_tags(name) {
        Some((title, _, rest)) => {
            let mut t: Txt<240> = spaced(title);
            let rest = rest.trim_start_matches('_');
            if !rest.is_empty() {
                t.push(" (").push(rest).push(")");
            }
            t
        }
        None => Txt::from(name),
    }
}

/// 새 DB 에 없는 파일: 파일 이름의 이름표에서
pub fn from_name(name: &str) -> Option<Info> {
    let (title, inner, _) = split_tags(name)?;
    let mut f = inner.split(',');
    let mut next = || f.next().unwrap_or("-");
    let (hw, sound, map, year, co, cc, tag) = (next(), next(), next(), next(), next(), next(), next());
    Some(Info {
        title: spaced(title),
        generation: gen_name(hw),
        sound: text(sound),
        mapper: Txt::from(mapper_name(map)),
        year: text(year),
        company: Txt::from(company_name(co)),
        country: Txt::from(country_name(cc)),
        tag: Txt::from(tag_name(tag)),
        compat: [b'?'; 4],
        ..Info::default()
    })
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    let first = *n.first()?;
    let mut i = 0;
    while i + n.len() <= h.len() {
        i += h[i..=h.len() - n.len()].iter().position(|&b| b == first)?;
        if &h[i..i + n.len()] == n {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// 지금 DB 의 글 한 조각: `&amp;` 따위를 풀고 탭·줄바꿈은 빈칸으로
fn unescape<const N: usize>(s: &str) -> Txt<N> {
    let mut out: Txt<N> = Txt::new();
    for (n, word) in s.split_whitespace().enumerate() {
        if n > 0 {
            out.push(" ");
        }
        let mut rest = word;
        while let Some(k) = rest.find('&') {
            out.push(&rest[..k]);
            rest = &rest[k..];
            let (ch, len) = [("&amp;", "&"), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&#34;", "\""), ("&#39;", "'")]
                .iter()
                .find(|e| rest.starts_with(e.0))
                .map_or(("&", 1), |e| (e.1, e.0.len()));
            out.push(ch);
            rest = &rest[len..];
        }
        out.push(rest);
    }
    out
}

/// `<name …>글</name>` 의 글
fn element<'a>(x: &'a [u8], name: &[u8]) -> Option<&'a str> {
    let t = find(x, name)?;
    let a = t + find(&x[t..], b">")? + 1;
    let b = a + find(&x[a..], b"<")?;
    core::str::from_utf8(&x[a..b]).ok().map(str::trim)
}

/// 지금 DB 의 한 게임
#[derive(Clone, Copy)]
pub struct Entry {
    pub title: Txt<160>,
    system: Txt<24>,
    company: Txt<40>,
    year: Txt<8>,
    country: Txt<8>,
    mapper: Txt<24>,
}

/// 지금 DB(XML)에서 그 SHA-1 을 가진 게임
pub fn xml_entry(xml: &[u8], sha: &[u8]) -> Option<Entry> {
    if sha.len() != 40 {
        return None;
    }
    let at = find(xml, sha)?;
    let soft = xml[..at].windows(9).rposition(|w| w == b"<software")?;
    let e = &xml[soft..at];
    let dump = e.windows(5).rposition(|w| w == b"<dump").unwrap_or(0);
    let text = |name: &[u8]| element(e, name).unwrap_or("");
    let title: Txt<160> = unescape(text(b"<title"));
    (!title.is_empty()).then(|| Entry {
        title,
        system: unescape(text(b"<system>")),
        company: unescape(text(b"<company>")),
        year: unescape(text(b"<year>")),
        country: unescape(text(b"<country>")),
        mapper: unescape(element(&e[dump..], b"<type>").unwrap_or("")),
    })
}

/// 지금 DB 의 매퍼 이름 → 보일 이름 (특별한 것이 없는 `Normal` 따위는 비움)
fn xml_mapper(s: &str) -> &str {
    match s {
        "Normal" | "Mirrored" => "",
        "KonamiSCC" => "Konami SCC",
        "ASCII8SRAM8" => "ASCII8 SRAM",
        "ASCII16SRAM2" => "ASCII16 SRAM",
        "GenericKonami" => "Konami",
        "GameMaster2" => "Game Master 2",
        "MSXDOS2" => "MSX-DOS2",
        other => other,
    }
}

/// 새 DB(또는 이름표)에서 비어 있는 칸을 지금 DB 의 값으로 채운다. 아무것도 몰랐으면 지금 DB 의 것으로 새로 만든다
pub fn fill(info: &mut Option<Info>, e: &Entry) {
    let i = info.get_or_insert_with(|| Info {
        compat: *b"????",
        ..Info::default()
    });
    if i.title.is_empty() {
        i.title = e.title;
    } else if i.orig.is_empty() {
        set_orig(i, &e.title);
    }
    if i.generation.is_empty() {
        i.generation = Txt::from(match e.system.as_str() {
            "Turbo-R" | "turboR" | "Turbo R" => "turbo R",
            other => other,
        });
    }
    if i.company.is_empty() {
        i.company = e.company;
    }
    if i.year.is_empty() {
        i.year = e.year;
    }
    if i.country.is_empty() && !e.country.is_empty() {
        i.country = Txt::from(country_name(e.country.as_str()));
    }
    if i.mapper.is_empty() {
        i.mapper = Txt::from(xml_mapper(e.mapper.as_str()));
    }
}

/// 원래 제목을 곁들인다 (글자·숫자만 견줘 같으면 두 번 적지 않는다)
pub fn set_orig(info: &mut Info, orig: &Txt<160>) {
    let key = |s: &str| {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for c in s.chars().filter(|c| c.is_alphanumeric()) {
            for l in c.to_lowercase() {
                h = (h ^ u64::from(u32::from(l))).wrapping_mul(0x0100_0000_01b3);
            }
        }
        h
    };
    if key(orig.as_str()) != key(info.title.as_str()) {
        info.orig = *orig;
    }
}

