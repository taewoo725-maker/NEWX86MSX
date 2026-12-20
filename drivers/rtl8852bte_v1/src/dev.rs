// made in Kim.T.W. 수정일 : 2026-12-20
//! 칩 하나를 켜는 걸음 기계 ([`Rtw89`]). 리눅스 `rtw89_chip_info_setup` → `rtw89_mac_pwr_on` → `rtw89_mac_partial_init` → `rtw89_fw_download` → `rtw89_parse_efuse_map_ax` 의 길.
//! 걸음마다 시간 예산(수 ms) 안에서 하고 돌아온다 — MSX 와 소리를 멈추지 않는다 (CLAUDE.md 규칙 1·2). 호스트는 `poll` 을 IO 코어에서 자주 부른다.
//!
//! 끝(1단계 완료)에서는 `Failed(STAGE1_DONE)` 을 돌려준다: 칩은 살아났지만 스캔·접속이 아직 없어 쓸 수 없다.

use crate::chan::{self, ChanCtl};
use crate::dot11::{Ap, ApList};
use crate::efuse::{Efuse, EfuseErr};
use crate::fw::{self, FwErr, FwInfo};
use crate::io::{Bus, RegIo};
use crate::link::{Cx, Ctx, Link};
use crate::mac;
use crate::mac_init::{Flow, MacInit};
use crate::phy::{self, BbGain, TableKind, TableRun};
use crate::elm::{self, Elements, Tbl};
use crate::txrx::Dma;
use crate::pci::{self, Pci, PciErr};
use crate::pwr::{self, PwrCtx};
use crate::rfk::Rfk;
use crate::regs::*;

/// 칩 상태
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevState {
    Off,
    Starting,
    Ready,
    /// 실패 번호 (아래 `FAIL_*`; `STAGE1_DONE` 은 "1단계 끝, 살아남")
    Failed(i32),
}

pub const FAIL_NOFW: i32 = 1;
pub const FAIL_GONE: i32 = 2;
pub const FAIL_PWRON: i32 = 3;
pub const FAIL_SECREAD: i32 = 4;
pub const FAIL_SECURE_BOOT: i32 = 5;
pub const FAIL_DMAC: i32 = 6;
pub const FAIL_PCI: i32 = 7;
pub const FAIL_FWPARSE: i32 = 8;
pub const FAIL_CPU: i32 = 9;
pub const FAIL_H2C_PATH: i32 = 10;
pub const FAIL_HDR: i32 = 11;
pub const FAIL_FWDL_PATH: i32 = 12;
pub const FAIL_SECTION: i32 = 13;
pub const FAIL_FWSTATUS: i32 = 14;
pub const FAIL_ALIVE: i32 = 15;
pub const FAIL_EFUSE: i32 = 16;
pub const FAIL_WATCHDOG: i32 = 17;
pub const FAIL_BBRF: i32 = 18;
pub const FAIL_MACINIT: i32 = 19;
pub const FAIL_PHYTBL: i32 = 20;
pub const FAIL_NCTL: i32 = 21;
pub const FAIL_CHAN: i32 = 22;
pub const FAIL_VIF: i32 = 23;
/// 펌웨어 요소(BB·RF·NCTL 표)를 못 읽음
pub const FAIL_ELM: i32 = 24;
/// 송신 세기 표를 못 읽음 — 칩 기본값 송신을 막으려고 켜기를 끝낸다 (내장 드라이버로 되돌아감)
pub const FAIL_TXPWR: i32 = 25;

/// 한 번의 `poll` 이 쓰는 시간 예산 (ms)
const BUDGET_MS: u32 = 6;
/// 전체 감시 (ms)
const WATCHDOG_MS: u32 = 30_000;
/// 리눅스 `FWDL_WAIT_CNT` = 400000 µs
const FWDL_WAIT_MS: u32 = 400;
/// 펌웨어 올리기를 되풀이하는 최대 횟수 (리눅스 `rtw89_fw_download` 의 retry 5 를 줄임)
const FWDL_TRIES: u8 = 3;

