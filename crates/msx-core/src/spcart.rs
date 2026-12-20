// made in Kim.T.W. 수정일 : 2026-12-20
//! 특수 카트리지 객체 — 카트리지 슬롯(`Msx::carts`)에 롬으로 꽂지 않고 껍데기 설정(`Cart1Special`)으로 켜는 카트리지 중
//! 자기 음원 칩을 가진 것: Joyrex PSG(특수 카트리지 14, SN76489)·Dual MSX PSG(특수 카트리지 75)와 Makoto(SuperSoniqs YM2608).
//! 롬 카트리지 안 칩 묶음 [`Sfg`](Yamaha SFG-01·05)도 여기 두고, 그 카트리지의 [`crate::cart::Cart::sfg`] 로 들어간다.
//!
//! 모든 카트리지는 독립된 공간이다(마스터님 결정 2026-11-28, "모든 카트리지는 독립적인 공간이야"): 카트리지의 칩과 그 상태·소리 처리는
//! 그 카트리지 객체 안에 두고, 본체 쪽 공용 칩을 여러 카트리지가 나눠 쓰지 않는다. 그래서 Dual MSX PSG 는 자기 PSG 를,
//! Makoto 는 YM2608 과 48 kHz 칸 버퍼·클록을 한 객체로 가진다. Yamanooto·MFR SCC+ 의 PSG 는 [`crate::cart::Cart::psg`].

use crate::psg::Psg;
use crate::ym2608::{self, Ym2608, Ym2608Iface};

/// Makoto 칩 클록 (9.0.23 `MK_CLOCK`, 8 MHz). 칩은 해상도 MIN 이라 48 클록마다 표본 하나(≈166.7 kHz)
pub(crate) const MK_CLOCK: u64 = 8_000_000;
/// 프레임 안 48 kHz 칸 수 상한 (9.0.23 `MK_BUF`)
pub(crate) const MK_BUF: usize = 1200;
/// Makoto ADPCM-B 샘플 램 크기 (9.0.23 `MAKOTO_RAM_SIZE`, 256 KiB)
pub const MAKOTO_RAM_SIZE: usize = 0x40000;
/// Makoto ADPCM-A 리듬 롬 크기 (8 KiB, 배포하지 않고 사용자가 둠 — 없으면 리듬만 소리 안 남)
pub const MAKOTO_ROM_SIZE: usize = 0x2000;
use msx_types::{Cycles, MSX_CLOCK_HZ};

/// Dual MSX PSG 카트리지(특수 카트리지 75, 9.0.23 `dualpsg`): 자기 AY-3-8910/YM2149 를 포트 10h(번호)·11h(쓰기)·12h(읽기)에 둔다.
/// 칩은 이 카트리지 것이라 Yamanooto·MFR SCC+ 가 같이 꽂혀도 따로 받고 따로 소리 낸다(믹서 채널 DUALPSG).
#[derive(Debug, Clone)]
pub struct DualPsg {
    /// 꽂혀 있는가 ([`crate::msx::enable_dual_psg`])
    pub on: bool,
    /// 설정 창 소리 탭 스위치로 끔 (카트리지·메모리는 그대로 — 장치가 없는 것처럼 됨, 저장하지 않음)
    pub sw_off: bool,
    pub psg: Psg,
}

impl DualPsg {
    pub const fn new() -> Self {
        Self { on: false, sw_off: false, psg: Psg::new() }
    }
}

impl Default for DualPsg {
    fn default() -> Self {
        Self::new()
    }
}

/// Joyrex PSG 카트리지(특수 카트리지 14, 9.0.23 `joyrex` + `sn`): TI SN76489 를 포트 F0h(쓰기 전용)에 둔다. 믹서 채널 JOYREX.
/// 기종 설정 장치 종류 147 로도 켜진다(그때도 같은 객체 — 슬롯을 차지하지 않는 카트리지로 본다, [`crate::msx::enable_joyrex`]).
#[derive(Debug, Clone)]
pub struct Joyrex {
    /// 꽂혀 있는가 ([`crate::msx::enable_joyrex`])
    pub on: bool,
    /// 소리 탭 스위치로 끔 (저장하지 않음)
    pub sw_off: bool,
    pub sn: crate::sn76489::Sn76489,
}

