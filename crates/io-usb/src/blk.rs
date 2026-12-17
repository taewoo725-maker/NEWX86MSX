// made in Kim.T.W. 수정일 : 2026-12-04
//! 우리 USB 저장장치를 `fs::BlockRead` 로 보여 주는 어댑터 — 파일 시스템(FAT/exFAT)을 우리 드라이버 위에서 쓴다(IO1-5).

use crate::xhci::{IO_CHUNK, Msc, Xhci};
use fs::{BlockRead, BlockWrite, IoError};

/// 컨트롤러와 저장장치를 잠깐 빌려 섹터 읽기로 보여 준다. 블록 크기가 512 가 아닌 장치는 읽기를 거절한다.
pub struct UsbDisk<'a> {
    pub x: &'a mut Xhci,
    pub m: &'a mut Msc,
}

impl BlockRead for UsbDisk<'_> {
    fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), IoError> {
        if self.m.block_size != 512 || !buf.len().is_multiple_of(512) {
            return Err(IoError);
        }
        let mut done = 0usize;
        let mut at = lba;
        while done < buf.len() {
            let n = (buf.len() - done).min(IO_CHUNK);
            let blocks = (n / 512) as u16;
            self.m.read(self.x, at, blocks, &mut buf[done..done + n]).map_err(|_| IoError)?;
            done += n;
            at += u64::from(blocks);
        }
        Ok(())
    }
}

/// 마지막 쓰기가 "쓰기 보호 장치"라서 실패했는가 (쓰기가 성공하면 다시 거짓). 위쪽(셸)이 저장 실패의 이유를 "쓰기 보호"로 알리는 데 쓴다
pub static WRITE_PROTECTED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// 쓰기: [`Msc::enable_writes`]를 켠 장치만. 쓰기 크기는 한 번에 [`IO_CHUNK`]씩 나눈다.
impl BlockWrite for UsbDisk<'_> {
    fn write(&mut self, lba: u64, buf: &[u8]) -> Result<(), IoError> {
        if self.m.block_size != 512 || !buf.len().is_multiple_of(512) {
            return Err(IoError);
        }
        let mut done = 0usize;
        let mut at = lba;
        while done < buf.len() {
            let n = (buf.len() - done).min(IO_CHUNK);
            self.m.write(self.x, at, &buf[done..done + n]).map_err(|e| {
                WRITE_PROTECTED.store(matches!(e, crate::xhci::Error::Unsupported(m) if m == crate::xhci::WRITE_PROTECTED_MSG), core::sync::atomic::Ordering::Relaxed);
                IoError
            })?;
            WRITE_PROTECTED.store(false, core::sync::atomic::Ordering::Relaxed);
            done += n;
            at += (n / 512) as u64;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), IoError> {
        self.m.flush(self.x).map_err(|_| IoError)
    }
}
