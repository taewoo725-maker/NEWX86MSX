// made in Kim.T.W. 수정일 : 2026-12-19
//! 부팅 때 블록 폴더 하나에서 쓸 드라이버 파일(첫째 + 대신 쓸 것 하나)과 자료 파일을 읽어 고른다 (종류와 상관없는 공통 부분).
//! 읽기는 부르는 쪽([`Env`])이 한다 — 고른 파일만 읽는다(예전처럼 모든 칩의 펌웨어를 읽지 않는다).
//! 모든 결정은 `DRVM.*` 기록 줄로 남긴다 (지문은 앞 8 자리만, 비밀 없음).

use crate::choose::{self, Cand, Facts, MAX_CANDS, Verdict, Why};
use crate::ini::{BlockIni, Name};
use crate::sha256::{self, Short};

/// 드라이버 파일 최대 크기
pub const MAX_DRV: usize = 4 << 20;
/// 자료 파일 최대 크기
pub const MAX_DATA: usize = 2 << 20;

/// 부르는 쪽이 해 줄 일
pub trait Env {
    /// 블록 폴더 안 파일 하나를 새 메모리에 읽는다 (끝까지 풀지 않음). 없으면 `None`
    fn read(&mut self, file: &str, max: usize) -> Option<&'static [u8]>;
    /// 기록 한 줄
    fn log(&mut self, a: core::fmt::Arguments<'_>);
}

/// 고른 파일 하나
#[derive(Clone, Copy)]
pub struct Picked {
    pub cand: Cand,
    pub bytes: &'static [u8],
    pub sha: [u8; 32],
}

/// 드라이버 파일을 고른다: `out` 에 첫째와 대신 쓸 것(있으면). 고른 수.
/// `failed(지문)` = 이 PC 에서 안 되는 파일로 적혔나 (UEFI 변수 목록·PC 기억).
pub fn pick(f: &Facts<'_>, failed: &dyn Fn(&[u8; 32]) -> bool, env: &mut dyn Env, out: &mut [Option<Picked>; 2]) -> usize {
    let mut cands = [Cand { file: Name::EMPTY, version: 0, expect: None, protected: false, listed: false, why: Why::Spare, failed: false }; MAX_CANDS];
    let n = choose::order(f, failed, &mut cands);
    for c in &cands[..n] {
        env.log(format_args!(
            "DRVM.cand file={} v={} sha={} prot={} listed={} failed={} why={}",
            c.file,
            c.version,
            c.expect.map_or(Short([0; 32]), Short),
            u8::from(c.protected),
            u8::from(c.listed),
            u8::from(c.failed),
            c.why.word()
        ));
    }
    let mut got = 0;
    let mut spare: Option<Picked> = None;
    for c in &cands[..n] {
        if got == 2 {
            break;
        }
        if c.why == Why::LastResort && got > 0 {
            break; // 실패로 적힌 것은 다른 것이 없을 때만
        }
        let Some(b) = env.read(c.file.as_str(), MAX_DRV) else {
            env.log(format_args!("DRVM.read file={} res=fail why=missing", c.file));
            continue;
        };
        let sha = sha256::sha256(b);
        match choose::verify(c, &sha) {
            Verdict::Changed => {
                env.log(format_args!("DRVM.lock file={} res=fail why=changed sha={} want={} (protected file was modified - not used)", c.file, Short(sha), c.expect.map_or(Short([0; 32]), Short)));
                continue;
            }
            Verdict::Unlisted => env.log(format_args!("DRVM.lock file={} res=test sha={} (not protected)", c.file, Short(sha))),
            Verdict::Ok => env.log(format_args!("DRVM.lock file={} res=ok sha={}", c.file, Short(sha))),
        }
        let p = Picked { cand: *c, bytes: b, sha };
        if failed(&sha) && c.why != Why::LastResort {
            env.log(format_args!("DRVM.skip file={} why=failed_on_this_pc", c.file));
            spare.get_or_insert(p);
            continue;
        }
        out[got] = Some(p);
        got += 1;
    }
    if got == 0
        && let Some(p) = spare
    {
        env.log(format_args!("DRVM.pick file={} why=last_resort", p.cand.file));
        out[0] = Some(p);
        got = 1;
    }
    got
}

/// 자료 파일을 `Data=` 순서로 모두 읽는다. 적힌 지문과 다르거나 없으면 `None` (블록을 쓰지 않는다)
pub fn read_data(ini: &BlockIni, env: &mut dyn Env, out: &mut [&'static [u8]; drvabi::MAX_FILES]) -> Option<usize> {
    read_data_for(ini, None, env, out)
}

/// [`read_data`] 인데, `chip` 이 `Use=` 에 있으면 그 칩이 쓰는 자료 파일만 읽는다 (안 읽은 칸은 빈 조각 — `Data=` 번호는 그대로).
/// 예: 인텔 AX211 블록 (자료 3.6 MB 가운데 한 칩이 쓰는 것은 둘).
pub fn read_data_for(ini: &BlockIni, chip: Option<(u16, u16)>, env: &mut dyn Env, out: &mut [&'static [u8]; drvabi::MAX_FILES]) -> Option<usize> {
    let mask = chip.and_then(|c| ini.data_mask(c.0, c.1));
    for (i, d) in ini.data().iter().enumerate() {
        if mask.is_some_and(|m| m & (1 << i) == 0) {
            env.log(format_args!("DRVM.data file={} res=skip (not used by this chip)", d.file));
            continue;
        }
        let Some(b) = env.read(d.file.as_str(), MAX_DATA) else {
            env.log(format_args!("DRVM.data file={} res=fail why=missing", d.file));
            return None;
        };
        let sha = sha256::sha256(b);
        if let Some(e) = d.sha
            && e != sha
        {
            env.log(format_args!("DRVM.data file={} res=fail why=changed sha={} want={}", d.file, Short(sha), Short(e)));
            return None;
        }
        env.log(format_args!("DRVM.data file={} res=ok bytes={} sha={}", d.file, b.len(), Short(sha)));
        out[i] = b;
    }
    Some(ini.data().len())
}