impl Joyrex {
    pub const fn new() -> Self {
        Self { on: false, sw_off: false, sn: crate::sn76489::Sn76489::new() }
    }
}

impl Default for Joyrex {
    fn default() -> Self {
        Self::new()
    }
}

/// MoonSound(YMF278B OPL4) 한 대 — [`crate::msx::Ext::moon`] (마스터님 결정 2026-11-28: 포트 FM C4h~C7h·웨이브 7Eh·7Fh 고정이라 실기도 한 대,
/// 대체 모드(FM 을 C0h~C3h, JP1)는 넣지 않음). 칩(3.4 KB)은 이 객체 안, 웨이브 롬(최대 2 MiB)·웨이브 램(2 MiB)은 바깥에서 빌려 와 수명 `'a` 가
/// 있으므로 수명 없는 [`crate::cart::Cart`] 가 아니라 이 자리에 둔다. 카트리지(특수 34)로 꽂으면 [`crate::msx::attach_moonsound`] 가 켜고(칩 리셋)
/// `slot` 을 적고, 그 카트리지를 뽑으면 `eject_cart` 가 끈다. 기종 내장(`profile.moonsound`)·`enable_moonsound` 는 슬롯 없음.
#[derive(Debug)]
pub struct Moon<'a> {
    pub(crate) opl4: crate::opl4::Opl4,
    pub moon_rom: &'a [u8],
    pub moon_ram: Option<&'a mut [u8]>,
    /// 켜져 있는가 (9.0.23 `msx_dev(MDEV_MOON)`)
    pub(crate) moon_dev: bool,
    /// 소리 탭 스위치로 끔 (카트리지 자리·메모리는 그대로, 저장하지 않음)
    pub(crate) sw_off: bool,
    /// 카트리지 없이 스위치로만 켠 장치 (카트리지를 꽂을 때 빈 자리로 봄)
    pub(crate) by_sw: bool,
    /// 48 kHz 표본 (합·왼쪽·오른쪽)과 개수
    pub(crate) ms_buf: [i16; 1200],
    pub(crate) ms_buf_l: [i16; 1200],
    pub(crate) ms_buf_r: [i16; 1200],
    pub(crate) ms_pos: usize,
    /// 이 칩을 가진 카트리지 자리 번호 (`None` = 기종 내장·슬롯 없이 켠 것). 저장하지 않음 (껍데기가 카트리지를 다시 꽂음)
    pub(crate) slot: Option<u8>,
}

impl Moon<'_> {
    pub fn new() -> Self {
        Self { opl4: crate::opl4::Opl4::new(), moon_rom: &[], moon_ram: None, moon_dev: false, sw_off: false, by_sw: false, ms_buf: [0; 1200], ms_buf_l: [0; 1200], ms_buf_r: [0; 1200], ms_pos: 0, slot: None }
    }

    /// 켜거나 끈다 (9.0.23 `msx_moonsound_enable`: 웨이브 롬·램이 있어야 켜짐, 칩 리셋)
    pub(crate) fn enable(&mut self, on: bool, slot: Option<u8>) {
        self.moon_dev = on && !self.moon_rom.is_empty() && self.moon_ram.is_some();
        self.sw_off = false;
        self.by_sw = false;
        self.slot = if self.moon_dev { slot } else { None };
        self.opl4.reset();
        self.ms_pos = 0;
    }

    /// "OPL4" 덩이 (웨이브 롬은 바깥 것이라 저장하지 않음 — 이름은 옮기기 전과 같음)
    pub(crate) fn st_chunk(&mut self, v: &mut dyn crate::state::Visit) {
        use crate::state::Field;
        v.chunk(*b"OPL4");
        self.opl4.st(v, "opl4");
        if let Some(r) = self.moon_ram.as_deref_mut() {
            let mut r: &mut [u8] = r;
            r.st(v, "moon_ram");
        }
        crate::st_fields!(v, self; ms_buf, ms_buf_l, ms_buf_r, ms_pos);
    }
}

impl Default for Moon<'_> {
    fn default() -> Self {
        Self::new()
    }
}

