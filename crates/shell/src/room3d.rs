// made in Kim.T.W. 수정일 : 2026-12-25
//! 시스템 보기 배치 탭의 "방 둘러보기" — 미리 구워 둔 실사 그림을 고개만 돌려 본다.
//!
//! 그림은 PC 에서 그래픽 카드로 미리 그려 한 파일(`Icons\Room3D\room.pan`, 도구 `rust/tools/room3d_pack.py`)에 담는다:
//! 서 있는 자리에서 본 둥근 띠 그림(원통 파노라마) 한 장 + 기기별 조각(꽂힌 것만 겹친다) + 모니터 화면 자리 표 + 이름표 자리.
//! 여기서는 ① 파일을 조금씩 받아 넣고 ② 꽂힌 기기 조각과 지금 MSX 화면을 큰 그림에 겹치고 ③ 보는 방향에 맞춰 화면 그림으로 펴는 일만 한다.
//! 그리기는 표 찾기와 화소 옮기기뿐이라 가볍고, 줄 묶음 단위로 끊어 할 수 있어 MSX 를 막지 않는다 (호스트 시험).

/// 파일 머리 크기
pub const HEAD0: usize = 96;
/// 잇달아 이만큼 읽기가 실패하면 포기한다 (부르는 쪽이 사이를 두고 다시 부름)
pub const MISS_MAX: u32 = 20;
/// 화면 세로 절반의 탄젠트 (세로 시야 약 38 도)
const TAN_HALF: f64 = 0.3443;
/// 좌우로 돌릴 수 있는 끝 (0.1 도)
pub const YAW_MAX: i32 = 1000;
/// 이름표 자리 이름 (이 차례로 [`Room::points`] 가 돌려준다)
pub const POINTS: [&str; 15] = [
    "body", "hd", "fd1", "fd2", "tape", "midi1", "midi2", "midi3", "exp1", "exp2", "s1", "s2",
    "mouse", "joy1", "joy2",
];

fn rd(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

fn sqrt(x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut y = f64::from_bits((x.to_bits() >> 1) + 0x1ff8_0000_0000_0000);
    for _ in 0..5 {
        y = 0.5 * (y + x / y);
    }
    y
}

/// 아크탄젠트(라디안). 반각 공식으로 두 번 줄인 뒤 급수 — 여기서 쓰는 범위(|t| < 3)에서 오차 1e-9 아래
fn atan(t: f64) -> f64 {
    let h = |t: f64| t / (1.0 + sqrt(1.0 + t * t));
    let x = h(h(t));
    let x2 = x * x;
    let mut sum = 0.0;
    for n in (0..8).rev() {
        sum = 1.0 / f64::from(2 * n + 1) - x2 * sum;
    }
    4.0 * x * sum
}

/// (sin, cos) — 라디안, |x| < 1.6 에서만 씀
fn sincos(x: f64) -> (f64, f64) {
    let x2 = x * x;
    let s = x
        * (1.0
            - x2 / 6.0
                * (1.0 - x2 / 20.0 * (1.0 - x2 / 42.0 * (1.0 - x2 / 72.0 * (1.0 - x2 / 110.0)))));
    let c = 1.0
        - x2 / 2.0
            * (1.0 - x2 / 12.0 * (1.0 - x2 / 30.0 * (1.0 - x2 / 56.0 * (1.0 - x2 / 90.0))));
    (s, c)
}

/// 파일 머리에서 읽은 값
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Info {
    /// 큰 그림 크기
    pub w: u32,
    pub h: u32,
    /// 큰 그림의 초점 거리(화소), 왼쪽 끝의 각도(도), 맨 윗줄의 탄젠트, 1 도의 화소 수
    f: f64,
    a0: f64,
    top: f64,
    ppd: f64,
    pub n_layers: u32,
    pub n_points: u32,
    /// 큰 그림 자료가 시작하는 곳 (= 앞부분 크기)
    pub pano_off: u32,
    /// 모니터 화면 칸 (x, y, w, h)과 표 위치
    scr: [u32; 5],
    /// 조각들이 닿는 칸 (x, y, w, h)
    uni: [u32; 4],
}

impl Info {
    /// 파일 앞 [`HEAD0`] 바이트를 읽는다. 꼴이 다르거나 값이 말이 안 되면 `None`
    pub fn parse(b: &[u8]) -> Option<Info> {
        if b.get(..8)? != b"X86ROOM1" {
            return None;
        }
        let g = |o| rd(b, o);
        let i = Info {
            w: g(8)?,
            h: g(12)?,
            f: f64::from(g(16)?) / 1000.0,
            a0: f64::from(g(20)? as i32) / 1000.0,
            top: f64::from(g(24)?) / 1e6,
            ppd: f64::from(g(28)?),
            n_layers: g(32)?,
            n_points: g(36)?,
            pano_off: g(40)?,
            scr: [g(48)?, g(52)?, g(56)?, g(60)?, g(64)?],
            uni: [g(68)?, g(72)?, g(76)?, g(80)?],
        };
        let inside = |x: u32, y: u32, w: u32, h: u32| {
            x.checked_add(w).is_some_and(|r| r <= i.w) && y.checked_add(h).is_some_and(|r| r <= i.h)
        };
        let tables = HEAD0 as u64 + u64::from(i.n_layers) * 32 + u64::from(i.n_points) * 20;
        let ok = (256..=16384).contains(&i.w)
            && (128..=4096).contains(&i.h)
            && i.f > 100.0
            && i.ppd >= 1.0
            && i.n_layers <= 64
            && i.n_points <= 64
            && u64::from(i.pano_off) >= tables
            && i.pano_off <= 64 << 20
            && inside(i.scr[0], i.scr[1], i.scr[2], i.scr[3])
            && inside(i.uni[0], i.uni[1], i.uni[2], i.uni[3]);
        ok.then_some(i)
    }
    /// 큰 그림 화소 수
    pub fn pano_px(&self) -> usize {
        self.w as usize * self.h as usize
    }
    /// 조각들이 닿는 칸의 화소 수 (바탕을 떠 둘 자리 크기)
    pub fn bak_px(&self) -> usize {
        self.uni[2] as usize * self.uni[3] as usize
    }
    /// 파일 전체 크기
    pub fn file_len(&self) -> u64 {
        u64::from(self.pano_off) + self.pano_px() as u64 * 3
    }
    fn fv(h: u32) -> f64 {
        f64::from(h.max(2)) / 2.0 / TAN_HALF
    }
}

/// 보는 방향: 좌우(0.1 도, + = 오른쪽)와 위아래(화면 가운데의 탄젠트 × 1000, − = 아래)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub yaw: i32,
    pub tilt: i32,
}

