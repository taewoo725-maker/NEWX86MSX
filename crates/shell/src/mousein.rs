// made in Kim.T.W. 수정일 : 2026-12-19
//! 마우스 입력 — 9.0.23 `kernel/fe.c` 의 `mouse_frame`(MSX 마우스 쪽)·`mouse_wanted_off`·`mouse_is_ps2` 와 `uefi/main.c` 의 마우스 합치기
//! (`plat_mouse_read`·`plat_mouse_dev`·`plat_mouse_set`)에 해당하는 순수한 계산.
//!
//! - [`MouseSet`]: 연결된 마우스·터치패드 장치(최대 [`MAX_DEV`])마다 이동량을 쌓고, 사용 안 함(`MouseOff`·`TouchpadUse`)을 반영해 합쳐 가져간다.
//! - [`MsxMouse`]: 합친 이동량을 MSX 마우스 값으로 바꾼다 — 감도·좌우/상하 뒤집기·화면 비율 보정·소수 모으기·단추 잠금 (9.0.23 `mouse_frame` 의 `msx_mode` 가지).
//!
//! MSX 화면 위에서는 늘 MSX 마우스 (PC 포인터는 F10 메뉴·창 안에서만 쓰며, 마우스로 메뉴를 여는 길은 없다).

/// 마우스 장치 수 상한 (9.0.23 `mouse_dev` 목록은 8 개까지 봄)
pub const MAX_DEV: usize = 8;

/// 장치 종류. 이름·"터치패드 취급"(처음엔 다른 마우스가 있으면 끔 — 9.0.23 `mouse_is_ps2`)이 종류로 정해진다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DevKind {
    /// 부팅 USB 를 넘겨받아 직접 읽는 HID 부트 마우스
    UsbOwn,
    /// 펌웨어 USB 길에서 HID 보고를 직접 받는 마우스
    UsbHid,
    /// 펌웨어 마우스 드라이버(Simple Pointer)가 붙은 USB 마우스
    UsbFirmware,
    /// USB 가 아닌 펌웨어 포인터 (I2C 터치패드 등)
    FirmwareTouchpad,
    /// PS/2 마우스·터치패드 (8042 보조 포트)
    Ps2,
    /// I2C 터치패드 (HID over I2C 직접 읽기)
    I2c,
}

impl DevKind {
    /// 목록에 보이는 이름 (9.0.23 `mouse_usb_dev`·`ptr_drv`)
    pub fn name(self) -> &'static str {
        match self {
            Self::UsbOwn | Self::UsbHid => "USB mouse",
            Self::UsbFirmware => "USB mouse (firmware)",
            Self::FirmwareTouchpad => "Firmware touchpad",
            Self::Ps2 => "PS/2 mouse / touchpad",
            Self::I2c => "I2C touchpad",
        }
    }

    /// 터치패드 취급 (`TouchpadUse` 로 한꺼번에 켜고 끔): PS/2 · 펌웨어 터치패드 · I2C (9.0.23 `mouse_is_ps2`: 이름이 `PS/`·`Fir`·`I2C` 로 시작)
    pub fn is_touchpad(self) -> bool {
        matches!(self, Self::Ps2 | Self::FirmwareTouchpad | Self::I2c)
    }
}

#[derive(Debug, Clone, Copy)]
struct Dev {
    kind: DevKind,
    /// 같은 종류 안의 번호 (예: 둘째 USB 마우스)
    id: u8,
    off: bool,
    dx: i32,
    dy: i32,
    dz: i32,
    btn: u8,
}

/// 마우스 장치 모음
#[derive(Debug, Clone, Copy)]
pub struct MouseSet {
    dev: [Option<Dev>; MAX_DEV],
    /// 지난번 목록 수 (바뀌면 사용/비사용을 다시 적용)
    last_n: i32,
    /// 마지막으로 움직이거나 눌린 (사용 중인) 장치 종류 — 입력 장치 창의 시험 칸
    moved: Option<DevKind>,
}

impl Default for MouseSet {
    fn default() -> Self {
        Self::new()
    }
}

impl MouseSet {
    pub const fn new() -> Self {
        Self {
            dev: [None; MAX_DEV],
            last_n: -1,
            moved: None,
        }
    }

    /// 장치를 등록(이미 있으면 그대로). 자리가 없으면 `false`.
    pub fn add(&mut self, kind: DevKind, id: u8) -> bool {
        if self
            .dev
            .iter()
            .flatten()
            .any(|d| d.kind == kind && d.id == id)
        {
            return true;
        }
        match self.dev.iter_mut().find(|s| s.is_none()) {
            Some(s) => {
                *s = Some(Dev {
                    kind,
                    id,
                    off: false,
                    dx: 0,
                    dy: 0,
                    dz: 0,
                    btn: 0,
                });
                true
            }
            None => false,
        }
    }

