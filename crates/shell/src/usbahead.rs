// made in Kim.T.W. 수정일 : 2026-12-23
//! 기다리지 않는 USB 읽기의 "받아 두는 칸" 하나의 판단 (`usbdirect.rs` 가 칸 4개를 들고 씀). 시계·IO 서비스를 모르는 순수한 부분이라 호스트에서 시험한다.
//! 칸은 [`AHEAD`] 바이트 덩어리 하나를 요청해 두고 받는다. 같은 덩어리 안의 읽기는 바로 답하고, 덩어리가 파일 끝에서 짧게 오면 그 밖의 읽기는 실패로 답한다.

/// 한 번에 앞당겨 읽는 덩어리 크기
pub const AHEAD: usize = 32 << 10;
/// 경로 칸 크기 (`io_svc::PATH_MAX`)
pub const PATH: usize = io_svc::PATH_MAX;

/// 칸에 물은 결과
#[derive(Debug, PartialEq, Eq)]
pub enum Look {
    /// 받아 둔 덩어리에 있어 `buf` 를 채웠다
    Hit,
    /// 읽기 실패 (받은 것이 실패이거나, 파일 끝에서 잘린 덩어리로 못 채움, 걸어 둔 요청이 시간 초과)
    Fail,
    /// 요청이 걸려 있음 — 나중에 다시
    Pending,
    /// 덩어리 경계를 걸치거나 덩어리보다 큼 — 부른 쪽이 기다리는 읽기로
    Straddle,
    /// 새 요청이 필요함: 덩어리 시작 자리. 걸고 나서 [`Slot::requested`] 를 부를 것
    Request(u32),
}

pub struct Slot {
    /// 걸어 둔 요청의 꼬리표 (0 = 없음)와 건 시각(TSC)
    pub tag: u32,
    t0: u64,
    /// 걸어 둔 요청(또는 받아 둔 자료)의 경로·시작
    path: [u8; PATH],
    plen: usize,
    off: u32,
    /// 받아 둔 자료 (`have` 바이트). `failed` = 받아 둔 것이 실패, `short` = 덩어리가 [`AHEAD`] 보다 짧음(파일 끝에서 잘림)
    have: usize,
    failed: bool,
    short: bool,
    /// 같은 읽기(`skey` = 읽는 자리)가 계속 `None` 이던 첫 시각(0 = 아님)과 마지막으로 물은 시각
    since: u64,
    last: u64,
    skey: u32,
    buf: [u8; AHEAD],
}

impl Slot {
    pub const fn new() -> Self {
        Self { tag: 0, t0: 0, path: [0; PATH], plen: 0, off: 0, have: 0, failed: false, short: false, since: 0, last: 0, skey: 0, buf: [0; AHEAD] }
    }

    /// 받아 둔 것과 걸어 둔 요청을 잊는다 (쓰기·지우기·막대 바뀜)
    pub fn forget(&mut self) {
        self.tag = 0;
        self.have = 0;
        self.plen = 0;
        self.failed = false;
        self.short = false;
        self.since = 0;
    }

    /// 걸어 둔 요청의 완료가 왔다. `ok` = 성공, `busy` = IO 코어의 읽기 결과 칸이 모자라 못 받음(실패 아님 — 칸을 비워 다음 물음이 새로 요청), `value` = 읽은 바이트
    pub fn deliver(&mut self, ok: bool, busy: bool, value: usize, data: &[u8]) {
        self.tag = 0;
        if busy {
            self.have = 0;
            self.failed = false;
            self.short = false;
            return;
        }
        if ok {
            let n = value.min(AHEAD).min(data.len());
            self.buf[..n].copy_from_slice(&data[..n]);
            self.have = n;
            self.failed = false;
            self.short = n < AHEAD;
        } else {
            self.have = 0;
            self.failed = true;
        }
    }