impl Look {
    /// 처음 자리: 정면, 책상을 살짝 내려다봄
    pub const HOME: Look = Look { yaw: 0, tilt: -285 };
}

/// 조각 하나: 이름, 자리, 자료(화소마다 R G B M)
fn layer<'h>(i: &Info, head: &'h [u8], k: u32) -> Option<(&'h str, [u32; 4], &'h [u8])> {
    let o = HEAD0 + k as usize * 32;
    let name = head.get(o..o + 12)?;
    let n = name.iter().position(|&c| c == 0).unwrap_or(12);
    let r = [rd(head, o + 12)?, rd(head, o + 16)?, rd(head, o + 20)?, rd(head, o + 24)?];
    let off = rd(head, o + 28)? as usize;
    let (ux, uy, uw, uh) = (i.uni[0], i.uni[1], i.uni[2], i.uni[3]);
    // 조각은 떠 둔 칸 안에 있어야 한다 (밖이면 지울 수 없으니 버림)
    // 파일 값은 믿지 않는다: 덧셈·곱셈이 넘치면 버림 (release 는 넘침 검사가 꺼져 있음)
    let inside = |p: u32, len: u32, from: u32, span: u32| p >= from && p.checked_add(len).zip(from.checked_add(span)).is_some_and(|(a, b)| a <= b);
    if !inside(r[0], r[2], ux, uw) || !inside(r[1], r[3], uy, uh) {
        return None;
    }
    let size = (r[2] as usize).checked_mul(r[3] as usize)?.checked_mul(4)?;
    let data = head.get(off..off.checked_add(size)?)?;
    Some((core::str::from_utf8(&name[..n]).ok()?, r, data))
}