/// 걸음
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Off,
    ChipVer,
    PwrOn,
    Secure,
    FwPick,
    DmacPre,
    PciPre,
    CpuEn,
    PathH2c,
    HdrSend,
    PathFwdl,
    Sections,
    Settle,
    WaitAlive,
    EfuseRead,
    /// 2단계: BB·RF 켜기 → MAC 나머지 설정 → BB·RF 껐다 켜기 → 표 올리기 → 채널 → 역할 만들기
    BbRfOn,
    MacInit,
    BbRfReset,
    TblBb,
    TblGain,
    TblRfA,
    TblRfB,
    NctlPre,
    NctlWait,
    TblNctl,
    /// 전파 교정 (RCK·DACK·RX DCK) — 실패해도 이어 간다
    RfkInit,
    PostCfg,
    ChanInit,
    /// 채널을 맞춘 뒤 교정 (RX DCK·IQK) — 실패해도 이어 간다
    RfkChan,
    VifInit(u8),
    Done,
}

/// 호스트가 준 자료 파일 (0 = 펌웨어 묶음)
#[derive(Clone, Copy)]
pub struct Files<'a> {
    pub fw: &'a [u8],
}

pub struct Rtw89<'a, B: Bus> {
    pub bus: B,
    files: Files<'a>,
    state: DevState,
    stage: Stage,
    t0: u32,
    wake: u32,
    deadline: u32,
    pub cv: u8,
    pub acv: u8,
    secure_boot: bool,
    suit: &'a [u8],
    info: Option<FwInfo>,
    pub(crate) pci: Pci,
    efuse: Efuse,
    // 올리기 진행
    attempt: u8,
    sec_idx: usize,
    sec_off: u32,
    powered: bool,
    // 2·3단계
    mi: MacInit,
    tbl: Option<TableRun<'a>>,
    /// 펌웨어 요소 (BB·RF·NCTL 표가 여기서 온다)
    elm: Option<Elements<'a>>,
    nctl_tries: u32,
    pub(crate) gain: BbGain,
    pub(crate) chan: ChanCtl,
    pub(crate) rfk: Rfk,
    pub(crate) dma: Dma,
    pub(crate) link: Link,
    pub(crate) h2c_seq: u8,
}

impl<'a, B: Bus> Rtw89<'a, B> {
    pub fn new(bus: B, files: Files<'a>) -> Self {
        Self {
            bus,
            files,
            state: DevState::Off,
            stage: Stage::Off,
            t0: 0,
            wake: 0,
            deadline: 0,
            cv: 0,
            acv: 0,
            secure_boot: false,
            suit: &[],
            info: None,
            pci: Pci::new(),
            efuse: Efuse::new(),
            attempt: 0,
            sec_idx: 0,
            sec_off: 0,
            powered: false,
            mi: MacInit::new(),
            tbl: None,
            elm: None,
            nctl_tries: 0,
            gain: BbGain::new(),
            chan: ChanCtl::new(),
            rfk: {
                // 8852BT 의 교정은 RCK·DACK·RX DCK·IQK 를 한다 (DPK·TSSI 는 하지 않음 — `rfk.rs` 의 `bt`). RCK·RX DCK 는 원본이 8852B 것과 글자 그대로 같고,
                // DACK·IQK 는 `rtw8852bt_rfk.c` 흐름을 따로 옮겼다 (8852B 흐름을 이 칩에 돌리지 않는다).
                let mut r = Rfk::new();
                r.parts = crate::rfk::PART_RCK | crate::rfk::PART_DACK | crate::rfk::PART_RXDCK | crate::rfk::PART_IQK;
                r.bt = true;
                r
            },
            dma: Dma::new(),
            link: Link::new(),
            h2c_seq: 0,
        }
    }

    pub fn state(&self) -> DevState {
        self.state
    }
    pub fn stage(&self) -> Stage {
        self.stage
    }
    pub fn mac(&self) -> [u8; 6] {
        self.efuse.info.mac
    }

    /// 켜기를 시작한다 (상태 `Starting`). 진행은 `poll`.
    pub fn begin(&mut self) {
        if self.state == DevState::Off {
            self.state = DevState::Starting;
            self.stage = Stage::ChipVer;
            self.t0 = self.bus.ms();
            self.wake = self.t0;
        }
    }