/// X86 Multimedia 카트리지(`Mapper::Mmedia`, X86MSX 전용, 한 대 — 포트 24h~2Fh 고정) 의 장치 자리 — [`crate::msx::Ext::mm`].
/// 장치(MP3 소리·영상 틀·USB 직접 접근 상자·MP4 엔진·글꼴·실제 USB)는 모두 바깥에서 빌린 큰 메모리·트레이트 객체(`&'a mut`)라
/// 수명 없는 [`crate::cart::Cart`] 에 넣지 않고 이 자리에 둔다. 포트는 그 카트리지가 꽂혀 있을 때만 열리고, 뽑으면 장치를 리셋한다(`eject_cart`).
#[derive(Debug)]
pub struct Mmedia<'a> {
    /// X86 Multimedia 소리 장치(MP3 FIFO·해독기·PCM 고리, 약 330 KB) — 없으면 None. 기계 영역 밖에서 따로 잡아 빌린다 ([`crate::msx::enable_mmedia`])
    pub mvs: Option<&'a mut crate::mvsnd::MvSnd>,
    /// X86 Multimedia 영상 쪽 상태(명령 틀·MV 재생·표시줄, 약 160 KB, 따로 잡아 빌림) — 없으면 24h~27h 가 닫힘 ([`crate::msx::enable_mmedia`])
    pub mmv: Option<&'a mut crate::mmvid::MmVid>,
    /// TEXT(30h) 글꼴: 기본(Galmuri9)·높이 11 이상용(Galmuri11). 껍데기가 끼움 — 없으면 TEXT 는 오류. 상태 저장에는 안 들어감
    pub text_font: Option<&'a dyn crate::mmtext::TextFont>,
    pub text_font_big: Option<&'a dyn crate::mmtext::TextFont>,
    /// MP4 재생 엔진(영상·소리 해독기 묶음). 껍데기가 끼움 — 없으면 MP4 열기는 오류 5. 상태 저장에는 안 들어감 ([`crate::msx::enable_mp4`])
    pub mp4e: Option<&'a mut dyn crate::mmplay::Mp4Engine>,
    /// USB 직접 접근 상태(항목 4096 개 ≈ 1.1 MB, 따로 잡아 빌림) — 없으면 24h~27h 가 닫힘
    pub mmu: Option<&'a mut crate::mmusb::MmUsb>,
    /// 실제 USB (껍데기가 끼움 — 없으면 USB 명령은 오류). 상태 저장에는 안 들어감
    pub(crate) usb_host: Option<&'a mut dyn crate::mmusb::UsbHost>,
}

impl Mmedia<'_> {
    pub const fn new() -> Self {
        Self { mvs: None, mmv: None, text_font: None, text_font_big: None, mp4e: None, mmu: None, usb_host: None }
    }
}

impl Default for Mmedia<'_> {
    fn default() -> Self {
        Self::new()
    }
}

/// X86MSX 네트워크 카트리지(`Mapper::Net`)의 자리 — [`crate::msx::Ext::net`]: 명령 틀(`card`, 상태 저장 "NET " 덩이 `net`)과
/// 실제 통신을 맡는 호스트(`host`, 바깥 트레이트 객체 `&'a mut` — 그래서 수명 없는 `Cart` 가 아니라 이 자리). 꽂으면 새 카드(리셋), 뽑으면 리셋.
/// 포트(28h~2Bh)가 고정이라 카드는 하나이고, 유선·무선을 합친 "X86 Network" 카트리지도 한 슬롯뿐이다(마스터님 결정 2026-12-20, 11/28 의 두 슬롯 허용은 폐기).
/// 옛 상태 파일 등으로 둘이 들어와도 **켜진 카트리지 하나**(`on`)만 카드를 쓴다 — 꺼진 카트리지는 슬롯에서 보이지 않는다([`crate::msx::net_select`]).
#[derive(Debug, Default)]
pub struct Network<'a> {
    pub card: crate::netcard::NetCard,
    /// 네트워크 호스트 (9.0.23 `msx_net_host`): 없으면 "네트워크 없음". 저장하지 않는다 — [`crate::msx::Msx::set_net_host`]
    pub(crate) host: Option<&'a mut dyn crate::netcard::NetHost>,
    /// 켜진 네트워크 카트리지의 슬롯 (`None` = 모두 꺼짐). 저장하지 않는다 — 꽂을 때 정하고 상태를 불러오면 [`crate::msx::net_select`] 로 다시 맞춘다
    pub(crate) on: Option<u8>,
    /// 꺼진 카트리지를 슬롯에서 숨긴 것이 `on` 과 맞는가
    pub(crate) applied: bool,
    /// 켜진 것으로 보이는 카트리지가 **꺼진 무선**이면 그 부팅 안내 담당 (통신은 `host` 대신 이것 = 없음). 저장하지 않는다
    pub(crate) offline: Option<crate::netboot::OfflineWifi>,
}