    /// 장치가 뽑힘
    pub fn remove(&mut self, kind: DevKind, id: u8) {
        for s in &mut self.dev {
            if s.is_some_and(|d| d.kind == kind && d.id == id) {
                *s = None;
            }
        }
    }

    /// 이동량·단추를 쌓는다 (이동은 더하고 단추는 마지막 값)
    pub fn feed(&mut self, kind: DevKind, id: u8, dx: i32, dy: i32, dz: i32, buttons: u8) {
        if let Some(d) = self
            .dev
            .iter_mut()
            .flatten()
            .find(|d| d.kind == kind && d.id == id)
        {
            d.dx = d.dx.saturating_add(dx);
            d.dy = d.dy.saturating_add(dy);
            d.dz = d.dz.saturating_add(dz);
            d.btn = buttons;
            if !d.off && (dx != 0 || dy != 0 || dz != 0 || buttons != 0) {
                self.moved = Some(kind);
            }
        }
    }

    /// 마지막으로 움직이거나 눌린 장치 종류
    pub fn moved(&self) -> Option<DevKind> {
        self.moved
    }

    /// 등록된 장치 수
    pub fn count(&self) -> usize {
        self.dev.iter().flatten().count()
    }

    /// n 번째 장치의 (종류, 번호, 사용 안 함)
    pub fn get(&self, n: usize) -> Option<(DevKind, u8, bool)> {
        self.dev
            .iter()
            .flatten()
            .nth(n)
            .map(|d| (d.kind, d.id, d.off))
    }

    /// n 번째 장치의 사용/비사용 (9.0.23 `mouse_set`)
    pub fn set_off(&mut self, n: usize, off: bool) {
        if let Some(d) = self.dev.iter_mut().flatten().nth(n) {
            d.off = off;
        }
    }

    /// 쌓인 이동량을 모두 가져가며 (연결·사용 중인 장치 수, dx, dy, dz, 단추) 를 돌려준다. 사용 안 함 장치는 움직임을 버린다 (9.0.23 `mouse_usb_read`).
    pub fn take(&mut self) -> (usize, i32, i32, i32, u8) {
        let (mut c, mut x, mut y, mut z, mut b) = (0, 0i32, 0i32, 0i32, 0u8);
        for d in self.dev.iter_mut().flatten() {
            let (a, bb, cc) = (d.dx, d.dy, d.dz);
            d.dx = 0;
            d.dy = 0;
            d.dz = 0;
            if d.off {
                continue;
            }
            c += 1;
            x = x.saturating_add(a);
            y = y.saturating_add(bb);
            z = z.saturating_add(cc);
            b |= d.btn;
        }
        (c, x, y, z, b)
    }

    /// 마우스가 꽂히거나 뽑혀 수가 바뀌었으면 기억한 사용/비사용(`MouseOff` 비트, `TouchpadUse`)을 다시 적용 (9.0.23 `mouse_frame` 앞머리, `mouse_wanted_off`).
    /// `touchpad` = `TouchpadUse` (`None` = 처음: 다른 마우스가 있으면 끔), `off_mask` = `MouseOff` (n 번째 장치 = 비트 n). 적용했으면 `true`.
    pub fn apply_prefs(&mut self, touchpad: Option<bool>, off_mask: u8) -> bool {
        let n = self.count() as i32;
        if n == self.last_n {
            return false;
        }
        self.last_n = n;
        for (k, d) in self.dev.iter_mut().flatten().enumerate() {
            d.off = if d.kind.is_touchpad() {
                match touchpad {
                    None => n > 1,
                    Some(on) => !on,
                }
            } else {
                (off_mask >> k) & 1 != 0
            };
        }
        true
    }

    /// 설정이 바뀌었으니 다음 [`MouseSet::apply_prefs`] 가 다시 적용하게 한다
    pub fn reset_prefs(&mut self) {
        self.last_n = -1;
    }

    /// 사용 안 함 비트 모음 (n 번째 장치 = 비트 n, 터치패드는 뺌) — 설정 저장용
    pub fn off_mask(&self) -> u8 {
        self.dev
            .iter()
            .flatten()
            .enumerate()
            .fold(0u8, |m, (k, d)| {
                if k < 8 && !d.kind.is_touchpad() && d.off {
                    m | (1 << k)
                } else {
                    m
                }
            })
    }

