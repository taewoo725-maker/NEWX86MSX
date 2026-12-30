// made in Kim.T.W. 수정일 : 2026-12-30
//! 입력 장치 모음 (껍데기 본체용) — 마우스·터치패드·게임패드·키보드 조이스틱을 한 곳에서 받아 MSX 포트 값으로 바꾼다.
//!
//! 9.0.23 `uefi/main.c`(`plat_mouse_read`·`ptr_drv`)·`usbmouse.c`·`usbpad.c`·`kernel/fe.c`(`mouse_frame`·`update_joystick`)에 해당한다.
//! 순수한 계산은 `shell::joyin`·`shell::mousein`·`usb_host::hidmouse`·`usb_host::hidpad`(9.0.23 C 와 같은 입력열에서 같은 값 — 기준 도구로 비교)이고,
//! 여기는 펌웨어(`hal::uefi::hidin`·`hal::uefi::ps2`)에서 받은 사건을 그 계산에 붙이는 얇은 접착이다.

use hal::BspToken;
use hal::uefi::hidin::{self, Class, Event, IfaceInfo};
use shell::inputcfg::InputCfg;
use shell::inputwin::InputState;
use shell::joyin::{Joy, JoyOut};
use shell::mousein::{DevKind, MouseCfg, MouseSet, MsxMouse, MsxMove};
use usb_host::hidmouse::{HidMouse, MouseMove, Ps2Mouse};
use usb_host::hidpad::{HidPad, PadType};

/// 펌웨어 길 자리(`hidin`)마다 기억하는 해석기
#[derive(Clone, Copy)]
#[allow(clippy::large_enum_variant)] // 고정 배열 자리(힙 없음) — 상자로 싸지 않는다
enum Slot {
    Empty,
    Mouse(HidMouse),
    Pad(HidPad),
    Pointer,
}

/// 입력 장치 모음
pub struct InputDevs {
    /// 조이스틱·마우스 설정과 장치 목록 (입력 장치 창이 바꿈)
    pub st: InputState,
    xlat: MsxMouse,
    slots: [Slot; hidin::MAX_SLOT],
    /// 펌웨어 길 패드의 마지막 `PAD_*` 비트 (자리마다)
    pad_bits: [u8; hidin::MAX_SLOT],
    /// 펌웨어 길 패드의 앞 단추 넷 (`FACE_*`, 창의 그림용)
    pad_face: [u8; hidin::MAX_SLOT],
    /// 부팅 USB 를 넘겨받은 컨트롤러의 패드 (있을 때)
    own_pad: [Option<u8>; 2],
    /// 넘겨받은 컨트롤러 패드의 앞 단추 넷 (`FACE_*`)
    own_face: [u8; 2],
    ps2: Ps2Mouse,
    ps2_on: bool,
    /// PS/2 마우스 바이트를 마지막으로 받은 시각 ms (오래 쉬면 묶음을 처음부터)
    ps2_last: u32,
    /// I2C 터치패드를 찾았나 (장치는 `hal::uefi::i2ctp` 의 넘김 칸 — IO 코어가 돌면 IO 코어가 읽음)
    i2c: bool,
    /// 시험판 기록: 마지막으로 적은 "읽는 쪽" (0 아직, 1 메인, 2 IO 코어)
    i2c_side: u8,
    hold: bool,
    /// 받은 마우스 보고 수 (진단)
    pub mouse_events: u32,
    /// 시험판 기록: 터치패드 통계를 마지막으로 적은 시각 ms, 적은 횟수
    logged_at: u32,
    logged_n: u8,
    /// 설정에 값이 있었는가 (저장할 때 그대로 `Some` 으로 둠)
    saved: InputCfg,
    /// 끝낼 때 한 줄 요약용: 지금까지 포트에 나간 조이스틱 비트의 합집합, MSX 로 보낸 마우스 이동 합·단추
    pub joy_seen: [u8; 2],
    pub move_sum: (i64, i64),
    pub btn_seen: u8,
    /// PC 포인터용으로 쌓은 마우스 이동·휠 (`frame` 이 MSX 마우스로 쓰기 전에 복사해 둠 — 메뉴·창을 마우스로 누를 때, `take_ptr`)
    ptr: [i32; 3],
    ptr_b: u8,
    /// 입력 장치 창의 시험 칸용으로 쌓은 이동·휠과 지금 단추
    test: [i32; 3],
    test_b: u8,
    /// 마우스·터치패드가 실제로 움직이거나 눌린 적이 있는가. 장치가 없어도 목록에는 빈 PS/2 자리·펌웨어 포인터가 잡힐 수 있어
    /// 장치 수만으로는 포인터를 그리지 않는다. 목록이 비면(뽑음) 다시 `false`
    pub ptr_seen: bool,
    /// 지난 프레임의 마우스 사용·장치별 켬 상태 (바뀌면 `ptr_seen` 을 지움)
    ptr_state: u32,
}