    /// 막고 끝까지 (부팅 때 한 번에). 최대 30 초.
    pub fn start(&mut self) -> DevState {
        self.begin();
        while self.state == DevState::Starting {
            self.poll();
            self.bus.delay_us(200);
        }
        self.state
    }

    /// 칩을 멈춘다 (DMA 끊고 전원 끄기)
    pub fn power_off(&mut self) {
        if self.powered {
            self.pci.ctrl_dma_all(&mut self.bus, false);
            mac::disable_cpu(&mut self.bus);
            let _ = pwr::pwr_off(&mut self.bus);
            self.powered = false;
        }
        self.state = DevState::Off;
        self.stage = Stage::Off;
    }

    fn fail(&mut self, code: i32, why: core::fmt::Arguments<'_>) {
        crate::dnote!(self.bus, "RTW89.fail stage={:?} code={} why={}", self.stage, code, why);
        self.state = DevState::Failed(code);
    }

    fn after_ms(&mut self, ms: u32) {
        self.wake = self.bus.ms().wrapping_add(ms);
    }

    /// 한 걸음 (시간 예산 안에서 여러 단계를 이어 갈 수 있다)
    pub fn poll(&mut self) {
        if self.state == DevState::Ready {
            let now = self.bus.ms();
            self.ready_poll(now);
            return;
        }
        if self.state != DevState::Starting {
            return;
        }
        let start = self.bus.ms();
        if start.wrapping_sub(self.t0) > WATCHDOG_MS {
            self.fail(FAIL_WATCHDOG, format_args!("30s"));
            return;
        }
        if (start.wrapping_sub(self.wake) as i32) < 0 {
            return;
        }
        loop {
            self.step();
            if self.state != DevState::Starting {
                return;
            }
            let now = self.bus.ms();
            if now.wrapping_sub(start) >= BUDGET_MS || (now.wrapping_sub(self.wake) as i32) < 0 {
                return;
            }
        }
    }

    /// 펌웨어 올리기 되풀이 (CPU 켜기부터 다시) 또는 실패
    fn retry_or_fail(&mut self, code: i32, why: core::fmt::Arguments<'_>) {
        if self.attempt < FWDL_TRIES {
            crate::dnote!(self.bus, "RTW89.fwdl retry {} (code {} {})", self.attempt, code, why);
            self.stage = Stage::CpuEn;
        } else {
            self.fail(code, why);
        }
    }