    /// 터치패드 취급 장치가 있으면 그것들이 다 꺼져 있나 (없으면 `None`)
    pub fn touchpad_off(&self) -> Option<bool> {
        let mut any = false;
        let mut all_off = true;
        for d in self.dev.iter().flatten().filter(|d| d.kind.is_touchpad()) {
            any = true;
            all_off &= d.off;
        }
        any.then_some(all_off)
    }
}

/// 마우스 설정 (9.0.23 `MouseSens`·`MouseUse`·`MouseInvX`·`MouseInvY`·`MouseLock`·`MouseWheel`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseCfg {
    /// 감도 % (25~400)
    pub sens: i32,
    /// 마우스 사용
    pub on: bool,
    pub inv_x: bool,
    pub inv_y: bool,
    /// 수동 잠금 (PC 포인터로 안 나감 — R 은 PC 포인터가 없어 효과 없음, 키만 보관)
    pub lock: bool,
    /// 휠 한 칸 = 몇 줄 (1~5, 창 안에서만 — R 은 창 마우스가 없어 보관만)
    pub wheel: i32,
}

impl MouseCfg {
    pub const fn new() -> Self {
        Self {
            sens: 100,
            on: true,
            inv_x: false,
            inv_y: false,
            lock: false,
            wheel: 1,
        }
    }
}

impl Default for MouseCfg {
    fn default() -> Self {
        Self::new()
    }
}

/// 합친 이동량 → MSX 마우스 값 (9.0.23 `mouse_frame`)
#[derive(Debug, Clone, Copy, Default)]
pub struct MsxMouse {
    acc_x: i64,
    acc_y: i64,
}

/// MSX 쪽으로 보낼 값
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MsxMove {
    /// `Dev::mouse_input` 에 그대로 넣는 이동량 (그쪽이 부호를 뒤집어 쌓음 — 9.0.23 `mouse_cx -= wx`)
    pub dx: i32,
    pub dy: i32,
    /// MSX 마우스 단추 (비트 0 왼쪽, 1 오른쪽)
    pub buttons: u8,
}

impl MsxMouse {
    pub const fn new() -> Self {
        Self { acc_x: 0, acc_y: 0 }
    }

    /// 가로 점 모양 보정 (9.0.23 4.0.4): 화면 가로 비율(정사각·TV·화면 가득)이 달라도 MSX 포인터가 같은 길이를 움직이게.
    /// `out_w`·`out_h` = 화면에 그린 MSX 화면 크기, `hres` = 가로 점 수(256 / 512), `frame_lines` = 틀 줄 수(212).
    pub fn kx(out_w: u32, out_h: u32, hres: u32, frame_lines: u32) -> i64 {
        let kx = if out_w != 0 {
            i64::from(out_h) * i64::from(hres) * 65536 / (i64::from(frame_lines) * i64::from(out_w))
        } else {
            65536
        };
        kx.clamp(8192, 524_288)
    }

    /// 프레임마다 한 번. `dx`·`dy` = 이번에 합친 이동량, `b` = 단추 비트, `kx` = [`MsxMouse::kx`], `hold` = 메뉴·창에서 누르기 시작한 단추를 뗄 때까지
    /// 막는 상태([`MsxMouse::hold`] 갱신 결과). 소수 부분은 버리지 않고 모아 둬서 느린 움직임(1~2 카운트)도 빠짐없이 전달한다.
    pub fn step(
        &mut self,
        cfg: &MouseCfg,
        dx: i32,
        dy: i32,
        b: u8,
        kx: i64,
        hold: bool,
    ) -> MsxMove {
        let sens = i64::from(cfg.sens);
        self.acc_x += i64::from(if cfg.inv_x { -dx } else { dx }) * sens * kx / 100;
        self.acc_y += i64::from(if cfg.inv_y { -dy } else { dy }) * sens * 65536 / 100;
        let (wx, wy) = (self.acc_x >> 16, self.acc_y >> 16);
        self.acc_x -= wx << 16;
        self.acc_y -= wy << 16;
        MsxMove {
            dx: wx as i32,
            dy: wy as i32,
            buttons: if hold { 0 } else { b & 3 },
        }
    }

    /// 단추 잡기 갱신 (9.0.23 `btn_hold`): 메뉴·창이 떠 있으면 누른 동안 막고, 아니면 뗄 때까지 풀림
    pub fn hold(prev: bool, ui: bool, b: u8) -> bool {
        if ui { b != 0 } else { prev && b != 0 }
    }
}