impl InputDevs {
    pub fn new(cfg: &InputCfg, mouse_port: i8, port_explicit: bool) -> Self {
        let mut s = Self {
            st: InputState {
                joy: Joy::new(),
                mcfg: MouseCfg::new(),
                mouse_port,
                port_explicit,
                set: MouseSet::new(),
                touchpad: None,
                off_mask: 0,
                driver: 0,
            },
            xlat: MsxMouse::new(),
            slots: [Slot::Empty; hidin::MAX_SLOT],
            pad_bits: [0; hidin::MAX_SLOT],
            pad_face: [0; hidin::MAX_SLOT],
            own_pad: [None; 2],
            own_face: [0; 2],
            ps2: Ps2Mouse::default(),
            ps2_on: false,
            ps2_last: 0,
            i2c: false,
            i2c_side: 0,
            hold: false,
            mouse_events: 0,
            logged_at: 0,
            logged_n: 0,
            saved: *cfg,
            joy_seen: [0; 2],
            move_sum: (0, 0),
            btn_seen: 0,
            ptr: [0; 3],
            ptr_b: 0,
            test: [0; 3],
            test_b: 0,
            ptr_seen: false,
            ptr_state: 0,
        };
        s.apply(cfg);
        s
    }

    /// 설정 적용 (9.0.23 `ini_parse_lines` 의 해당 키)
    pub fn apply(&mut self, c: &InputCfg) {
        let st = &mut self.st;
        for p in 0..2 {
            if let Some(m) = c.joy[p] {
                st.joy.mode[p] = m;
            }
            if let Some(k) = c.joy_keys[p] {
                st.joy.keys[p] = k;
            }
        }
        if let Some(v) = c.mouse_sens {
            st.mcfg.sens = i32::from(v);
        }
        if let Some(v) = c.mouse_use {
            st.mcfg.on = v;
        }
        if let Some(v) = c.mouse_inv_x {
            st.mcfg.inv_x = v;
        }
        if let Some(v) = c.mouse_inv_y {
            st.mcfg.inv_y = v;
        }
        if let Some(v) = c.mouse_lock {
            st.mcfg.lock = v;
        }
        if let Some(v) = c.mouse_wheel {
            st.mcfg.wheel = i32::from(v);
        }
        st.touchpad = c.touchpad;
        st.off_mask = c.mouse_off.unwrap_or(0);
        st.driver = c.mouse_driver.unwrap_or(0);
        st.set.reset_prefs();
    }