/// 구운 방 하나: 파일 앞부분·큰 그림·떠 둔 바탕·화면 그림과 표를 빌려 쓴다 (모두 부르는 쪽이 잡아 준 자리)
pub struct Room<'a> {
    pub info: Info,
    head: &'a mut [u8],
    pano: &'a mut [u32],
    bak: &'a mut [u32],
    out: &'a mut [u32],
    tab: &'a mut [i32],
    bgr: bool,
    /// 지금까지 받은 파일 바이트 수와 끝났나·실패했나
    got: u64,
    failed: bool,
    /// 잇달아 실패한 읽기 수 (USB 가 바쁘면 실패가 올 수 있어 바로 포기하지 않는다)
    miss: u32,
    backed: bool,
    /// 겹쳐 둔 구성 (조각 비트와 화면 번호)
    scene: Option<(u64, u32)>,
    /// 보는 방향
    pub look: Look,
    /// 지금 화면 그림이 그려진 상태 (방향, 크기, 장면 번호)와 곱게 다듬은 줄 수
    drawn: Option<(Look, u32, u32, u32)>,
    fine_y: u32,
    gen_: u32,
    id: u32,
}

impl<'a> Room<'a> {
    /// `out` 은 화면 그림 자리(가장 큰 칸의 화소 수), `tab` 은 그 폭 × 3 이상
    pub fn new(
        info: Info,
        head: &'a mut [u8],
        pano: &'a mut [u32],
        bak: &'a mut [u32],
        out: &'a mut [u32],
        tab: &'a mut [i32],
        bgr: bool,
    ) -> Option<Self> {
        if head.len() < info.pano_off as usize || pano.len() < info.pano_px() || bak.len() < info.bak_px() {
            return None;
        }
        Some(Self {
            info,
            head,
            pano,
            bak,
            out,
            tab,
            bgr,
            got: 0,
            failed: false,
            miss: 0,
            backed: false,
            scene: None,
            look: Look::HOME,
            drawn: None,
            fine_y: 0,
            gen_: 0,
            id: 0,
        })
    }

    /// 다 받았나
    pub fn ready(&self) -> bool {
        self.backed
    }
    /// 읽다가 실패했나 (그러면 옛 그림으로)
    pub fn failed(&self) -> bool {
        self.failed
    }
    /// 잇달아 실패한 읽기 수 (0 = 방금 읽기는 됨). [`MISS_MAX`] 번이면 포기([`Room::failed`])
    pub fn misses(&self) -> u32 {
        self.miss
    }
    /// 받은 바이트 수 (기록용)
    pub fn got(&self) -> u64 {
        self.got
    }
    /// 포기한 것을 되돌려 이어서 받게 한다 (창을 다시 열 때)
    pub fn retry(&mut self) {
        if !self.backed {
            self.failed = false;
            self.miss = 0;
        }
    }
    /// 받은 양 (0~100)
    pub fn percent(&self) -> u32 {
        (self.got * 100 / self.info.file_len().max(1)) as u32
    }

    /// 파일을 조금 더 받는다. `read(위치, 자리)` = 그 위치부터 자리 크기만큼(더 적어도 됨) 읽고 읽은 수.
    /// `more()` 가 참인 동안만 조각을 더 읽는다 (적어도 한 조각). `chunk` 는 읽기 한 번의 자리 (3 의 배수로 잘라 씀)
    pub fn load_step(
        &mut self,
        read: &mut dyn FnMut(u64, &mut [u8]) -> Option<usize>,
        chunk: &mut [u8],
        more: &mut dyn FnMut() -> bool,
    ) {
        if self.backed || self.failed {
            return;
        }
        let (head_len, total) = (u64::from(self.info.pano_off), self.info.file_len());
        let cl = chunk.len() / 3 * 3;
        if cl == 0 {
            self.failed = true;
            return;
        }
        loop {
            if self.got < head_len {
                let (a, b) = (self.got as usize, (self.got as usize + cl).min(head_len as usize));
                match read(self.got, &mut self.head[a..b]) {
                    Some(n) if n > 0 && n <= b - a => {
                        self.got += n as u64;
                        self.miss = 0;
                    }
                    _ => return self.missed(),
                }
                if self.got == head_len && Info::parse(self.head) != Some(self.info) {
                    self.failed = true;
                }
            } else if self.got < total {
                let done = (self.got - head_len) as usize;
                let want = (cl as u64).min(total - self.got) as usize;
                match read(self.got, &mut chunk[..want]) {
                    // 화소 경계에서 끊어 받는다 (남는 1~2 바이트는 다음에 다시 읽음)
                    Some(n) if n >= 3 && n <= want => {
                        let px = n / 3;
                        self.put(done / 3, &chunk[..px * 3]);
                        self.got += px as u64 * 3;
                        self.miss = 0;
                    }
                    _ => return self.missed(),
                }
            }
            if self.failed {
                return;
            }
            if self.got >= total {
                self.backup();
                return;
            }
            if !more() {
                return;
            }
        }
    }