    /// 새 요청을 걸었다 (`tag`, 경로, 덩어리 시작 `start`, 시각 `now`)
    /// 요청을 건 뒤 흐른 시간 (TSC)
    pub fn age(&self, now: u64) -> u64 {
        now.saturating_sub(self.t0)
    }

    pub fn requested(&mut self, tag: u32, path: &[u8], start: u32, now: u64) {
        self.tag = tag;
        self.t0 = now;
        self.path[..path.len()].copy_from_slice(path);
        self.plen = path.len();
        self.off = start;
        self.have = 0;
        self.failed = false;
        self.short = false;
    }

    fn same(&self, path: &[u8]) -> bool {
        self.path[..self.plen] == *path
    }

    /// 받아 둔 덩어리에 `path` 의 `off..off+buf.len()` 이 온전히 있으면 `buf` 를 채우고 `true` (아무것도 안 바꿈)
    pub fn hit(&self, path: &[u8], off: u32, buf: &mut [u8]) -> bool {
        let end = u64::from(off) + buf.len() as u64;
        if self.same(path) && off >= self.off && end <= u64::from(self.off) + self.have as u64 {
            let s = (off - self.off) as usize;
            buf.copy_from_slice(&self.buf[s..s + buf.len()]);
            return true;
        }
        false
    }

    /// 이 칸이 `path` 의 덩어리 `start` 에 대해 무언가(걸어 둔 요청·받은 자료·실패·파일 끝에서 잘림)를 쥐고 있는가
    pub fn owns(&self, path: &[u8], start: u32) -> bool {
        self.holds() && self.same(path) && self.off == start
    }

    fn holds(&self) -> bool {
        self.tag != 0 || self.have > 0 || self.failed || self.short
    }

    /// 쥔 덩어리가 `path` 의 `lo..=hi` 자리에 있는가 (밀어내면 안 되는 칸)
    fn keeps(&self, path: &[u8], lo: u32, hi: u32) -> bool {
        self.holds() && self.same(path) && self.off >= lo && self.off <= hi
    }

    /// 받은 덩어리가 파일 끝에서 잘렸거나 실패였는가 (그 뒤 덩어리는 더 읽지 않음)
    pub fn ended(&self) -> bool {
        self.failed || self.short
    }

    /// `path` 의 `off` 부터 `buf.len()` 바이트를 이 칸에 물어본다. `timeout` = 걸어 둔 요청을 포기하는 TSC 길이
    pub fn look(&mut self, path: &[u8], off: u32, buf: &mut [u8], now: u64, timeout: u64) -> Look {
        let end = u64::from(off) + buf.len() as u64;
        if self.same(path) && off >= self.off && end <= u64::from(self.off) + self.have as u64 {
            let s = (off - self.off) as usize;
            buf.copy_from_slice(&self.buf[s..s + buf.len()]);
            return Look::Hit;
        }
        if self.tag != 0 {
            if now > self.t0 + timeout {
                self.tag = 0; // 너무 오래 — 포기 (늦은 완료는 버려짐)
                return Look::Fail;
            }
            return Look::Pending;
        }
        let start = off - off % AHEAD as u32;
        // 받아 둔 것이 바로 이 자리의 실패면 실패로 답하고 잊음 (다시 물으면 새로 요청)
        if self.failed && self.same(path) && self.off == start {
            self.failed = false;
            self.plen = 0;
            return Look::Fail;
        }
        // 받은 덩어리가 파일 끝에서 잘렸는데 이 읽기를 못 채움 = 파일 밖 → 실패 (그대로 두면 같은 덩어리를 끝없이 다시 걸었음)
        if self.short && self.same(path) && self.off == start {
            self.short = false;
            self.have = 0;
            self.plen = 0;
            return Look::Fail;
        }
        if buf.len() > AHEAD || end > u64::from(start) + AHEAD as u64 {
            return Look::Straddle;
        }
        Look::Request(start)
    }

