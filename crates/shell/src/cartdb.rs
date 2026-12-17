// made in Kim.T.W. 수정일 : 2026-11-29
//! 롬 파일 → 카트리지 종류 판정 (9.0.23 `cart_insert_file` 의 판정 순서): 서명·크기로 추정(`cart::guess`) → `Databases\` 의 SHA-1 DB →
//! 사용자 DB(`x86msx_user_roms.txt`, 탐색기에서 고른 종류의 기억 [`usr_add`]·묻는 조건 [`must_ask`]). 계산은 `msx_core::romdb` — 여기서는 "추정 못 한 종류"(`Guess::NotYet`)와 사용자 DB, 크기 검사를 묶는다.
//! 파일을 읽는 일은 껍데기(`main.rs`) 몫이라 이 모듈은 읽어 둔 DB 조각만 받는다.

use msx_core::cart::{self, Guess, Mapper};
use msx_core::romdb::{self, Dbs};

/// 판정 결과
#[derive(Clone, Copy, Debug)]
pub struct Choice {
    /// 꽂을 매퍼, 또는 이 판이 아직 못 다루는 매퍼 이름 (9.0.23 은 고를 수 있는 것)
    pub mapper: Result<Mapper, &'static str>,
    /// 일반 롬의 시작 주소 (-1 = 정하지 않음 — `msx::cart_set_base`)
    pub start: i32,
    /// ASCII8+SRAM 의 SRAM KB (0 = 정하지 않음 — `msx::cart_set_sram`)
    pub sram_kb: i32,
    /// DB(합본·blueMSX XML)에 있는 롬인가 — 아니면 종류를 묻는 메뉴(UI)가 `usr_line` 으로 기억시킬 수 있다
    pub known: bool,
    /// 사용자 DB 가 고른 종류인가
    pub from_user_db: bool,
    /// 기종 롬 DB 가 "디스크 롬"이라고 한 롬이면 디스크 인터페이스 종류 (64 = MB8877A, 65 = WD2793)
    pub disk_if: Option<u8>,
    /// 롬 SHA-1 (사용자 DB에 기억시킬 때)
    pub hex: romdb::Hex,
}

/// 롬 `data`(파일 경로 `path`)의 종류를 판정한다. `usr` = 사용자 DB 파일 내용(없으면 빈 조각), `user_type` = 사용자가 종류를 직접 골랐으면 DB 를 건너뜀
pub fn choose(dbs: &Dbs<'_>, usr: &[u8], path: &str, data: &[u8], user_type: bool) -> Choice {
    let (sig, not_yet) = match cart::guess(data) {
        Guess::Known(m) => (m, None),
        Guess::NotYet(n) => (Mapper::Plain, Some(n)),
    };
    let hex = romdb::sha1_hex(data);
    let p = romdb::pick_hash(
        dbs,
        &hex,
        romdb::name_mapper(path, data.len(), sig),
        user_type,
    );
    let mut mapper = match (not_yet, p.known) {
        (Some(n), false) => Err(n),
        _ => Ok(p.mapper),
    };
    let mut from_user_db = false;
    // 9.0.23 fe.c:4991·5057 — 사용자 DB 는 롬 SHA-1(hexs)을 셀 때만, 곧 Databases 롬 DB(합본·blueMSX XML 둘) 가운데 하나라도 있을 때만 본다
    if !user_type
        && !dbs.is_empty()
        && let Some(um) = romdb::usr_find(usr, &hex)
    {
        mapper = Ok(um); // 사용자가 고른 종류가 서명·DB 보다 우선
        from_user_db = true;
    }
    if mapper == Ok(Mapper::MatraInk) && data.len() > 512 * 1024 {
        mapper = Err("MatraInk (ROM larger than the 512 KiB flash)");
    }
    Choice {
        mapper,
        start: p.start,
        sram_kb: p.sram_kb,
        known: p.known,
        from_user_db,
        disk_if: p.disk_if,
        hex,
    }
}

/// 사용자 DB 파일 크기 한도 (9.0.23 `USRDB_MAX`) — 새 줄을 더할 때 이만큼 못 담으면 오래된 줄부터 버림
pub const USRDB_MAX: usize = 16 << 10;

/// 9.0.23 `usrdb_add`: 사용자 DB `old` 에서 같은 SHA-1 줄을 빼고 끝에 `hex 탭 매퍼 탭 이름` 줄을 덧붙인 새 글을 `out` 에 쓰고 길이를 돌려준다
/// (`out` 은 [`USRDB_MAX`] 이상이어야 함 — 넘치는 줄은 앞에서부터 버림)
pub fn usr_add(old: &[u8], hex: &romdb::Hex, mapper: Mapper, name: &str, out: &mut [u8]) -> usize {
    let mut line = [0u8; 200];
    let ll = romdb::usr_line(hex, mapper, name, &mut line);
    let limit = out.len().min(USRDB_MAX) - ll.min(200) - 1;
    let mut o = 0usize;
    let mut l = 0usize;
    while l < old.len() && old[l] != 0 {
        let mut e = l;
        while e < old.len() && old[e] != b'\n' && old[e] != 0 {
            e += 1;
        }
        let len = e - l + usize::from(e < old.len() && old[e] == b'\n');
        let same = e - l > 40 && old[l..l + 40] == hex[..] && old[l + 40] == b'\t';
        if !same && o + len < limit {
            out[o..o + len].copy_from_slice(&old[l..l + len]);
            o += len;
        }
        l += len.max(1);
    }
    out[o..o + ll].copy_from_slice(&line[..ll]);
    o + ll
}

/// 9.0.23 fe.c:5061 — 탐색기에서 고른 롬이 DB 에도 사용자 DB 에도 없고 크기가 32 KiB 초과 2 MiB 이하이며 큰 롬 서명(ASCII16X·Yamanooto·NEO8·NEO16)이 아니면
/// 종류를 묻는다. `dbs_empty` = Databases 롬 DB 가 하나도 없음(그러면 사용자 DB 도 안 봄 — 물음도 없음)
pub fn must_ask(ch: &Choice, dbs_empty: bool, data: &[u8]) -> bool {
    if dbs_empty || ch.known || ch.from_user_db || data.len() <= 32768 || data.len() > (2 << 20) {
        return false;
    }
    !matches!(
        cart::guess(data),
        Guess::Known(Mapper::Ascii16X | Mapper::Yamanooto | Mapper::Neo8 | Mapper::Neo16)
    )
}

