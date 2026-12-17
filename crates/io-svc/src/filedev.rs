// made in Kim.T.W. 수정일 : 2026-12-07
//! 저장장치 개편 R4b: 열린 이미지 **파일 하나**를 [`BlockDev`](crate::blockio::BlockDev) 로 보이게 하는 어댑터.
//!
//! 예약 코어는 같은 볼륨을 파일 서비스([`crate::Server`])와 블록 서버([`crate::blockio::BlockServer`])가 번갈아 쓴다. 블록 서버의 장치가
//! 볼륨을 **소유**할 수 없으므로 [`Lend`] 로 "그때그때 빌려 쓴다": 빌려 주는 쪽(io-boot)이 서버 `step` 직전에 볼륨을 빌려 주고 직후에 거둔다.
//! 이 크레이트는 `unsafe` 가 없다 — 빌려 주는 구현의 안전은 그쪽이 책임진다.
//!
//! 안전 규칙(HdCache 의 쓰기 통과와 같다 — 같은 [`Store::write_at`] 를 쓴다):
//! - 위치·길이는 **열 때 알려 준 크기** 안만(`code::RANGE`). 파일은 **절대 늘지 않는다**([`Store::write_at`] 도 실제 크기를 다시 확인한다).
//! - 쓰기는 `write_ok` 가 켜진 이미지만. 아니면 디스크에 닿기 전에 `code::WRITE_DENIED`.
//! - 첫 접근에서 실제 파일 크기가 알려 준 크기 이상인지 한 번 확인한다(`code::BAD_SIZE`).
//! - `flush` 는 할 일이 없다: `Volume::write_at`(`write_in_place`)이 끝에서 이미 장치 flush 까지 한다.

use crate::blockio::{BlockDev, code};
use crate::{PATH_MAX, Store};
use fs::Error;

/// 볼륨을 빌려 주는 쪽. 빌릴 수 없으면 `None`(→ `code::NO_VOLUME`).
pub trait Lend {
    type S: Store;
    fn lend<R>(&mut self, f: impl FnOnce(&mut Self::S) -> R) -> Option<R>;
}

fn code_of(e: &Error) -> u8 {
    match e {
        Error::NotFound | Error::WrongKind => code::NOT_FOUND,
        Error::OutOfRange => code::RANGE,
        _ => code::IO,
    }
}

/// 이미지 파일 하나를 바이트 위치로 읽고 쓰는 장치.
pub struct FileDev<L: Lend> {
    lend: L,
    path: [u8; PATH_MAX],
    plen: usize,
    size: u64,
    write_ok: bool,
    checked: bool,
}

impl<L: Lend> FileDev<L> {
    /// `path` 는 비어 있지 않고 [`PATH_MAX`] 이하, `size` 는 512 이상이어야 한다(아니면 `None`).
    pub fn new(lend: L, path: &str, size: u64, write_ok: bool) -> Option<Self> {
        if path.is_empty() || path.len() > PATH_MAX || size < 512 {
            return None;
        }
        let mut p = [0u8; PATH_MAX];
        p[..path.len()].copy_from_slice(path.as_bytes());
        Some(Self { lend, path: p, plen: path.len(), size, write_ok, checked: false })
    }

    /// 빌려 주는 쪽 손잡이(io-boot 가 `step` 앞뒤로 볼륨을 걸고 뗀다).
    pub fn lender_mut(&mut self) -> &mut L {
        &mut self.lend
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    fn in_range(&self, off: u64, len: usize) -> bool {
        off.checked_add(len as u64).is_some_and(|e| e <= self.size)
    }

    /// 첫 접근: 실제 크기가 알려 준 크기 이상인가.
    fn verify(&mut self) -> Result<(), u8> {
        if self.checked {
            return Ok(());
        }
        let Self { lend, path, plen, size, .. } = self;
        let p = core::str::from_utf8(&path[..*plen]).map_err(|_| code::NOT_FOUND)?;
        match lend.lend(|s| s.size(p)) {
            None => Err(code::NO_VOLUME),
            Some(Err(e)) => Err(code_of(&e)),
            Some(Ok(real)) if real >= *size => {
                self.checked = true;
                Ok(())
            }
            Some(Ok(_)) => Err(code::BAD_SIZE),
        }
    }
}

impl<L: Lend> BlockDev for FileDev<L> {
    fn read(&mut self, off: u64, out: &mut [u8]) -> Result<(), u8> {
        if !self.in_range(off, out.len()) {
            return Err(code::RANGE);
        }
        if out.is_empty() {
            return Ok(());
        }
        self.verify()?;
        let Self { lend, path, plen, .. } = self;
        let p = core::str::from_utf8(&path[..*plen]).map_err(|_| code::NOT_FOUND)?;
        let want = out.len();
        match lend.lend(|s| s.read(p, off, out)) {
            None => Err(code::NO_VOLUME),
            Some(Ok(n)) if n == want => Ok(()),
            Some(Ok(_)) => Err(code::IO), // 파일이 알려 준 것보다 짧다
            Some(Err(e)) => Err(code_of(&e)),
        }
    }

    fn write(&mut self, off: u64, data: &[u8]) -> Result<(), u8> {
        if !self.write_ok {
            return Err(code::WRITE_DENIED);
        }
        if !self.in_range(off, data.len()) {
            return Err(code::RANGE);
        }
        if data.is_empty() {
            return Ok(());
        }
        self.verify()?;
        let Self { lend, path, plen, .. } = self;
        let p = core::str::from_utf8(&path[..*plen]).map_err(|_| code::NOT_FOUND)?;
        match lend.lend(|s| s.write_at(p, off, data)) {
            None => Err(code::NO_VOLUME),
            Some(Ok(())) => Ok(()),
            Some(Err(e)) => Err(code_of(&e)),
        }
    }

    fn flush(&mut self) -> Result<(), u8> {
        Ok(()) // write_at 이 끝에서 이미 flush 한다(모듈 설명)
    }
}