impl Network<'_> {
    pub fn new() -> Self {
        Self { card: crate::netcard::NetCard::default(), host: None, on: None, applied: true, offline: None }
    }
}

/// MSX-AUDIO 자리 수 (마스터님 결정 2026-11-28, 실기 포트 자료: 첫째 = 마스터 C0h·C1h, 둘째 = 슬레이브 C2h·C3h — 9.0.23 은 C0h·C1h 한 대)
pub const MSX_AUDIO_MAX: usize = 2;

/// MSX-AUDIO 한 대 (Y8950 + Music Module 이면 MC6850 MIDI UART) — [`crate::msx::Ext::msx_audio`] 의 자리 하나.
/// 칩(512 KiB, ADPCM 메모리)은 바깥(펌웨어 페이지·정적 자리)에서 빌려 오므로 수명 `'a` 가 있어 수명 없는 [`crate::cart::Cart`] 안에 넣지 않고,
/// 수명을 이 자리 표에만 둔다. 카트리지(일반 롬·FS-CA1 매퍼)는 슬롯의 `Cart`, 칩은 이 자리이고 `slot` 이 둘을 잇는다:
/// 카트리지를 꽂으면 빈 자리를 받아 칩을 리셋하고, 뽑으면(`eject_cart`) 그 자리가 꺼져 상태도 함께 사라진다.
/// 기종 내장(`profile.y8950`)·[`crate::msx::enable_audio`] 로 켠 것은 슬롯 없는 자리 0.
#[derive(Debug)]
pub struct MsxAudio<'a> {
    /// 칩 (없으면 이 자리는 못 씀)
    pub opl: Option<&'a mut crate::opl::Opl>,
    /// 켜져 있는가 (9.0.23 `msx_dev(MDEV_Y8950)`)
    pub(crate) opl_dev: bool,
    /// 소리 탭 스위치로 끔 (카트리지 자리는 그대로, 저장하지 않음)
    pub(crate) sw_off: bool,
    /// 카트리지 없이 스위치로만 켠 자리
    pub(crate) by_sw: bool,
    /// 프레임 안에서 만든 표본(clk/72)과 개수
    pub(crate) opl_buf: [i16; 1200],
    /// 지난 프레임 끝 16 표본 (창 사인 변환용 — 설정으로 켠 때만 채움, 저장하지 않음)
    pub(crate) opl_tail: [i16; 16],
    pub(crate) opl_pos: usize,
    /// 이 칩을 가진 카트리지 자리 번호 (`None` = 기종 내장·슬롯 없이 켠 것). 상태 파일에는 그 카트리지 기록(`carts.N.msx_audio`) 자리로 나타남
    pub(crate) slot: Option<u8>,
    /// 포트 묶음: 비트 0 = C0h·C1h(마스터), 비트 1 = C2h·C3h(슬레이브). FS-CA1 카트리지는 이 값 대신 그 카트리지의 7FFFh 비트 1~0
    pub(crate) ports: u8,
    /// Music Module(NMS-1205)의 MC6850 MIDI UART (포트 00h·01h·04h·05h, 9.0.23 `UART_MC6850`). Music Module 이 아니면 `present` 거짓
    pub mm_midi: crate::midiuart::Mc6850,
}