    /// 지금 값을 설정에 되돌려 쓴다 (메뉴에서 저장). 파일에 있던 키와 처음 값에서 바뀐 키만 `Some` 으로 둔다.
    pub fn store(&self, out: &mut InputCfg) {
        let keep = |had: bool, changed: bool| had || changed;
        let st = &self.st;
        let d = Joy::new();
        for p in 0..2 {
            out.joy[p] = keep(self.saved.joy[p].is_some(), st.joy.mode[p] != d.mode[p])
                .then_some(st.joy.mode[p]);
            out.joy_keys[p] = keep(
                self.saved.joy_keys[p].is_some(),
                st.joy.keys[p] != d.keys[p],
            )
            .then_some(st.joy.keys[p]);
        }
        let c = MouseCfg::new();
        out.mouse_sens = keep(self.saved.mouse_sens.is_some(), st.mcfg.sens != c.sens)
            .then_some(st.mcfg.sens as u16);
        out.mouse_use =
            keep(self.saved.mouse_use.is_some(), st.mcfg.on != c.on).then_some(st.mcfg.on);
        out.mouse_inv_x = keep(self.saved.mouse_inv_x.is_some(), st.mcfg.inv_x != c.inv_x)
            .then_some(st.mcfg.inv_x);
        out.mouse_inv_y = keep(self.saved.mouse_inv_y.is_some(), st.mcfg.inv_y != c.inv_y)
            .then_some(st.mcfg.inv_y);
        out.mouse_lock =
            keep(self.saved.mouse_lock.is_some(), st.mcfg.lock != c.lock).then_some(st.mcfg.lock);
        out.mouse_wheel = keep(self.saved.mouse_wheel.is_some(), st.mcfg.wheel != c.wheel)
            .then_some(st.mcfg.wheel as u8);
        let off = st.off_mask;
        out.mouse_off = keep(self.saved.mouse_off.is_some(), off != 0).then_some(off);
        out.touchpad = st.touchpad;
        out.mouse_driver =
            keep(self.saved.mouse_driver.is_some(), st.driver != 0).then_some(st.driver);
    }

    /// PS/2 마우스(터치패드)가 켜졌으면 목록에 올림 (`hal::uefi::ps2::start` 가 알려 줌)
    pub fn init_ps2(&mut self, present: bool) {
        self.ps2_on = present;
        if present {
            self.ps2 = Ps2Mouse::new(hal::uefi::ps2::mouse_packet_size());
            self.st.set.add(DevKind::Ps2, 0);
        }
    }