    fn step(&mut self) {
        match self.stage {
            Stage::Off | Stage::Done => {}
            Stage::ChipVer => {
                let id = self.bus.r32(R_AX_SYS_CFG1);
                if id == 0xFFFF_FFFF || id == RTW89_R32_EA || id == RTW89_R32_DEAD {
                    self.fail(FAIL_GONE, format_args!("SYS_CFG1={:08X}", id));
                    return;
                }
                let (cv, acv) = pwr::read_chip_ver(&mut self.bus);
                self.cv = cv;
                self.acv = acv;
                crate::dnote!(self.bus, "RTW89.chip 10EC RTL8852BT cv={} acv={:02X}", cv, acv);
                self.stage = Stage::PwrOn;
            }
            Stage::PwrOn => {
                let ctx = PwrCtx { rfe_type: 0, efuse_valid: false, power_k_valid: false, cv: self.cv };
                match pwr::pwr_on(&mut self.bus, &ctx) {
                    Ok(()) => {
                        self.powered = true;
                        crate::dnote!(self.bus, "RTW89.pwr on ok");
                        self.stage = Stage::Secure;
                    }
                    Err(e) => self.fail(FAIL_PWRON, format_args!("{:?}", e)),
                }
            }
            Stage::Secure => match Efuse::read_secure_bytes(&mut self.bus, self.cv) {
                Ok((b1, b2)) => {
                    self.secure_boot = crate::efuse::secure_boot(b1, b2);
                    crate::dnote!(self.bus, "RTW89.efuse secure_boot={}", self.secure_boot as u8);
                    self.stage = Stage::FwPick;
                }
                Err(e) => self.fail(FAIL_SECREAD, format_args!("{:?}", e)),
            },
            Stage::FwPick => {
                if self.files.fw.is_empty() {
                    self.fail(FAIL_NOFW, format_args!("no firmware file"));
                    return;
                }
                let pick = fw::mfw_select(self.files.fw, fw::TYPE_NORMAL_CE, self.cv).or_else(|_| fw::mfw_select(self.files.fw, fw::TYPE_NORMAL, self.cv));
                let suit = match pick {
                    Ok(s) => s,
                    Err(e) => return self.fail(FAIL_FWPARSE, format_args!("pick {:?}", e)),
                };
                match fw::parse(suit, self.secure_boot) {
                    Ok(i) => {
                        crate::dnote!(self.bus, "RTW89.fw ver={}.{}.{}.{} cmd={} sections={} hdr={}", i.ver[0], i.ver[1], i.ver[2], i.ver[3], i.cmd_ver, i.section_num, i.hdr_len);
                        // 8852BT: 표는 파일 뒤쪽 요소에서만 온다. 못 읽으면 켜기 전에 끝낸다(내장 드라이버로 돌아감).
                        match elm::recognize(self.files.fw) {
                            Ok(e) => {
                                crate::dnote!(self.bus, "RTW89.elm count={} seen=0x{:08X} taken=0x{:08X} dup={} stopped={}", e.count, e.seen, e.taken, e.dup, e.stopped_at.is_some() as u8);
                                self.elm = Some(e);
                            }
                            Err(e) => return self.fail(FAIL_ELM, format_args!("{:?}", e)),
                        }
                        self.suit = suit;
                        self.info = Some(i);
                        self.stage = Stage::DmacPre;
                    }
                    Err(FwErr::SecureBoot) => self.fail(FAIL_SECURE_BOOT, format_args!("secure boot firmware not supported yet")),
                    Err(e) => self.fail(FAIL_FWPARSE, format_args!("{:?}", e)),
                }
            }
            Stage::DmacPre => {
                mac::ctrl_hci_dma_trx(&mut self.bus, true);
                match mac::dmac_pre_init(&mut self.bus) {
                    Ok(()) => {
                        crate::dnote!(self.bus, "RTW89.dmac pre-init ok");
                        self.stage = Stage::PciPre;
                    }
                    Err(e) => self.fail(FAIL_DMAC, format_args!("{:?}", e)),
                }
            }
            Stage::PciPre => match self.pci.mac_pre_init(&mut self.bus) {
                Ok(()) => {
                    crate::dnote!(self.bus, "RTW89.pci pre-init ok");
                    self.stage = Stage::CpuEn;
                }
                Err(e) => self.fail(FAIL_PCI, format_args!("{:?}", e)),
            },
            Stage::CpuEn => {
                self.attempt += 1;
                mac::disable_cpu(&mut self.bus);
                match mac::enable_cpu_dlfw(&mut self.bus) {
                    Ok(()) => {
                        self.sec_idx = 0;
                        self.sec_off = 0;
                        self.deadline = self.bus.ms().wrapping_add(FWDL_WAIT_MS);
                        self.stage = Stage::PathH2c;
                    }
                    Err(e) => self.fail(FAIL_CPU, format_args!("{:?}", e)),
                }
            }
            Stage::PathH2c => {
                if mac::fwdl_path_ready(&mut self.bus, true) {
                    self.stage = Stage::HdrSend;
                } else if (self.bus.ms().wrapping_sub(self.deadline) as i32) > 0 {
                    self.retry_or_fail(FAIL_H2C_PATH, format_args!("H2C path not ready"));
                } else {
                    self.after_ms(1);
                }
            }
            Stage::HdrSend => {
                let Some(i) = self.info else { return self.fail(FAIL_FWPARSE, format_args!("no info")) };
                let mut hdr = [0u8; 32 + fw::SEC_MAX * 16];
                let n = fw::tweak_hdr_v0(self.suit, &i, &mut hdr);
                let h = pci::fwhdr_dl_hdr(n as u32);
                match self.pci.fwcmd_submit(&mut self.bus, Some(h), &hdr[..n], false) {
                    Ok(()) => {
                        self.deadline = self.bus.ms().wrapping_add(FWDL_WAIT_MS);
                        self.stage = Stage::PathFwdl;
                    }
                    Err(PciErr::Full) => self.after_ms(1),
                    Err(e) => self.fail(FAIL_HDR, format_args!("{:?}", e)),
                }
            }
            Stage::PathFwdl => {
                if mac::fwdl_path_ready(&mut self.bus, false) {
                    self.bus.w32(R_AX_HALT_H2C_CTRL, 0);
                    self.bus.w32(R_AX_HALT_C2H_CTRL, 0);
                    crate::dnote!(self.bus, "RTW89.fwdl header ok");
                    self.stage = Stage::Sections;
                } else if (self.bus.ms().wrapping_sub(self.deadline) as i32) > 0 {
                    self.retry_or_fail(FAIL_FWDL_PATH, format_args!("FWDL path not ready"));
                } else {
                    self.after_ms(1);
                }
            }
            Stage::Sections => self.send_sections(),
            Stage::Settle => {
                // 리눅스 `mdelay(5)`
                self.after_ms(5);
                self.deadline = self.wake.wrapping_add(FWDL_WAIT_MS);
                self.stage = Stage::WaitAlive;
            }
            Stage::WaitAlive => {
                let st = mac::fwdl_status(&mut self.bus);
                match st {
                    7 => {
                        crate::dnote!(self.bus, "RTW89.alive firmware ready (attempt {})", self.attempt);
                        self.stage = Stage::EfuseRead;
                    }
                    2..=4 => {
                        let why = ["", "", "checksum fail", "security fail", "cv not match"][st as usize];
                        self.retry_or_fail(FAIL_FWSTATUS, format_args!("{}", why));
                    }
                    _ if (self.bus.ms().wrapping_sub(self.deadline) as i32) > 0 => {
                        self.retry_or_fail(FAIL_ALIVE, format_args!("status={}", st));
                    }
                    _ => self.after_ms(1),
                }
            }
            Stage::BbRfOn | Stage::MacInit | Stage::BbRfReset | Stage::TblBb | Stage::TblGain | Stage::TblRfA | Stage::TblRfB | Stage::NctlPre | Stage::NctlWait | Stage::TblNctl | Stage::RfkInit | Stage::PostCfg | Stage::ChanInit | Stage::RfkChan | Stage::VifInit(_) => self.step2(),
            Stage::EfuseRead => match self.efuse.step(&mut self.bus, self.cv, 48) {
                Ok(true) => {
                    let m = self.efuse.info.mac;
                    crate::dnote!(
                        self.bus,
                        "RTW89.efuse ok mac={:02X}:{:02X}:{:02X}:xx:xx:xx rfe={} xtal_k={} autoload={} power_k={}",
                        m[0],
                        m[1],
                        m[2],
                        self.efuse.info.rfe_type,
                        self.efuse.info.xtal_k,
                        self.efuse.info.valid as u8,
                        self.efuse.info.power_k_valid as u8
                    );
                    // 송신 세기 상한: efuse 의 송신 세기 칸을 믿을 수 있으면 보통(10 dBm), 아니면 가장 낮게(6 dBm)
                    self.chan.plan = crate::txpwr::TxPlan::from_efuse(&self.efuse.info);
                    // 값 표: 펌웨어 요소에서 (RFE 는 방금 읽은 efuse 의 것)
                    self.chan.tab = match &self.elm {
                        Some(e) => crate::txpwr::TxTables::from_elm(e, self.efuse.info.rfe_type),
                        None => crate::txpwr::TxTables::NONE,
                    };
                    crate::dnote!(self.bus, "RTW89.txpwr tab ok={} rfe={} n_byr={} n_lmt={} n_ru={} n_shape={}", self.chan.tab.ok as u8, self.efuse.info.rfe_type, self.chan.tab.n[0], self.chan.tab.n[1], self.chan.tab.n[2], self.chan.tab.n[3]);
                    if !self.chan.tab.ok {
                        return self.fail(FAIL_TXPWR, format_args!("txpwr tables missing"));
                    }
                    crate::dnote!(self.bus, "RTW89.txpwr plan level={:?} cap_half_db={} efuse_parsed={}", self.chan.plan.level, self.chan.plan.cap_mac, self.efuse.info.tx.parsed as u8);
                    crate::dnote!(self.bus, "RTW89.stage1 done");
                    self.stage = Stage::BbRfOn;
                }
                Ok(false) => {}
                Err(e) => {
                    let _: EfuseErr = e;
                    self.fail(FAIL_EFUSE, format_args!("{:?}", e));
                }
            },
        }
    }