    /// 물은 결과 `r` (`None` = 아직)를 보고 "같은 읽기가 계속 `None`" 시간을 잰다. `limit` 를 넘기면 `true` — 부른 쪽이 `Some(false)` 로 끝낼 것.
    /// 대기열 가득·BUSY 다시 걸기가 끝없이 이어져 영상이 오류 없이 정지하는 것을 막는다. 앞 물음에서 `gap` 넘게 지났거나 다른 자리면 새 읽기로 센다
    pub fn stalled(&mut self, pending: bool, off: u32, now: u64, gap: u64, limit: u64) -> bool {
        let mut out = false;
        if !pending {
            self.since = 0;
        } else if self.since == 0 || self.skey != off || now > self.last + gap {
            self.since = now;
            self.skey = off;
        } else if now > self.since + limit {
            self.since = 0;
            self.tag = 0;
            out = true;
        }
        self.last = now;
        out
    }
}

impl Default for Slot {
    fn default() -> Self {
        Self::new()
    }
}

/// 가상 하드 읽기가 쓰는 칸 수: 지금 덩어리 + 앞으로 읽을 덩어리 [`PRE`] 개 (IO 코어의 읽기 결과 칸이 3 개라 그 안에서)
pub const RING: usize = 3;
/// 앞당겨 걸어 두는 덩어리 수
pub const PRE: usize = RING - 1;

/// 경로 지문 (같은 파일을 이어서 읽는지 가림. 0 은 "없음"이라 안 씀)
pub fn path_key(p: &[u8]) -> u64 {
    p.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)) | 1
}

/// 같은 파일을 앞으로 이어서 읽는지 보는 기억 (MSX 가 파일을 순서대로 읽으면 다음 덩어리를 미리 건다)
pub struct Seq {
    key: u64,
    start: u32,
}

impl Seq {
    pub const fn new() -> Self {
        Self { key: 0, start: 0 }
    }

    /// 이번에 덩어리 `start` 를 읽는다고 기록하고, 앞 기록과 같은 파일의 같은 덩어리·바로 다음 덩어리면 `true`
    pub fn note(&mut self, key: u64, start: u32) -> bool {
        let seq = self.key == key && (self.start == start || self.start.wrapping_add(AHEAD as u32) == start);
        self.key = key;
        self.start = start;
        seq
    }
}

impl Default for Seq {
    fn default() -> Self {
        Self::new()
    }
}

/// 묶음에서 `off..off+buf.len()` 이 이미 받아 둔 칸이 있으면 채우고 그 번호
pub fn ring_hit(slots: &[Slot], path: &[u8], off: u32, buf: &mut [u8]) -> Option<usize> {
    (0..slots.len()).find(|&i| slots[i].hit(path, off, buf))
}

/// 묶음에서 덩어리 `start` 를 쥔 칸 번호
pub fn ring_owner(slots: &[Slot], path: &[u8], start: u32) -> Option<usize> {
    (0..slots.len()).find(|&i| slots[i].owns(path, start))
}

/// 새 요청을 받을 칸: 요청이 안 걸려 있고 `lo..=hi` 덩어리를 쥐지 않은 칸 (빈 칸 먼저). `taken` = 이미 고른 칸의 비트
pub fn ring_victim(slots: &[Slot], path: &[u8], lo: u32, hi: u32, taken: u64) -> Option<usize> {
    let ok = |i: &usize| slots[*i].tag == 0 && taken & (1 << *i) == 0 && !slots[*i].keeps(path, lo, hi);
    (0..slots.len()).find(|i| ok(i) && !slots[*i].holds()).or_else(|| (0..slots.len()).find(ok))
}