    /// I2C 터치패드 찾기 (AMD, 그리고 PS/2 마우스가 없는 인텔 — 9.0.23 `i2c_tp_init` + 리눅스 intel-lpss)
    pub fn init_i2c(&mut self, t: &BspToken) {
        let mut p = hal::uefi::i2ctp::Probe::default();
        if let Some(tp) = hal::uefi::i2ctp::init(t, &mut p, self.ps2_on) {
            hal::uefi::i2ctp::install(t, tp);
            self.i2c = true;
        }
        crate::bootlog::diag_note(format_args!(
            "touchpad: ps2 mouse {}, amd {}, acpi i2c controllers {} devices {}, gpio {:#x}, block {} (0 none, 1 block reads, negative = why, -100 no matching block)",
            self.ps2_on, p.amd, p.ctls, p.devs, p.gpio_base, p.blk
        ));
        crate::drvboot::touch_used(p.blk);
        // PS/2 마우스 켜기 단계: 명령 바이트+1, F6 답, 리셋 답 3 개(EE = 없음), 리셋 뒤 F6, ID+1, F4
        let m = hal::uefi::ps2::mouse_diag();
        crate::bootlog::diag_note(format_args!(
            "touchpad ps2: cmd byte+1 {:#x}, F6 {}, reset {:#x} {:#x} {:#x}, F6 again {}, id+1 {:#x}, F4 {}, took {} ms",
            m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7],
            hal::uefi::ps2::mouse_init_ms()
        ));
        if p.skip_ps2 {
            crate::bootlog::diag_note(format_args!("touchpad: intel i2c not tried (ps2 mouse is on)"));
        }
        for &(df, did, base, comp) in &p.lpss[..p.nlpss] {
            crate::bootlog::diag_note(format_args!(
                "touchpad: intel lpss 0:{:x}.{} 8086:{did:04x} mem {base:#x} id {comp:#x}{}",
                df >> 3,
                df & 7,
                if comp == 0x4457_0140 { " (i2c)" } else { "" }
            ));
        }
        for (addr, src) in &p.dev[..p.devs.min(p.dev.len())] {
            crate::bootlog::diag_note(format_args!(
                "touchpad: i2c device addr {addr:#x} on {}",
                core::str::from_utf8(&src[..4]).unwrap_or("?")
            ));
        }
        if p.amd || p.nlpss > 0 {
            crate::bootlog::diag_note(format_args!(
                "touchpad: acpi touch-marked {}, speed {} Hz, fast {}, hid {:04x}:{:04x}, reset wait {}",
                p.touch, p.speed, p.fast, p.vid, p.pid, p.reset_wait
            ));
            crate::bootlog::diag_note(format_args!(
                "touchpad: designware ok {} (other id {:#x}), setup fail {}, hid read fail {} bad {}",
                p.dw_ok, p.dw_bad_id, p.setup_fail, p.hid_fail, p.hid_bad
            ));
            crate::bootlog::diag_note(format_args!(
                "touchpad: hid addr {:#x} int pin {} max input {} report desc {}/{} mouse {} -> {}",
                p.addr,
                p.gpin,
                p.maxin,
                p.rdesc.1,
                p.rdesc.0,
                p.mouse,
                if self.i2c {
                    "used"
                } else {
                    "not used"
                }
            ));
        }
        if p.rdesc.1 > 0 {
            crate::bootlog::diag_note(format_args!("touchpad: hid desc {:02x?}", p.hid_raw));
            for (k, row) in p.rdesc_raw.iter().enumerate().take(p.rdesc.1.div_ceil(32)) {
                crate::bootlog::diag_note(format_args!("touchpad: report desc {:03} {:02x?}", k * 32, row));
            }
            crate::bootlog::diag_note(format_args!("touchpad: mouse report id {}", p.rid));
        }
        if self.i2c {
            self.st.set.add(DevKind::I2c, 0);
        }
    }

    /// 넘겨받은 컨트롤러에 지금 붙어 있는 패드 (비트 0·1). 새로 붙은 것은 누른 것 없음으로 시작한다.
    pub fn set_own_pads(&mut self, mask: u8) {
        for (i, p) in self.own_pad.iter_mut().enumerate() {
            *p = (mask & (1 << i) != 0).then(|| p.unwrap_or(0));
        }
    }

    /// 넘겨받은 컨트롤러에 지금 USB 마우스가 붙어 있나 (켠 뒤 꽂거나 뺀 것, 무선 수신기 다시 꽂기 포함 — `Storage::mouse_now`).
    /// 붙어 있으면 움직이기 전에도 목록에 올리고, 빠지면 내린다 (수가 바뀌면 `MouseOff`·`TouchpadUse` 를 다시 적용).
    /// 넘겨받은 USB 마우스는 몇 개든 한 칸(`UsbOwn` 0)으로 합쳐 보인다 — 빼고 다시 꽂으면 같은 빈 칸 차례로 돌아가 `MouseOff` 비트가 그대로 맞는다.
    pub fn set_own_mouse(&mut self, present: bool) {
        if present {
            self.st.set.add(DevKind::UsbOwn, 0);
        } else {
            self.st.set.remove(DevKind::UsbOwn, 0);
        }
    }

    /// 넘겨받은 컨트롤러의 USB 마우스 보고 (HID 부트 마우스)
    pub fn feed_own_mouse(&mut self, dx: i32, dy: i32, dz: i32, buttons: u8) {
        self.st.set.add(DevKind::UsbOwn, 0);
        self.st.set.feed(DevKind::UsbOwn, 0, dx, dy, dz, buttons); // dz = 휠 (위로 +) — 전에는 0 으로 버려 탐색기·메뉴에서 휠이 안 먹었음
        self.mouse_events += 1;
    }

    /// 넘겨받은 컨트롤러의 패드 (9.0.23 방식으로 푼 `PAD_*` 비트, -1 이면 무시)
    pub fn feed_own_pad(&mut self, idx: u8, joy: i16) {
        if joy >= 0 {
            self.own_pad[usize::from(idx & 1)] = Some(joy as u8);
            self.own_face[usize::from(idx & 1)] = (joy >> 8) as u8 & 0x0F;
        }
    }

    /// 새로 꽂힌 마우스·패드 찾기 (USB 장치 구성이 그대로면 바로 돌아옴)
    pub fn scan(&mut self, t: &BspToken) {
        let own = self.st.driver != 0;
        let slots = &mut self.slots;
        hidin::scan(t, own, |k, desc, info: &IfaceInfo| {
            if info.xbox360 {
                slots[k] = Slot::Pad(HidPad::xinput());
                return Class::Pad;
            }
            let boot = info.sub_class == 1 && info.protocol == 2;
            if boot {
                slots[k] = Slot::Mouse(HidMouse::boot());
                return Class::Mouse { boot: true };
            }
            if let Some(m) = HidMouse::parse(desc) {
                slots[k] = Slot::Mouse(m);
                return Class::Mouse { boot: false };
            }
            if info.sub_class == 1 && info.protocol == 1 {
                return Class::Skip;
            }
            if let Some(p) = HidPad::parse(desc) {
                slots[k] = Slot::Pad(p);
                return Class::Pad;
            }
            Class::Skip
        });
        // 목록에 올림
        for k in 0..hidin::MAX_SLOT {
            match (hidin::slot_kind(k), self.slots[k]) {
                (Some(hidin::Kind::Mouse), _) => {
                    self.st.set.add(DevKind::UsbHid, k as u8);
                }
                (Some(hidin::Kind::Pointer), _) => {
                    if self.slots[k].is_empty() {
                        self.slots[k] = Slot::Pointer;
                    }
                    self.st.set.add(
                        if hidin::slot_is_nonusb(k) {
                            DevKind::FirmwareTouchpad
                        } else {
                            DevKind::UsbFirmware
                        },
                        k as u8,
                    );
                }
                (Some(hidin::Kind::Pad), _) => {}
                (None, Slot::Empty) => {}
                (None, _) => {} // 뽑힘은 poll 의 Gone 에서 정리
            }
        }
    }

    /// 펌웨어 길 보고·PS/2 보조 바이트를 받아 쌓는다 (프레임마다)
    pub fn poll(&mut self, t: &BspToken, now_ms: u32) {
        if self.i2c {
            // IO 코어가 돌면 쌓인 것을 가져가기만 (기다리지 않음), 없으면 메인이 프레임마다 한 번 읽음
            let (dx, dy, dz, b) = hal::uefi::i2ctp::main_poll(t, now_ms);
            self.st.set.feed(DevKind::I2c, 0, dx, dy, dz, b);
        }
        let Self {
            slots,
            st,
            pad_bits,
            pad_face,
            mouse_events,
            ..
        } = self;
        let set = &mut st.set;
        hidin::poll(t, |k, ev| match ev {
            Event::Gone => {
                set.remove(DevKind::UsbHid, k as u8);
                set.remove(DevKind::UsbFirmware, k as u8);
                set.remove(DevKind::FirmwareTouchpad, k as u8);
                slots[k] = Slot::Empty;
                pad_bits[k] = 0;
                pad_face[k] = 0;
            }
            Event::Motion {
                dx,
                dy,
                dz,
                buttons,
            } => {
                let kind = if hidin::slot_is_nonusb(k) {
                    DevKind::FirmwareTouchpad
                } else {
                    DevKind::UsbFirmware
                };
                set.feed(kind, k as u8, dx, dy, dz, buttons);
                *mouse_events += 1;
            }
            Event::Report(r) => match &slots[k] {
                Slot::Mouse(hm) => {
                    // 9.0.23 `got_data`: 보고 프로토콜로 풀리지 않는 3~4 바이트 보고는 부트 형식으로 다시 시도
                    let mv: Option<MouseMove> = hm.decode(r).or_else(|| {
                        if !hm.boot && (3..=4).contains(&r.len()) {
                            HidMouse::boot().decode(r)
                        } else {
                            None
                        }
                    });
                    if let Some(mv) = mv {
                        set.feed(DevKind::UsbHid, k as u8, mv.dx, mv.dy, mv.dz, mv.buttons);
                        *mouse_events += 1;
                    }
                }
                Slot::Pad(p) => {
                    if let Some(j) = p.decode(r) {
                        pad_bits[k] = j;
                        pad_face[k] = p.face(r);
                    }
                }
                _ => {}
            },
        });
        if self.ps2_on {
            let ps2 = &mut self.ps2;
            let set = &mut self.st.set;
            let ev = &mut self.mouse_events;
            let last = &mut self.ps2_last;
            let lost = hal::uefi::ps2::take_aux(|b| {
                *last = now_ms;
                if let Some(m) = ps2.byte(b) {
                    set.feed(DevKind::Ps2, 0, m.dx, m.dy, m.dz, m.buttons);
                    *ev += 1;
                }
            });
            if lost != 0 {
                ps2.lost(lost); // 묶음 자리를 다시 맞춤 (어긋나면 안 누른 단추가 눌림)
                set.feed(DevKind::Ps2, 0, 0, 0, 0, 0); // 잃은 것 가운데 단추 뗌이 있었을 수 있음 — 누르고 있으면 다음 묶음이 다시 알린다
            } else if now_ms.wrapping_sub(*last) > 500 && hal::uefi::ps2::idle() {
                ps2.reset(); // 0.5 초 넘게 쉼(리눅스 psmouse 와 같음): 남은 반쪽 묶음을 버림
            }
        }
        self.log_counts(now_ms);
    }

    /// 시험판 기록: 5 초마다 터치패드 읽기 통계를 적는다 (60 줄 = 5 분까지). 읽는 쪽(메인·IO 코어)이 바뀌면 바로 한 줄
    fn log_counts(&mut self, now_ms: u32) {
        log_usb_mouse();
        if !self.i2c {
            return;
        }
        let s = hal::uefi::i2ctp::stat();
        let side = if s.io { 2 } else { 1 };
        if side != self.i2c_side {
            if s.io {
                if s.reg.is_some() {
                    crate::bootlog::diag_note(format_args!(
                        "touchpad: io core poll every {} ms, int pin {} (reads only when set)",
                        s.period_us / 1000,
                        s.pin
                    ));
                } else {
                    crate::bootlog::diag_note(format_args!(
                        "touchpad: io core poll every {} ms (8 ms after 2 s idle), int pin {} (not read)",
                        s.period_us.max(4000) / 1000,
                        s.pin
                    ));
                }
            } else if self.i2c_side == 2 {
                crate::bootlog::diag_note(format_args!(
                    "touchpad: back on main core (io core stopped) - one read per frame"
                ));
            }
            self.i2c_side = side;
        }
        if self.logged_n >= 60 || (self.logged_n != 0 && now_ms.wrapping_sub(self.logged_at) < 5000)
        {
            return;
        }
        (self.logged_at, self.logged_n) = (now_ms, self.logged_n + 1);
        crate::bootlog::diag_note(format_args!(
            "touchpad: {} polls {} idle {} reports {} short {} same {} other {} errors {} moved {} max read {}k tsc, max io step {}k tsc",
            if s.io { "io" } else { "main" },
            s.polls, s.idle, s.reports, s.short, s.same, s.other, s.errors, s.moved, s.max_kt, s.max_step_kt
        ));
        crate::bootlog::diag_note(format_args!(
            "touchpad: int pin {} pol {} reg {:x?} last {:02x?}",
            s.pin, s.pol, s.reg, s.last
        ));
    }

    /// n 번째 패드의 `PAD_*` 비트 (없으면 `None`): 넘겨받은 컨트롤러의 패드가 먼저, 그다음 펌웨어 길 패드를 자리 차례로
    fn pad(&self, n: usize) -> Option<u8> {
        self.pad_full(n).map(|(b, _)| b)
    }

    /// [`pad`](Self::pad) + 앞 단추 넷 (`FACE_*`)
    fn pad_full(&self, n: usize) -> Option<(u8, u8)> {
        let mut i = 0;
        for (b, f) in self.own_pad.into_iter().zip(self.own_face) {
            let Some(b) = b else { continue };
            if i == n {
                return Some((b, f));
            }
            i += 1;
        }
        for k in 0..hidin::MAX_SLOT {
            if matches!(self.slots[k], Slot::Pad(p) if p.kind != PadType::None)
                && hidin::slot_kind(k) == Some(hidin::Kind::Pad)
            {
                if i == n {
                    return Some((self.pad_bits[k], self.pad_face[k]));
                }
                i += 1;
            }
        }
        None
    }

    /// n 번째 패드의 이름 (창에 보임)
    pub fn pad_label(&self, n: usize) -> Option<&'static str> {
        self.pad(n)?;
        let mut i = self.own_pad.iter().flatten().count();
        if n < i {
            return Some("USB gamepad");
        }
        for (k, slot) in self.slots.iter().enumerate().take(hidin::MAX_SLOT) {
            if let Slot::Pad(p) = *slot
                && p.kind != PadType::None
                && hidin::slot_kind(k) == Some(hidin::Kind::Pad)
            {
                if i == n {
                    return Some(if p.kind == PadType::Xbox360 {
                        "Xbox 360"
                    } else {
                        "USB gamepad"
                    });
                }
                i += 1;
            }
        }
        None
    }

    /// 입력 장치 창에 알려 줄 것
    pub fn env(&self) -> shell::inputwin::Env<'static> {
        shell::inputwin::Env {
            pad: [self.pad_label(0), self.pad_label(1)],
            ..Default::default()
        }
    }

    /// 입력 장치 창의 시험 칸에 보일 지금 입력: 쌓인 이동량을 가져가고, `port` 에 보이는 패드의 비트와 MSX 가 읽을 값(창이 없을 때의 값)을 준다
    pub fn probe(&mut self, port: usize, key_down: &[bool; 256]) -> shell::inputwin::Probe {
        let [dx, dy, dz] = core::mem::take(&mut self.test);
        let mut joy = self.st.joy;
        let value = joy.frame(key_down, |n| self.pad(n), false, true).port[port.min(1)];
        let shown = self.pad_full(self.st.joy.pad_of(port).unwrap_or(0));
        shell::inputwin::Probe {
            dx,
            dy,
            dz,
            buttons: self.test_b,
            kind: self.st.set.moved(),
            pad: shown.map(|(b, _)| b),
            face: shown.map_or(0, |(_, f)| f),
            port: port.min(1) as u8,
            value,
        }
    }

    /// 지금 쓸 수 있는 패드 수
    #[allow(dead_code)]
    pub fn pad_count(&self) -> usize {
        (0..4).take_while(|&n| self.pad(n).is_some()).count()
    }

    /// 프레임마다: 조이스틱 포트 값과 MSX 마우스 이동. `ui` = 메뉴·창이 떠 있음, `kx` = [`MsxMouse::kx`], `key_down` = PC 키 눌림.
    pub fn frame(
        &mut self,
        key_down: &[bool; 256],
        ui: bool,
        kx: i64,
    ) -> (JoyOut, Option<MsxMove>) {
        self.st.set.apply_prefs(self.st.touchpad, self.st.off_mask);
        let jo = {
            let me: &Self = self;
            let pads: [Option<u8>; 4] = [me.pad(0), me.pad(1), me.pad(2), me.pad(3)];
            let mut joy = me.st.joy;
            let o = joy.frame(key_down, |n| pads.get(n).copied().flatten(), ui, false);
            (o, joy)
        };
        self.st.joy = jo.1;
        self.joy_seen[0] |= jo.0.port[0];
        self.joy_seen[1] |= jo.0.port[1];
        let (count, dx, dy, dz, b) = self.st.set.take();
        // 마우스 사용을 끄거나 장치를 켜고 끄면(터치패드 포함) 포인터를 지우고, 켜진 장치가 다시 움직일 때 보인다
        let mut state = u32::from(self.st.mcfg.on);
        for n in 0..self.st.set.count() {
            let off = self.st.set.get(n).is_some_and(|d| d.2);
            state = (state << 2) | 2 | u32::from(!off);
        }
        let same = core::mem::replace(&mut self.ptr_state, state) == state;
        self.ptr_seen = self.st.mcfg.on
            && count != 0
            && ((same && self.ptr_seen) || dx != 0 || dy != 0 || dz != 0 || b != 0);
        if self.st.mcfg.on {
            // PC 포인터(메뉴·창을 마우스로 누르기)가 쓸 사본 — MSX 마우스로 보내는 일과 따로 쌓는다 (사용 안 함 장치는 `take` 가 이미 뺌)
            self.ptr[0] = self.ptr[0].saturating_add(dx);
            self.ptr[1] = self.ptr[1].saturating_add(dy);
            self.ptr[2] = self.ptr[2].saturating_add(dz);
            self.ptr_b = b;
        }
        let on = self.st.mcfg.on;
        for (sum, v) in self.test.iter_mut().zip([dx, dy, dz]) {
            *sum = if on { sum.saturating_add(v) } else { 0 };
        }
        self.test_b = if on { b } else { 0 };
        let mv = if !self.st.mcfg.on {
            None
        } else {
            self.hold = MsxMouse::hold(self.hold, ui, b);
            if ui || (!self.st.port_explicit && count == 0) {
                None
            } else {
                let r = self.xlat.step(&self.st.mcfg, dx, dy, b, kx, self.hold);
                self.move_sum.0 += i64::from(r.dx);
                self.move_sum.1 += i64::from(r.dy);
                self.btn_seen |= r.buttons;
                Some(r)
            }
        };
        (jo.0, mv)
    }

    /// PC 포인터용으로 쌓인 (dx, dy, 휠, 단추 비트)를 가져가고 비운다 (9.0.23 `mouse_frame` 의 PC 포인터 쪽 입력). 마우스 사용이 꺼져 있으면 0
    pub fn take_ptr(&mut self) -> (i32, i32, i32, u8) {
        let r = (self.ptr[0], self.ptr[1], self.ptr[2], self.ptr_b);
        self.ptr = [0; 3];
        r
    }

    /// 끝낼 때 한 줄 요약 (마우스·패드 목록과 지금까지 MSX 로 나간 값)
    #[allow(dead_code)]
    pub fn summary(&self, out: &mut impl core::fmt::Write) {
        let _ = write!(
            out,
            "input: joy mode {:?} seen {:02X?}, pads {}, mice {} [",
            self.st.joy.mode,
            self.joy_seen,
            self.pad_count(),
            self.st.set.count()
        );
        for n in 0..self.st.set.count() {
            if let Some((k, id, off)) = self.st.set.get(n) {
                let _ = write!(
                    out,
                    "{}{}{}",
                    if n > 0 { ", " } else { "" },
                    k.name(),
                    if off { " (off)" } else { "" }
                );
                let _ = id;
            }
        }
        let _ = writeln!(
            out,
            "], reports {}, MSX mouse port {} moved {},{} buttons seen {}",
            self.mouse_events,
            self.st.mouse_port as i32 + 1,
            self.move_sum.0,
            self.move_sum.1,
            self.btn_seen
        );
    }

    /// MSX 마우스를 꽂을 포트 (-1 = 안 꽂음): 마우스 사용이 꺼져 있으면 없음, 포트를 정한 적이 없으면 마우스가 연결된 때만
    pub fn msx_port(&self) -> i8 {
        if !self.st.mcfg.on || (!self.st.port_explicit && self.st.set.count() == 0) {
            -1
        } else {
            self.st.mouse_port
        }
    }
}

impl Slot {
    fn is_empty(&self) -> bool {
        matches!(self, Slot::Empty)
    }
}

/// 시험판: USB 마우스가 보낸 처음 보고 8 개를 그대로 기록 줄로 (2026-12-18 마스터님 "M590 무선 동글이 안 맞음").
/// IO 코어가 받은 것을 원자 칸에서 읽기만 한다 (기다리지 않음). 제품판은 `diag_note` 가 빈 함수.
fn log_usb_mouse() {
    use core::sync::atomic::{AtomicU32, Ordering};
    static SHOWN: AtomicU32 = AtomicU32::new(0);
    let (n, raw) = io_boot::usb_mouse_raw();
    let mut s = SHOWN.load(Ordering::Relaxed);
    while s < n && (s as usize) < raw.len() {
        crate::bootlog::diag_note(format_args!("usb mouse: report {} raw {:02X?}", s + 1, raw[s as usize].to_le_bytes()));
        s += 1;
    }
    SHOWN.store(s, Ordering::Relaxed);
}