    /// 그만 읽는다 (읽기가 오래 막힐 때 — 옛 그림으로, 창을 다시 열면 [`Room::retry`])
    pub fn give_up(&mut self) {
        self.failed = true;
    }

    /// 읽기 한 번 실패: 이번 걸음은 그만두고, [`MISS_MAX`] 번 잇달아 실패하면 포기
    fn missed(&mut self) {
        self.miss += 1;
        if self.miss >= MISS_MAX {
            self.failed = true;
        }
    }

    /// 큰 그림의 `px0` 번째 화소부터 RGB 자료를 넣는다
    fn put(&mut self, px0: usize, data: &[u8]) {
        let bgr = self.bgr;
        if let Some(dst) = self.pano.get_mut(px0..) {
            for (d, s) in dst.iter_mut().zip(data.as_chunks::<3>().0) {
                *d = if bgr {
                    u32::from(s[0]) << 16 | u32::from(s[1]) << 8 | u32::from(s[2])
                } else {
                    u32::from(s[2]) << 16 | u32::from(s[1]) << 8 | u32::from(s[0])
                };
            }
        }
    }

    /// 조각들이 닿는 칸의 바탕을 떠 둔다 (다 받은 뒤 한 번)
    fn backup(&mut self) {
        let [ux, uy, uw, uh] = self.info.uni.map(|v| v as usize);
        let w = self.info.w as usize;
        for y in 0..uh {
            let s = (uy + y) * w + ux;
            self.bak[y * uw..(y + 1) * uw].copy_from_slice(&self.pano[s..s + uw]);
        }
        self.backed = true;
    }

    /// 꽂힌 기기와 지금 MSX 화면을 큰 그림에 겹친다. `want(이름)` = 그 조각을 올리나, `thumb` = (화소 `u32` 를 바이트 4 개씩, 폭, 높이, 번호).
    /// 구성과 화면 번호가 지난번과 같으면 아무것도 안 한다. 겹친 화소가 약 80 만 개라 1 ms 남짓
    pub fn set_scene(&mut self, want: &mut dyn FnMut(&str) -> bool, thumb: Option<(&[u8], u32, u32, u32)>) {
        if !self.backed {
            return;
        }
        let mut mask = 0u64;
        for k in 0..self.info.n_layers {
            if let Some((name, _, _)) = layer(&self.info, self.head, k)
                && want(name)
            {
                mask |= 1 << k;
            }
        }
        let key = (mask, thumb.map_or(0, |t| t.3.wrapping_add(1)));
        if self.scene == Some(key) {
            return;
        }
        self.scene = Some(key);
        self.gen_ = self.gen_.wrapping_add(1);
        let w = self.info.w as usize;
        // 바탕으로 되돌리고
        let [ux, uy, uw, uh] = self.info.uni.map(|v| v as usize);
        for y in 0..uh {
            let s = (uy + y) * w + ux;
            self.pano[s..s + uw].copy_from_slice(&self.bak[y * uw..(y + 1) * uw]);
        }
        // 조각을 뒤에서 앞으로: 나온 색 = 밑 색 × M/255 + 색
        let (sr, sb) = if self.bgr { (16, 0) } else { (0, 16) };
        for k in 0..self.info.n_layers {
            if mask >> k & 1 == 0 {
                continue;
            }
            let Some((_, r, data)) = layer(&self.info, self.head, k) else {
                continue;
            };
            let (lw, lx, ly) = (r[2] as usize, r[0] as usize, r[1] as usize);
            for (y, row) in data.chunks_exact(lw.max(1) * 4).enumerate() {
                let s = (ly + y) * w + lx;
                for (d, p) in self.pano[s..s + lw].iter_mut().zip(row.as_chunks::<4>().0) {
                    let m = u32::from(p[3]);
                    if m == 255 && p[0] | p[1] | p[2] == 0 {
                        continue;
                    }
                    let ch = |sh: u32, c: u8| (((*d >> sh & 255) * m + 127) / 255 + u32::from(c)).min(255) << sh;
                    *d = ch(sr, p[0]) | ch(8, p[1]) | ch(sb, p[2]);
                }
            }
        }
        // 모니터 속 지금 MSX 화면
        if let Some((tp, tw, th, _)) = thumb {
            let [sx, sy, sw, sh, off] = self.info.scr.map(|v| v as usize);
            if let Some(map) = self.head.get(off..off + sw * sh * 4) {
                for (q, uv) in map.as_chunks::<4>().0.iter().enumerate() {
                    let (u, v) = (u32::from(u16::from_le_bytes([uv[0], uv[1]])), u32::from(u16::from_le_bytes([uv[2], uv[3]])));
                    if u == 0xffff {
                        continue;
                    }
                    let t = (((v * th) >> 16) * tw + ((u * tw) >> 16)) as usize * 4;
                    if let (Some(b), Some(d)) = (tp.get(t..t + 4), self.pano.get_mut((sy + q / sw) * w + sx + q % sw)) {
                        *d = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                    }
                }
            }
        }
    }