/// 앞당겨 걸 덩어리 계획: 지금 덩어리 `start` 다음부터 [`PRE`] 개 중 아직 아무 칸도 안 쥔 것을 (칸 번호, 덩어리 시작)으로 `out` 에 담고 개수를 돌려준다.
/// 앞 덩어리가 파일 끝에서 잘렸거나 실패였으면 거기서 멈춘다. 걸지 못하면 부른 쪽이 멈추면 된다 (칸은 요청이 걸린 뒤에야 바뀜)
pub fn plan_ahead(slots: &[Slot], path: &[u8], start: u32, out: &mut [(usize, u32); PRE]) -> usize {
    let hi = start.saturating_add((PRE * AHEAD) as u32);
    let (mut n, mut taken) = (0usize, 0u64);
    for k in 0..=PRE as u32 {
        let Some(s) = start.checked_add(k * AHEAD as u32) else { break };
        if let Some(i) = ring_owner(slots, path, s) {
            if slots[i].ended() {
                break;
            }
            continue;
        }
        if k == 0 {
            continue; // 지금 덩어리를 아무 칸도 안 쥠 — 계획은 앞쪽만
        }
        let Some(v) = ring_victim(slots, path, start, hi, taken) else { break };
        taken |= 1 << v;
        out[n] = (v, s);
        n += 1;
    }
    n
}

/// 영상 재생이 쓰는 칸 수 ([`AHEAD`] × 48 = 1.5 MiB: 화면 읽기와 소리 읽기가 저마다 지나온 조금 + 앞의 것 — 둘의 파일 자리가 멀어도 서로 밀어내지 않게 창 둘 몫)
pub const VRING: usize = 2 * (VBACK + 1 + VPRE);
/// 영상 재생이 앞으로 받아 두는 덩어리 수 (640 KiB — 1080p 가 아니면 1 초 안팎)
pub const VPRE: usize = 20;
/// 뒤에 남겨 두는 덩어리 수 (여러 덩어리에 걸친 샘플을 다시 읽을 때, 소리와 영상의 자리 차이)
pub const VBACK: usize = 3;

/// 영상 창의 앞당겨 걸기: 지금 덩어리 `start` 와 그 앞쪽 [`VPRE`] 개 가운데 아직 없는 것을, 걸린 요청이 `flight` 개를 넘지 않게 (칸 번호, 덩어리 시작)으로 `out` 에 담음.
/// `other` = 같은 파일을 읽는 다른 줄(화면 ↔ 소리)의 지금 덩어리: 그 창 안의 칸은 밀어내지 않는다 (2026-12-23: 둘이 한 창을 쓰며 서로 밀어내 같은 덩어리를 초당 백 번 넘게 다시 읽어 그림이 초당 6 장으로 떨어졌음)
pub fn plan_window(slots: &[Slot], path: &[u8], start: u32, other: Option<u32>, flight: usize, out: &mut [(usize, u32)]) -> usize {
    let range = |s: u32| (s.saturating_sub((VBACK * AHEAD) as u32), s.saturating_add((VPRE * AHEAD) as u32));
    let (lo, hi) = range(start);
    let guard = other.map(range);
    let busy = slots.iter().filter(|s| s.tag != 0).count();
    let room = flight.saturating_sub(busy).min(out.len());
    let (mut n, mut taken) = (0usize, 0u64);
    for k in 0..=VPRE as u32 {
        if n >= room {
            break;
        }
        let Some(s) = start.checked_add(k * AHEAD as u32) else { break };
        if let Some(i) = ring_owner(slots, path, s) {
            if slots[i].ended() {
                break;
            }
            continue;
        }
        // 다른 줄의 창에 든 칸은 이미 고른 것으로 쳐서 건너뜀
        let kept = guard.map_or(0u64, |(a, b)| (0..slots.len()).filter(|&i| slots[i].keeps(path, a, b)).fold(0, |m, i| m | 1 << i));
        let Some(v) = ring_victim(slots, path, lo, hi, taken | kept) else { break };
        taken |= 1 << v;
        out[n] = (v, s);
        n += 1;
    }
    n
}