impl MsxAudio<'_> {
    pub fn new() -> Self {
        Self { opl: None, opl_dev: false, sw_off: false, by_sw: false, opl_buf: [0; 1200], opl_tail: [0; 16], opl_pos: 0, slot: None, ports: 1, mm_midi: crate::midiuart::Mc6850::new() }
    }

    /// 켜져 있고 칩이 있다 (9.0.23 `audio_on`)
    pub(crate) fn on(&self) -> bool {
        self.installed() && !self.sw_off
    }

    /// 장치가 있다 (스위치로 껐어도)
    pub(crate) fn installed(&self) -> bool {
        self.opl_dev && self.opl.is_some()
    }

    /// 지금 시각까지 소리를 만들어 둔다(타이머·상태가 맞게) — 9.0.23 `y8950_sync`: 72 클럭마다 표본 하나
    pub(crate) fn sync(&mut self, now: Cycles, frame_start: Cycles) {
        let Some(o) = self.opl.as_deref_mut() else { return };
        if !self.opl_dev {
            return;
        }
        let target = (((now - frame_start).get() / 72) as usize).min(self.opl_buf.len());
        while self.opl_pos < target {
            self.opl_buf[self.opl_pos] = o.calc();
            self.opl_pos += 1;
        }
    }

    /// 켜거나 끈다: 켜면 칩 리셋, 표본 위치 0 (9.0.23 `msx_audio_enable`). MIDI UART 는 따로 ([`crate::msx::set_mm_midi`]·`attach_audio`)
    pub(crate) fn enable(&mut self, on: bool, slot: Option<u8>, ports: u8) {
        self.opl_dev = on;
        self.sw_off = false;
        self.by_sw = false;
        if on && let Some(o) = self.opl.as_deref_mut() {
            o.reset();
        }
        self.opl_pos = 0;
        self.slot = if on { slot } else { None };
        self.ports = ports;
    }

    /// "OPL " 덩이의 기록 (이름은 옮기기 전과 같음)
    pub(crate) fn st_opl(&mut self, v: &mut dyn crate::state::Visit) {
        use crate::state::Field;
        if let Some(o) = self.opl.as_deref_mut() {
            o.st(v, "opl");
        }
        crate::st_fields!(v, self; opl_buf, opl_pos);
    }
}

impl Default for MsxAudio<'_> {
    fn default() -> Self {
        Self::new()
    }
}

/// 카트리지 기록 `carts.N.msx_audio` (2026-11-28 부터): OPL 덩이와 같은 이름들 + 켜짐·포트 묶음·MIDI UART
impl crate::state::Field for MsxAudio<'_> {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        self.st_opl(v);
        crate::st_fields!(v, self; opl_dev, ports);
        self.mm_midi.st(v, "mm_midi");
        v.leave();
    }
}

/// Yamaha SFG-01·05 카트리지의 칩들 (매퍼 [`crate::cart::Mapper::Sfg`] 카트리지의 [`crate::cart::Cart::sfg`], 2026-11-28 카트리지마다 독립 —
/// 9.0.23 과 옮기기 전 Rust 는 본체 한 벌): FM 음원 YM2151·YM2164 + 마지막으로 타이머를 맞춘 CPU 시각, 48 kHz 누산기·앞뒤 표본(좌·우),
/// 3FF4h IM 2 벡터, 꽂혀 돌기 시작했는가, YM2148 MIDI UART(롬 3FF3h·3FF5h·3FF6h). 키보드 단자는 없음.
#[derive(Debug, Clone)]
pub struct Sfg {
    pub(crate) opm: crate::ym64::Ym64,
    pub(crate) opm_t: Cycles,
    pub(crate) opm_acc: u32,
    pub(crate) opm_l: i32,
    pub(crate) opm_r: i32,
    pub(crate) opm_pl: i32,
    pub(crate) opm_pr: i32,
    pub(crate) sfg_vec: u8,
    pub(crate) sfg_active: bool,
    /// SFG 의 YM2148 MIDI UART (9.0.23 `UART_YM2148`)
    pub sfg_midi: crate::midiuart::Ym2148,
}

impl Sfg {
    pub fn new() -> Self {
        Self {
            opm: crate::ym64::Ym64::new(true),
            opm_t: Cycles::ZERO,
            opm_acc: 0,
            opm_l: 0,
            opm_r: 0,
            opm_pl: 0,
            opm_pr: 0,
            sfg_vec: 0xFF,
            sfg_active: false,
            sfg_midi: crate::midiuart::Ym2148::new(),
        }
    }

    /// 타이머를 지금 시각까지 흘린다 (9.0.23 `opm_advance(cycles - opm_t)`)
    pub(crate) fn sync(&mut self, now: Cycles) {
        self.opm.advance(now.wrapping_sub(self.opm_t).get() as u32);
        self.opm_t = now;
    }