    /// 고개를 돌린다 (끝에서 멈춤). `w × h` = 화면 그림 크기
    pub fn turn(&mut self, dyaw: i32, dtilt: i32, w: u32, h: u32) {
        let i = &self.info;
        let fv = Info::fv(h);
        let half = atan(f64::from(w) / 2.0 / fv).to_degrees();
        // 좌우: 큰 그림의 끝을 넘지 않게, 위아래: 화면 위·아래 끝이 그림 안에 있게
        let span = f64::from(i.w) / i.ppd;
        let ymax = (((-i.a0).min(span + i.a0) - half - 0.5) * 10.0) as i32;
        let ymax = ymax.clamp(0, YAW_MAX);
        let bot = f64::from(i.h) / i.f - i.top;
        let (tmin, tmax) = (((TAN_HALF - bot) * 1000.0) as i32 + 4, ((i.top - TAN_HALF) * 1000.0) as i32 - 4);
        self.look.yaw = (self.look.yaw + dyaw).clamp(-ymax, ymax);
        self.look.tilt = (self.look.tilt + dtilt).clamp(tmin.min(tmax), tmax);
    }

    /// 보는 방향에 맞는 표를 만든다: 화면 칸마다 (큰 그림의 칸 × 256, 첫 줄의 줄 번호 × 65536, 한 줄 내려갈 때 더할 값)
    fn table(&mut self, w: u32, h: u32) {
        let i = self.info;
        let fv = Info::fv(h);
        let (yaw, ct) = (f64::from(self.look.yaw) / 10.0, f64::from(self.look.tilt) / 1000.0);
        for x in 0..w as usize {
            let t = (x as f64 + 0.5 - f64::from(w) / 2.0) / fv;
            let c = 1.0 / sqrt(1.0 + t * t);
            let col = ((yaw + atan(t).to_degrees() - i.a0) * i.ppd * 256.0 - 128.0) as i64;
            let k = c * i.f / fv;
            let base = (i.top - ct * c) * i.f + (0.5 - f64::from(h) / 2.0) * k;
            self.tab[x * 3] = col.clamp(0, (i64::from(i.w) - 1) * 256) as i32;
            self.tab[x * 3 + 1] = ((base - 0.5) * 65536.0) as i32;
            self.tab[x * 3 + 2] = (k * 65536.0) as i32;
        }
    }

    /// 줄 `y0..y1` 을 그린다. `step` 2 = 초벌(두 칸에 한 번 가까운 점을 찾아 2×2 로 채움), 1 = 고운 판(이웃 네 점을 거리만큼 섞음)
    fn rows(&mut self, w: u32, h: u32, y0: u32, y1: u32, step: u32) {
        let (pw, ph) = (self.info.w as usize, self.info.h as i32);
        let w = w as usize;
        let pano = &self.pano[..pw * ph as usize];
        // 두 색을 t/256 만큼 섞는다 (빨강·파랑과 초록을 따로)
        let mix = |a: u32, b: u32, t: u32| {
            let rb = ((a & 0xff_00ff) * (256 - t) + (b & 0xff_00ff) * t) >> 8 & 0xff_00ff;
            let g = ((a & 0xff00) * (256 - t) + (b & 0xff00) * t) >> 8 & 0xff00;
            rb | g
        };
        let mut y = y0;
        while y < y1.min(h) {
            let (rows, yi) = (self.out[y as usize * w..].split_at_mut(w), y as i32);
            let (cur, rest) = rows;
            let mut x = 0;
            while x < w {
                let (cf, base, k) = (self.tab[x * 3] as u32, self.tab[x * 3 + 1], self.tab[x * 3 + 2]);
                let rf = (base + yi * k).clamp(0, (ph - 1) << 16) as u32;
                let (col, r) = ((cf >> 8) as usize, (rf >> 16) as usize);
                if step == 1 {
                    let (c2, r2) = ((col + 1).min(pw - 1), (r + 1).min(ph as usize - 1));
                    let (tx, ty) = (cf & 255, rf >> 8 & 255);
                    let top = mix(pano[r * pw + col], pano[r * pw + c2], tx);
                    let bot = mix(pano[r2 * pw + col], pano[r2 * pw + c2], tx);
                    cur[x] = mix(top, bot, ty);
                    x += 1;
                    continue;
                }
                // 초벌: 가장 가까운 점 (표의 값은 점 가운데 기준이라 반 칸을 더해 내림)
                let p = pano[(((rf + 0x8000) >> 16) as usize).min(ph as usize - 1) * pw + (((cf + 128) >> 8) as usize).min(pw - 1)];
                cur[x] = p;
                if x + 1 < w {
                    cur[x + 1] = p;
                }
                if y + 1 < h {
                    rest[x] = p;
                    if x + 1 < w {
                        rest[x + 1] = p;
                    }
                }
                x += 2;
            }
            y += step;
        }
    }

