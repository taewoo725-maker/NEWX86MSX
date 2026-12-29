// made in Kim.T.W. 수정일 : 2026-12-29
//! 되감기 저장고. 상태 저장 그림(`state::save_machine`)을 차례로 받아, **가장 새 것은 그대로** 두고 그 앞 것들은
//! "새 것과 다른 곳"만 눌러 담는다(거꾸로 차이). 그래서 오래된 것은 그냥 버리면 되고, `k` 장 전은 새 것에서 `k` 번 거슬러 만든다.
//! 누르기는 조금씩 나눠 할 수 있다([`Rewind::step`]) — 한 장면에 몰아서 하지 않게.

/// 담을 수 있는 장 수 (가장 새 것 빼고)
pub const SLOT_MAX: usize = 600;

#[derive(Clone, Copy, Default)]
struct Slot {
    at: usize,
    len: usize,
    stamp: u64,
}

/// 누르는 중
#[derive(Clone, Copy)]
struct Job {
    pos: usize,
    out: usize,
}

pub struct Rewind<'b> {
    /// 눌러 담는 곳 (둥근 고리)
    ring: &'b mut [u8],
    /// 가장 새 그림
    last: &'b mut [u8],
    /// 누를 때 쓰는 자리
    work: &'b mut [u8],
    len: usize,
    stamp: u64,
    slots: [Slot; SLOT_MAX],
    head: usize,
    n: usize,
    job: Option<Job>,
    next_stamp: u64,
}

fn put_len(out: &mut [u8], at: &mut usize, mut v: usize) -> Option<()> {
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        *out.get_mut(*at)? = if v > 0 { b | 0x80 } else { b };
        *at += 1;
        if v == 0 {
            return Some(());
        }
    }
}

fn get_len(src: &[u8], at: &mut usize) -> Option<usize> {
    let mut v = 0;
    let mut sh = 0;
    loop {
        let b = *src.get(*at)?;
        *at += 1;
        v |= usize::from(b & 0x7F) << sh;
        if b & 0x80 == 0 {
            return Some(v);
        }
        sh += 7;
    }
}

impl<'b> Rewind<'b> {
    /// `last` 는 그림 하나가 들어갈 크기, `work` 는 `last` 의 8 분의 9, `ring` 은 클수록 오래
    pub fn new(ring: &'b mut [u8], last: &'b mut [u8], work: &'b mut [u8]) -> Self {
        Self { ring, last, work, len: 0, stamp: 0, slots: [Slot::default(); SLOT_MAX], head: 0, n: 0, job: None, next_stamp: 0 }
    }

    pub fn clear(&mut self) {
        (self.len, self.n, self.head, self.job) = (0, 0, 0, None);
    }