    /// 표 하나를 시작한다
    fn begin_table(&mut self, st: Stage) {
        let Some(e) = self.elm.as_ref() else { return self.fail(FAIL_ELM, format_args!("no elements")) };
        let (t, k): (Option<Tbl<'a>>, TableKind) = match st {
            Stage::TblBb => (e.bb, TableKind::Bb),
            Stage::TblGain => (e.bb_gain, TableKind::BbGain),
            Stage::TblRfA => (e.rf[0], TableKind::Rf(0)),
            Stage::TblRfB => (e.rf[1], TableKind::Rf(1)),
            _ => (e.nctl, TableKind::Bb),
        };
        // BB 이득 표는 없어도 된다(리눅스: `if (bb_gain_table)`). 나머지는 recognize 가 이미 확인했다.
        let t = match (t, k) {
            (Some(t), _) => t,
            (None, TableKind::BbGain) => Tbl::new(&[]),
            (None, _) => return self.fail(FAIL_ELM, format_args!("table {:?} missing", st)),
        };
        self.tbl = Some(TableRun::new(t, k));
        self.stage = st;
    }

    fn run_table(&mut self, next: Stage) {
        let (rfe, cv) = (self.efuse.info.rfe_type, self.cv);
        let Some(t) = self.tbl.as_mut() else { return self.fail(FAIL_PHYTBL, format_args!("no table")) };
        match t.step(&mut self.bus, rfe, cv, &mut self.gain, 64) {
            Ok(true) => {
                crate::dnote!(self.bus, "RTW89.table {:?} rows={}", self.stage, t.applied);
                self.tbl = None;
                match next {
                    Stage::NctlPre => self.stage = next,
                    Stage::RfkInit => {
                        self.rfk.rfe = rfe;
                        self.chan.rfe = rfe;
                        self.rfk.start_init(&mut self.bus, 6);
                        self.wake = self.rfk.wake();
                        self.stage = next;
                    }
                    s => self.begin_table(s),
                }
            }
            Ok(false) => self.wake = t.wake(),
            Err(e) => {
                let st = self.stage;
                self.fail(FAIL_PHYTBL, format_args!("{:?} {:?}", st, e))
            }
        }
    }