    /// IM 2 응답 벡터: YM2148 MIDI IRQ 면 3FF3h 벡터, 아니면 3FF4h 의 YM2151 벡터 (9.0.23 `sync_int`)
    pub(crate) fn int_vec(&self) -> u8 {
        if self.sfg_midi.irq() { self.sfg_midi.vector() } else { self.sfg_vec }
    }

    /// 이 카트리지가 IRQ 를 내는가 (YM2151 타이머 또는 YM2148)
    pub(crate) fn irq(&self) -> bool {
        self.opm.irq() || self.sfg_midi.irq()
    }

    /// 9.0.23 `msx_reset` 의 SFG 부분: `opm_reset`, `opm_t = cycles`, `sfg_vec = FFh`
    pub(crate) fn machine_reset(&mut self, now: Cycles) {
        self.opm.reset();
        self.opm_t = now;
        self.sfg_vec = 0xFF;
    }

    /// "OPM " 덩이의 기록 (이름은 옮기기 전과 같음 — YM2148 은 MUAR 덩이)
    pub(crate) fn st_opm(&mut self, v: &mut dyn crate::state::Visit) {
        use crate::state::Field;
        self.opm.st(v, "opm");
        crate::st_fields!(v, self; opm_t, opm_acc, opm_l, opm_r, opm_pl, opm_pr, sfg_vec, sfg_active);
    }
}

impl Default for Sfg {
    fn default() -> Self {
        Self::new()
    }
}

/// 카트리지 기록 `carts.N.sfg` (2026-11-28 부터): OPM 덩이와 같은 이름들 + `sfg_midi`
impl crate::state::Field for Sfg {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        self.st_opm(v);
        self.sfg_midi.st(v, "sfg_midi");
        v.leave();
    }
}

/// Makoto 칩 바깥(원본 `MakotoDev` 의 timer·busy·irq): 타이머 남은 클록(-1 = 꺼짐)·바쁜 남은 클록·IRQ 선
#[derive(Debug, Clone, Copy)]
pub(crate) struct MkIo {
    pub(crate) timer: [i64; 2],
    pub(crate) busy: i32,
    pub(crate) irq: bool,
}

impl MkIo {
    const fn new() -> Self {
        Self { timer: [-1; 2], busy: 0, irq: false }
    }
}

impl crate::state::Field for MkIo {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; timer, busy, irq);
        v.leave();
    }
}

/// 칩에 빌려 주는 바깥 (원본 `mk_iface`): 타이머·바쁨·IRQ 는 [`MkIo`], 롬·램은 바깥 버퍼
struct MkHost<'h> {
    io: &'h mut MkIo,
    rom: &'h [u8],
    ram: &'h mut [u8],
}

impl Ym2608Iface for MkHost<'_> {
    fn set_timer(&mut self, tnum: u32, clocks: i32) {
        self.io.timer[tnum as usize] = i64::from(clocks);
    }
    fn set_busy_end(&mut self, clocks: u32) {
        self.io.busy = clocks as i32;
    }
    fn is_busy(&self) -> bool {
        self.io.busy > 0
    }
    fn update_irq(&mut self, asserted: bool) {
        self.io.irq = asserted;
    }
    fn ext_read(&mut self, access: u8, address: u32) -> u8 {
        match access {
            ym2608::ACCESS_ADPCM_A => self.rom.get((address as usize) & (MAKOTO_ROM_SIZE - 1)).copied().unwrap_or(0),
            ym2608::ACCESS_ADPCM_B => self.ram[(address as usize) & (MAKOTO_RAM_SIZE - 1)],
            _ => 0,
        }
    }
    fn ext_write(&mut self, access: u8, address: u32, data: u8) {
        if access == ym2608::ACCESS_ADPCM_B {
            self.ram[(address as usize) & (MAKOTO_RAM_SIZE - 1)] = data;
        }
    }
}