    /// 담긴 장 수 (가장 새 것 포함)
    pub fn count(&self) -> usize {
        if self.len == 0 { 0 } else { self.n + 1 }
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// `k` 장 전 그림의 때 (0 = 가장 새 것)
    pub fn stamp(&self, k: usize) -> Option<u64> {
        if self.len == 0 || k > self.n {
            None
        } else if k == 0 {
            Some(self.stamp)
        } else {
            Some(self.slots[(self.head + self.n - k) % SLOT_MAX].stamp)
        }
    }

    /// 새 그림을 넣기 시작한다. 앞 일이 안 끝났으면 `false`. `snap` 은 일이 끝날 때까지(`step` 이 `true`) 그대로 두고 다시 넘겨야 한다
    pub fn begin(&mut self, snap: &[u8], stamp: u64) -> bool {
        if self.job.is_some() || snap.len() > self.last.len() {
            return false;
        }
        if snap.len() != self.len {
            // 처음이거나 구성이 바뀜: 지난 것은 이을 수 없음
            self.clear();
            self.last[..snap.len()].copy_from_slice(snap);
            (self.len, self.stamp) = (snap.len(), stamp);
            return true;
        }
        self.job = Some(Job { pos: 0, out: 0 });
        self.next_stamp = stamp;
        true
    }

    /// 누르기를 `budget` 바이트만큼 한다. `true` = 일이 없거나 끝남
    pub fn step(&mut self, snap: &[u8], budget: usize) -> bool {
        let Some(mut j) = self.job else { return true };
        let len = self.len;
        let end = j.pos.saturating_add(budget).min(len);
        // 꼴: (같은 길이, 다른 길이, 다른 곳의 XOR…) 되풀이. 조각 경계에서 끊어도 풀기에는 상관없음
        while j.pos < end {
            let mut p = j.pos;
            while p + 8 <= end && self.last[p..p + 8] == snap[p..p + 8] {
                p += 8;
            }
            while p < end && self.last[p] == snap[p] {
                p += 1;
            }
            let same = p - j.pos;
            let from = p;
            // 다른 곳: 같은 바이트가 4 개 이어지기 전까지
            while p < end && !(p + 4 <= end && self.last[p..p + 4] == snap[p..p + 4]) {
                p += 1;
            }
            let ok = put_len(self.work, &mut j.out, same)
                .and_then(|()| put_len(self.work, &mut j.out, p - from))
                .and_then(|()| self.work.get_mut(j.out..j.out + (p - from)))
                .map(|d| {
                    for (i, o) in d.iter_mut().enumerate() {
                        *o = self.last[from + i] ^ snap[from + i];
                    }
                });
            if ok.is_none() {
                // 차이가 너무 커 자리가 모자람: 새로 시작
                self.restart(snap);
                return true;
            }
            j.out += p - from;
            j.pos = p;
        }
        if j.pos < len {
            self.job = Some(j);
            return false;
        }
        self.job = None;
        if j.out > self.ring.len() {
            self.restart(snap);
            return true;
        }
        self.store(j.out);
        self.last[..len].copy_from_slice(&snap[..len]);
        self.stamp = self.next_stamp;
        true
    }

    fn restart(&mut self, snap: &[u8]) {
        let len = self.len;
        self.clear();
        self.last[..len].copy_from_slice(&snap[..len]);
        (self.len, self.stamp) = (len, self.next_stamp);
    }

    /// `work[..len]` 을 고리에 넣음 (겹치는 오래된 것은 버림)
    fn store(&mut self, len: usize) {
        let mut at = if self.n == 0 {
            0
        } else {
            let l = self.slots[(self.head + self.n - 1) % SLOT_MAX];
            l.at + l.len
        };
        if at + len > self.ring.len() {
            // 끝에 안 들어감: 앞으로. 그 뒤에 남은 오래된 것부터 버려야 차례가 맞음
            while self.n > 0 && self.slots[self.head].at >= at {
                self.drop_oldest();
            }
            at = 0;
        }
        while self.n > 0 {
            let o = self.slots[self.head];
            let overlap = o.at < at + len && at < o.at + o.len.max(1);
            if overlap || self.n == SLOT_MAX {
                self.drop_oldest();
            } else {
                break;
            }
        }
        self.ring[at..at + len].copy_from_slice(&self.work[..len]);
        self.slots[(self.head + self.n) % SLOT_MAX] = Slot { at, len, stamp: self.stamp };
        self.n += 1;
    }

    fn drop_oldest(&mut self) {
        self.head = (self.head + 1) % SLOT_MAX;
        self.n -= 1;
    }

    /// `k` 장 전 그림을 `out` 에 만든다. 돌려줌 = 길이
    pub fn get(&self, k: usize, out: &mut [u8]) -> Option<usize> {
        if self.len == 0 || k > self.n || out.len() < self.len {
            return None;
        }
        out[..self.len].copy_from_slice(&self.last[..self.len]);
        for b in 1..=k {
            let s = self.slots[(self.head + self.n - b) % SLOT_MAX];
            let d = &self.ring[s.at..s.at + s.len];
            let (mut i, mut p) = (0, 0);
            while i < d.len() {
                p += get_len(d, &mut i)?;
                let n = get_len(d, &mut i)?;
                for (o, x) in out.get_mut(p..p + n)?.iter_mut().zip(d.get(i..i + n)?) {
                    *o ^= x;
                }
                p += n;
                i += n;
            }
        }
        Some(self.len)
    }

    /// `k` 장 전으로 돌아감: 그보다 새것은 버리고 그 그림을 가장 새것으로. `tmp` 는 그림 크기
    pub fn rewind_to(&mut self, k: usize, tmp: &mut [u8]) -> Option<usize> {
        let len = self.get(k, tmp)?;
        let stamp = self.stamp(k)?;
        self.last[..len].copy_from_slice(&tmp[..len]);
        self.stamp = stamp;
        self.n -= k;
        self.job = None;
        Some(len)
    }
}