    /// 2·3단계 걸음 (리눅스 `rtw89_core_start` 의 순서)
    fn step2(&mut self) {
        match self.stage {
            Stage::BbRfOn => match chan::enable_bb_rf(&mut self.bus) {
                Ok(()) => {
                    self.mi = MacInit::new();
                    self.stage = Stage::MacInit;
                }
                Err(e) => self.fail(FAIL_BBRF, format_args!("on {:?}", e)),
            },
            Stage::MacInit => match self.mi.step(&mut self.bus) {
                Ok(Flow::Next) => {
                    if self.mi.done() {
                        crate::dnote!(self.bus, "RTW89.macinit ok");
                        self.stage = Stage::BbRfReset;
                    }
                }
                Ok(Flow::Again) => self.after_ms(1),
                Err(e) => {
                    let at = self.mi.step;
                    self.fail(FAIL_MACINIT, format_args!("{:?} at {:?}", e, at))
                }
            },
            Stage::BbRfReset => {
                let r = chan::disable_bb_rf(&mut self.bus).and_then(|()| chan::enable_bb_rf(&mut self.bus));
                match r {
                    Ok(()) => self.begin_table(Stage::TblBb),
                    Err(e) => self.fail(FAIL_BBRF, format_args!("reset {:?}", e)),
                }
            }
            Stage::TblBb => self.run_table(Stage::TblGain),
            Stage::TblGain => self.run_table(Stage::TblRfA),
            Stage::TblRfA => self.run_table(Stage::TblRfB),
            Stage::TblRfB => self.run_table(Stage::NctlPre),
            Stage::NctlPre => {
                phy::nctl_preinit_start(&mut self.bus);
                self.nctl_tries = 0;
                self.stage = Stage::NctlWait;
            }
            Stage::NctlWait => {
                if phy::nctl_poll(&mut self.bus) == 4 {
                    self.begin_table(Stage::TblNctl);
                } else {
                    self.nctl_tries += 1;
                    if self.nctl_tries > 100 {
                        self.fail(FAIL_NCTL, format_args!("0x8080 never 4"));
                    } else {
                        self.after_ms(1);
                    }
                }
            }
            Stage::TblNctl => self.run_table(Stage::RfkInit),
            Stage::RfkInit => {
                if self.rfk.step(&mut self.bus) {
                    crate::dnote!(self.bus, "RTW89.rfk init done fail={:#x}", self.rfk.fail_mask);
                    self.stage = Stage::PostCfg;
                } else {
                    self.wake = self.rfk.wake();
                }
            }
            Stage::PostCfg => {
                // rtw89_mac_cfg_ppdu_status (켜기), 데이터·관리 TX 채널 풀기
                let v = B_AX_PPDU_STAT_RPT_EN | B_AX_APP_MAC_INFO_RPT | B_AX_APP_PLCP_HDR_RPT | B_AX_PPDU_STAT_RPT_CRC32;
                self.bus.w32(R_AX_PPDU_STAT, v);
                self.bus.mask32(R_AX_HW_RPT_FWD, B_AX_FWD_PPDU_STAT_MASK, RTW89_PRPT_DEST_HOST);
                self.dma.reset();
                self.dma.enable_tx(&mut self.bus);
                self.chan.request(6);
                self.stage = Stage::ChanInit;
            }
            Stage::ChanInit => {
                if self.chan.step(&mut self.bus, &self.gain) {
                    crate::dnote!(self.bus, "RTW89.chan ok ch={}", self.chan.cur);
                    self.rfk.start_chan(&mut self.bus, self.chan.cur);
                    self.wake = self.rfk.wake();
                    self.stage = Stage::RfkChan;
                }
            }
            Stage::RfkChan => {
                if self.rfk.step(&mut self.bus) {
                    crate::dnote!(self.bus, "RTW89.rfk chan done fail={:#x}", self.rfk.fail_mask);
                    self.deadline = self.bus.ms().wrapping_add(500);
                    self.stage = Stage::VifInit(0);
                } else {
                    self.wake = self.rfk.wake();
                }
            }
            Stage::VifInit(n) => {
                let mac = self.efuse.info.mac;
                let body = match n {
                    0 => crate::h2c::role_maintain(RTW89_ROLE_CREATE),
                    1 => crate::h2c::join_info(true, RTW89_NET_TYPE_NO_LINK),
                    2 => crate::h2c::addr_cam(&mac, &[0; 6], 0, RTW89_NET_TYPE_NO_LINK),
                    3 => crate::h2c::default_cmac_tbl(false),
                    _ => {
                        // 보낸 명령을 펌웨어가 가져갈 때까지 (못 가져가면 죽은 펌웨어)
                        if self.pci.fwcmd_outstanding(&mut self.bus) == 0 {
                            crate::dnote!(self.bus, "RTW89.ready (vif created)");
                            self.stage = Stage::Done;
                            self.state = DevState::Ready;
                            self.link.vif_ready = true;
                        } else if (self.bus.ms().wrapping_sub(self.deadline) as i32) > 0 {
                            self.fail(FAIL_VIF, format_args!("h2c not consumed"));
                        } else {
                            self.after_ms(1);
                        }
                        return;
                    }
                };
                let hdr = crate::h2c::pkt_hdr(self.h2c_seq, body.class, body.func, body.len as u32);
                match self.pci.fwcmd_submit(&mut self.bus, Some(hdr), body.bytes(), false) {
                    Ok(()) => {
                        self.h2c_seq = self.h2c_seq.wrapping_add(1);
                        self.stage = Stage::VifInit(n + 1);
                    }
                    Err(PciErr::Full) => self.after_ms(1),
                    Err(e) => self.fail(FAIL_VIF, format_args!("{:?}", e)),
                }
            }
            _ => {}
        }
    }