/// Makoto 카트리지(SuperSoniqs YM2608, 포트 14h~17h, 9.0.23 `MakotoDev`): 칩, 칩 바깥(타이머·바쁨·IRQ), ADPCM-A 롬(8 KiB)·ADPCM-B 램(256 KiB, 바깥에서 잡아 줌),
/// 이번 프레임 시작을 0 으로 잰 칩이 돈 클록, 이번 프레임에 끝낸 48 kHz 칸 수, 지금 칸에 모으는 칩 표본 합(FM 왼·오·SSG)과 개수, 앞 칸 값, 칸 버퍼(FM 왼·오·SSG).
/// 칩 하나 = 믹서 채널 하나(MAKOTO, SSG 포함).
#[derive(Debug)]
pub struct Makoto<'a> {
    /// 켜져 있는가 ([`crate::msx::enable_makoto`])
    pub on: bool,
    /// 소리 탭 스위치로 끔 (램·롬은 그대로, 저장하지 않음)
    pub sw_off: bool,
    pub(crate) chip: Ym2608,
    pub(crate) io: MkIo,
    pub rom: &'a [u8],
    pub ram: Option<&'a mut [u8]>,
    clk: i32,
    pos: usize,
    acc: [i32; 3],
    acc_n: i32,
    last: [i16; 3],
    pub(crate) buf: [[i16; MK_BUF]; 3],
}

impl<'a> Makoto<'a> {
    pub fn new() -> Self {
        Self { on: false, sw_off: false, chip: Ym2608::new(), io: MkIo::new(), rom: &[], ram: None, clk: 0, pos: 0, acc: [0; 3], acc_n: 0, last: [0; 3], buf: [[0; MK_BUF]; 3] }
    }

    /// 켜져 있는가: 켰고 ADPCM-B 램이 끼워져 있다 (9.0.23 `mk.on`)
    pub fn present(&self) -> bool {
        self.on && self.ram.is_some()
    }

    /// IRQ 선 (9.0.23 `mk.irq`)
    pub fn irq(&self) -> bool {
        self.io.irq
    }

    /// 타이머가 돌고 있으면 0 이 아님 (줄마다 IRQ 를 확인할지)
    pub fn timer_load_bits(&self) -> u8 {
        self.chip.timer_load_bits()
    }

    /// 9.0.23 `msx_makoto_enable` 의 칩 부분: 램·롬을 끼우고 칩을 새로 만들어, 켜지면 해상도 MIN 으로 리셋
    pub fn enable(&mut self, ram: Option<&'a mut [u8]>, rom: &'a [u8]) {
        self.ram = ram.filter(|r| r.len() >= MAKOTO_RAM_SIZE);
        self.rom = rom;
        self.on = self.ram.is_some();
        self.sw_off = false;
        self.chip = Ym2608::new();
        self.time_reset();
        if self.on {
            self.chip.set_fidelity(ym2608::FIDELITY_MIN);
            self.reset();
        }
    }

    /// 칩 + 칩 바깥(롬·램)을 같이 빌린다 (칩·바깥은 서로 다른 필드라 동시에 &mut)
    fn parts(&mut self) -> Option<(&mut Ym2608, MkHost<'_>)> {
        let ram = self.ram.as_deref_mut()?;
        Some((&mut self.chip, MkHost { io: &mut self.io, rom: self.rom, ram }))
    }

    /// 9.0.23 `mk_time_reset`
    fn time_reset(&mut self) {
        self.clk = 0;
        self.io = MkIo::new();
        self.pos = 0;
        self.acc = [0; 3];
        self.acc_n = 0;
        self.last = [0; 3];
    }

    /// 9.0.23 `ym2608_reset` + `mk_time_reset`
    pub fn reset(&mut self) {
        if let Some((mk, mut host)) = self.parts() {
            mk.reset(&mut host);
        }
        self.time_reset();
    }

    /// 지금 칸을 끝낸다: 모은 표본의 평균(없으면 앞 칸 값) 을 버퍼에 (9.0.23 `mk_flush_bin`)
    fn flush_bin(&mut self) {
        let mut v = self.last;
        if self.acc_n != 0 {
            for (x, &a) in v.iter_mut().zip(&self.acc) {
                *x = (a / self.acc_n) as i16;
            }
        }
        if self.pos < MK_BUF {
            for (b, &x) in self.buf.iter_mut().zip(&v) {
                b[self.pos] = x;
            }
            self.pos += 1;
        }
        self.last = v;
        self.acc = [0; 3];
        self.acc_n = 0;
    }