    /// 한 프레임의 그리기: 방향·크기·장면이 바뀌었으면 초벌을 한 번에, 그대로면 고운 판을 `more()` 가 참인 동안 줄 묶음씩 이어서.
    /// 화면 그림이 바뀌었으면 참 (그때만 화면에 다시 올리면 된다)
    pub fn frame(&mut self, w: u32, h: u32, more: &mut dyn FnMut() -> bool) -> bool {
        if w < 16 || h < 16 || self.out.len() < (w * h) as usize || self.tab.len() < w as usize * 3 || !self.backed {
            return false;
        }
        self.turn(0, 0, w, h); // 크기가 바뀌었을 때도 끝을 넘지 않게
        let key = (self.look, w, h, self.gen_);
        if self.drawn != Some(key) {
            self.drawn = Some(key);
            self.table(w, h);
            self.rows(w, h, 0, h, 2);
            self.fine_y = 0;
            self.id = self.id.wrapping_add(1);
            return true;
        }
        if self.fine_y >= h {
            return false;
        }
        while self.fine_y < h {
            let y1 = (self.fine_y + 24).min(h);
            self.rows(w, h, self.fine_y, y1, 1);
            self.fine_y = y1;
            if !more() {
                break;
            }
        }
        self.id = self.id.wrapping_add(1);
        true
    }

    /// 곱게 다 그렸나
    pub fn settled(&self) -> bool {
        self.drawn.is_some_and(|d| self.fine_y >= d.2)
    }

    /// 화면 그림 (화면 화소 값, 폭, 높이, 바뀔 때마다 달라지는 번호)
    pub fn image(&self) -> Option<(&[u32], u32, u32, u32)> {
        let (_, w, h, _) = self.drawn?;
        Some((&self.out[..(w * h) as usize], w, h, self.id))
    }

    /// 이름표 자리 [`POINTS`] 를 지금 화면 그림 위의 점으로 (안 보이면 `None`)
    pub fn points(&self) -> [Option<(i32, i32)>; POINTS.len()] {
        let mut o = [None; POINTS.len()];
        let Some((look, w, h, _)) = self.drawn else {
            return o;
        };
        let i = &self.info;
        let fv = Info::fv(h);
        let base = HEAD0 + i.n_layers as usize * 32;
        for k in 0..i.n_points as usize {
            let q = base + k * 20;
            let Some(name) = self.head.get(q..q + 12) else {
                break;
            };
            let n = name.iter().position(|&c| c == 0).unwrap_or(12);
            let Some(slot) = POINTS.iter().position(|p| p.as_bytes() == &name[..n]) else {
                continue;
            };
            let (Some(col), Some(row)) = (rd(self.head, q + 12), rd(self.head, q + 16)) else {
                continue;
            };
            let a = f64::from(col as i32) / i.ppd + i.a0 - f64::from(look.yaw) / 10.0;
            if !(-75.0..=75.0).contains(&a) {
                continue;
            }
            let (s, c) = sincos(a.to_radians());
            let x = f64::from(w) / 2.0 + fv * s / c;
            let t = (i.top - f64::from(row as i32) / i.f) / c;
            let y = f64::from(h) / 2.0 + (f64::from(look.tilt) / 1000.0 - t) * fv;
            if x >= 0.0 && y >= 0.0 && x < f64::from(w) && y < f64::from(h) {
                o[slot] = Some((x as i32, y as i32));
            }
        }
        o
    }
}