    // ---------------------------------------------------------------- 준비된 뒤 (와이파이 쪽)
    fn ctx(&mut self) -> Ctx<'_, B> {
        let mac = self.efuse.info.mac;
        Ctx { bus: &mut self.bus, dma: &mut self.dma, chan: &mut self.chan, rfk: &mut self.rfk, gain: &self.gain, link: &mut self.link, pci: &mut self.pci, h2c_seq: &mut self.h2c_seq, mac }
    }

    fn ready_poll(&mut self, now: u32) {
        self.ctx().poll(now);
    }

    pub fn scan_start(&mut self) -> bool {
        self.state == DevState::Ready && self.ctx().scan_begin()
    }
    pub fn scanning(&self) -> bool {
        self.link.scan_active
    }
    pub fn aps(&self) -> &ApList {
        &self.link.aps
    }
    pub fn assoc_start(&mut self, ap: &Ap, ssid: &[u8]) -> bool {
        if self.state != DevState::Ready {
            return false;
        }
        let ok = self.link.assoc_begin(ap, ssid);
        if ok {
            self.ctx().set_rx_filter(false);
        }
        ok
    }
    pub fn cx_state(&self) -> Cx {
        self.link.cx
    }
    pub fn install_key(&mut self, pairwise: bool, ccmp: bool, idx: u8, key: &[u8]) -> bool {
        self.link.install_key(pairwise, ccmp, idx, key)
    }
    pub fn set_port_open(&mut self, open: bool) {
        self.link.port_open = open;
    }
    pub fn disassoc(&mut self) {
        if self.state == DevState::Ready {
            self.ctx().disassoc();
        }
    }
    pub fn tx_eth(&mut self, eth: &[u8]) -> bool {
        // 채널을 바꾸는 중(송신 세기가 아직 안 쓰인 틈)에는 보내지 않는다 — 부르는 쪽이 다시 시도(링이 찼을 때와 같은 `false`)
        if self.state != DevState::Ready || self.chan.busy() || !self.link.can_tx_data(eth) {
            return false;
        }
        self.ctx().tx_data(eth)
    }
    pub fn rx_eth(&mut self, buf: &mut [u8]) -> usize {
        self.link.rx_pop(buf)
    }
    pub fn link_lost(&self) -> bool {
        self.link.lost
    }

    /// 구역 조각 보내기: 한 걸음에 몇 개 (링이 차면 다음 걸음)
    fn send_sections(&mut self) {
        let Some(i) = self.info else { return self.fail(FAIL_FWPARSE, format_args!("no info")) };
        let mut sent = 0;
        while self.sec_idx < i.section_num {
            let s = i.sec[self.sec_idx];
            let total = if s.ignore {
                0
            } else if s.len_override != 0 && s.len_override <= s.len {
                s.len_override
            } else {
                s.len
            };
            if self.sec_off >= total {
                self.sec_idx += 1;
                self.sec_off = 0;
                continue;
            }
            let n = (total - self.sec_off).min(i.part_size);
            let a = (s.off + self.sec_off) as usize;
            let Some(chunk) = self.suit.get(a..a + n as usize) else { return self.fail(FAIL_SECTION, format_args!("range")) };
            match self.pci.fwcmd_submit(&mut self.bus, None, chunk, true) {
                Ok(()) => {
                    self.sec_off += n;
                    sent += 1;
                    if sent >= 8 {
                        return;
                    }
                }
                Err(PciErr::Full) => {
                    self.after_ms(1);
                    return;
                }
                Err(e) => return self.fail(FAIL_SECTION, format_args!("{:?}", e)),
            }
        }
        // 다 보냈다. 링이 비기를 기다린 뒤 5 ms 쉬고 상태를 본다.
        if self.pci.fwcmd_outstanding(&mut self.bus) == 0 {
            crate::dnote!(self.bus, "RTW89.fwdl sections sent");
            self.stage = Stage::Settle;
        } else {
            self.after_ms(1);
        }
    }
}