    /// 칩 한 표본 (48 클록) — 9.0.23 `mk_step`
    fn step(&mut self) {
        let mut o = [[0i32; 3]; 1];
        let Some((mk, mut host)) = self.parts() else { return };
        mk.generate(&mut host, &mut o);
        let o = o[0];
        let center = i64::from(self.clk) + 24;
        let b = if center < 0 { 0 } else { (center as u64 * 48_000 / MK_CLOCK) as usize };
        while self.pos < b && self.pos < MK_BUF {
            self.flush_bin();
        }
        for (a, &x) in self.acc.iter_mut().zip(&o) {
            *a += x;
        }
        self.acc_n += 1;
        self.clk += 48;
        if self.io.busy > 0 {
            self.io.busy -= 48;
        }
        for t in 0..2 {
            if self.io.timer[t] >= 0 {
                self.io.timer[t] -= 48;
                if self.io.timer[t] <= 0 {
                    self.io.timer[t] = -1;
                    if let Some((mk, mut host)) = self.parts() {
                        mk.timer_expired(&mut host, t as u32);
                    }
                }
            }
        }
    }

    /// 이번 프레임 시작에서 `el` CPU 클록 지난 때까지 칩을 돌려 둔다 (읽기·쓰기 전에 불러 시간이 맞게) — 9.0.23 `mk_sync`
    pub fn sync(&mut self, el: u64) {
        if !self.present() {
            return;
        }
        let target = Cycles::new(el).mul_div(MK_CLOCK, MSX_CLOCK_HZ) as i64;
        while i64::from(self.clk) + 48 <= target && self.pos < MK_BUF {
            self.step();
        }
    }

    /// 포트 14h~17h 읽기 (9.0.23 `ior_makoto`: 칩을 지금까지 돌린 뒤 읽음 — 읽기가 상태 깃발을 지울 수 있어 부르는 쪽이 IRQ 선도 맞춤)
    pub fn read(&mut self, el: u64, port: u8) -> Option<u8> {
        self.sync(el);
        let (mk, mut host) = self.parts()?;
        Some(mk.read(&mut host, u32::from(port & 3)))
    }

    /// 포트 14h~17h 쓰기 (9.0.23 `iow_makoto`)
    pub fn write(&mut self, el: u64, port: u8, v: u8) {
        self.sync(el);
        if let Some((mk, mut host)) = self.parts() {
            mk.write(&mut host, u32::from(port & 3), v);
        }
    }

    /// 프레임 끝: 프레임 끝(`el`)까지 칩을 돌리고 칸을 `n` 개까지 채운 뒤, 섞을 칸 수(`buf` 앞쪽)를 돌려준다. 섞은 뒤 [`Makoto::frame_done`]
    pub fn frame_end(&mut self, el: u64, n: usize) -> usize {
        self.sync(el);
        while self.pos < n.min(MK_BUF) {
            self.flush_bin();
        }
        n.min(self.pos)
    }

    /// 다음 프레임은 남은(음수 또는 작은 양수) 클록에서 이어 감
    pub fn frame_done(&mut self, el: u64) {
        self.clk -= Cycles::new(el).mul_div(MK_CLOCK, MSX_CLOCK_HZ) as i32;
        self.pos = 0;
        self.acc = [0; 3];
        self.acc_n = 0;
    }

    /// 상태 저장 (덩이 `MAKO`): 이름은 옮기기 전과 같게 `mk`·`mk_ram`·`mk_clk`… (옛 파일이 그대로 읽힘)
    pub(crate) fn st_flat(&mut self, v: &mut dyn crate::state::Visit) {
        use crate::state::Field;
        self.chip.st(v, "mk");
        if let Some(r) = self.ram.as_deref_mut() {
            let mut r: &mut [u8] = r;
            r.st(v, "mk_ram");
        }
        let Self { clk, pos, acc, acc_n, last, buf, io, .. } = self;
        clk.st(v, "mk_clk");
        pos.st(v, "mk_pos");
        acc.st(v, "mk_acc");
        acc_n.st(v, "mk_acc_n");
        last.st(v, "mk_last");
        buf.st(v, "mk_buf");
        io.st(v, "mk_io");
    }
}

impl Default for Makoto<'_> {
    fn default() -> Self {
        Self::new()
    }
}
