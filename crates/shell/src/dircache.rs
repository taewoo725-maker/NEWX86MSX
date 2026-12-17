// made in Kim.T.W. 수정일 : 2026-12-05
//! 파일 고르기 창의 폴더 목록 기억 (호스트에서 시험). 값은 [`io_svc::dirent`] 꾸러미를 그대로 이어 둔 것이라 어느 창(롬·디스크 …)에서나 쓴다.
//!
//! - 열쇠는 `(볼륨, 경로)` 의 지문. 맞으면 목록을 다시 부탁하지 않는다.
//! - USB 가 빠지거나 꽂히면([`Cache::sync_media`]) 모두 버린다.
//! - 폴더 내용을 바꾼 부탁이 있었는지는 부르는 쪽이 `stamp`(적을 때의 `io_svc::Client::change_count`)로 가려 [`Cache::remove`] 한다.
//! - 자리가 모자라면 오래된 것부터 버린다. 혼자서도 안 들어가는 큰 폴더는 기억하지 않는다.

/// 기억하는 폴더 수
const SLOTS: usize = 32;
/// 목록 기억에 잡는 메모리
pub const CAP: usize = 1 << 20;

#[derive(Clone, Copy, Default)]
struct Slot {
    key: u64,
    off: usize,
    len: usize,
    stamp: u64,
}

/// 폴더 목록 기억. `buf` 앞에서부터 오래된 것 차례로 붙어 있고, 그 뒤에 채우는 중인 것이 온다
pub struct Cache {
    buf: &'static mut [u8],
    slots: [Slot; SLOTS],
    n: usize,
    used: usize,
    media: u32,
    /// 채우는 중인 것의 시작 자리 (없으면 기억하지 않는 중)
    fill: Option<usize>,
}

impl Cache {
    pub fn new(buf: &'static mut [u8]) -> Self {
        Self {
            buf,
            slots: [Slot::default(); SLOTS],
            n: 0,
            used: 0,
            media: 0,
            fill: None,
        }
    }

    /// USB 빠짐·꽂힘의 세대가 바뀌었으면 모두 버린다
    pub fn sync_media(&mut self, media: u32) {
        if self.media != media {
            (self.media, self.n, self.used, self.fill) = (media, 0, 0, None);
        }
    }

    fn find(&self, key: u64) -> Option<usize> {
        self.slots[..self.n].iter().position(|s| s.key == key)
    }

    /// 적어 둔 목록과 그때의 `stamp`
    pub fn get(&self, key: u64) -> Option<(&[u8], u64)> {
        let s = self.slots[self.find(key)?];
        Some((&self.buf[s.off..s.off + s.len], s.stamp))
    }

    /// 아직 바뀐 것이 없다고 확인했다: 기준을 지금으로
    pub fn restamp(&mut self, key: u64, stamp: u64) {
        if let Some(i) = self.find(key) {
            self.slots[i].stamp = stamp;
        }
    }

    fn drop_at(&mut self, i: usize) {
        let s = self.slots[i];
        self.buf.copy_within(s.off + s.len..self.used, s.off);
        self.used -= s.len;
        if let Some(f) = self.fill.as_mut() {
            *f -= s.len;
        }
        self.slots.copy_within(i + 1..self.n, i);
        self.n -= 1;
        for t in &mut self.slots[i..self.n] {
            t.off -= s.len;
        }
    }

    /// 그 폴더를 잊는다
    pub fn remove(&mut self, key: u64) {
        if let Some(i) = self.find(key) {
            self.drop_at(i);
        }
    }

    /// 새 목록을 채우기 시작 (채우다 만 것은 버림)
    pub fn begin(&mut self) {
        self.abort();
        self.fill = Some(self.used);
    }

    /// 채우다 만 것을 버린다
    pub fn abort(&mut self) {
        if let Some(f) = self.fill.take() {
            self.used = f;
        }
    }

    /// 조각 하나를 잇는다
    pub fn push(&mut self, data: &[u8]) {
        if self.fill.is_none() {
            return;
        }
        while self.used + data.len() > self.buf.len() && self.n > 0 {
            self.drop_at(0);
        }
        match self.buf.get_mut(self.used..self.used + data.len()) {
            Some(d) => {
                d.copy_from_slice(data);
                self.used += data.len();
            }
            None => self.abort(),
        }
    }

    /// 다 채웠다
    pub fn commit(&mut self, key: u64, stamp: u64) {
        let Some(mut off) = self.fill.take() else {
            return;
        };
        let len = self.used - off;
        // 같은 열쇠의 옛것과, 칸이 차면 가장 오래된 것을 버린다 (뒤에 있는 새 목록도 앞으로 당겨진다)
        self.fill = Some(off);
        self.remove(key);
        if self.n == SLOTS {
            self.drop_at(0);
        }
        off = self.fill.take().unwrap_or(off);
        self.slots[self.n] = Slot {
            key,
            off,
            len,
            stamp,
        };
        self.n += 1;
    }
}

