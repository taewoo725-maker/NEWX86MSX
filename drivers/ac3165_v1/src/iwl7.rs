// made in Kim.T.W. 수정일 : 2026-12-19
//! 인텔 7000 집안 무선랜 드라이버 — **Dual Band Wireless-AC 3165** (PCI 8086:3165·3166) · **AC 7265 "D"** (8086:095A·095B, HW_REV 0x210),
//! 펌웨어 `iwlwifi-7265D-29.ucode`. 리눅스 iwlwifi 의 1세대 PCIe 전송(`pcie/trans.c`·`pcie/tx.c`·`pcie/rx.c`)과 옛 mvm 길(`mvm/fw.c`·`mvm/nvm.c`·
//! `iwl-phy-db.c`·`mvm/scan.c` LMAC·`mvm/mac-ctxt.c`·`mvm/binding.c`·`mvm/sta.c`·`mvm/time-event.c`·`mvm/tx.c`·`mvm/rx.c`)을 옮겼다
//! (SPDX GPL-2.0 OR BSD-3-Clause, Copyright Intel Corporation · Intel Mobile Communications GmbH · Intel Deutschland GmbH, THIRD-PARTY-NOTICES 참조).
//! 실제 칩으로는 **아직 시험 전**이다 (2026-12-18 회사 두 번째 노트북 = 시험 PC 2번 의 AC 3165 용).
//!
//! 22000·AX210 드라이버([`crate::iwl`])와 크게 다른 점:
//! - 펌웨어를 **호스트가 DMA 서비스 채널 9 로 직접 싣는다** (조각 ≤ 128 KiB, 끝은 `CSR_INT` FH_TX 비트) → `CSR_RESET = 0` 으로 CPU 시작.
//! - 펌웨어가 둘: **켜기용(INIT)** 을 먼저 돌려 NVM(MAC·SKU)을 읽고 보정(PHY DB)을 받은 뒤, 칩을 멈추고 **본 펌웨어(RT)** 를 다시 싣고
//!   받은 보정을 그대로 돌려준다 (`iwl_run_init_mvm_ucode` → `iwl_mvm_load_rt_fw` → `iwl_send_phy_db_data`).
//! - 수신은 4 바이트 빈 칸 링 하나(256 칸, 칸 i = 버퍼 i 고정), 송신은 128 바이트 TFD · 256 칸 링 · 31 큐 한 덩이 바이트 수 표,
//!   스케줄러는 ALIVE 뒤 호스트가 명령 큐만 켜고(`iwl_pcie_tx_start`) 나머지 큐는 펌웨어가 SCD_QUEUE_CFG 로 켠다 (DQA).
//! - 명령을 보내는 동안 MAC 을 깨워 둔다 (`apmg_wake_up_wa`: 명령 큐가 빌 때까지 `MAC_ACCESS_REQ`).
//! - 스캔은 LMAC 스캔(0x51, 수동), 접속은 PHY 문맥 → BINDING → MAC(BSSID) → ADD_STA(공유기 0) → 큐 5(TID 8, VO) → 시간 사건 →
//!   인증·결합 → ADD_STA(aid) → MAC(결합·DTIM) → TIME_QUOTA. QoS 없는 데이터는 리눅스처럼 TID 8 큐(5)로 같이 나간다.
//! - 4-way·CCMP 는 22000 과 같이 소프트웨어 (칩에 키를 넣지 않는다, 리눅스 `swcrypto=1`).
//!
//! 켜기·스캔·접속 모두 `poll` 이 조금씩 나아가고 기다림은 시계로 잰다. 바쁜 기다림은 레지스터 확인 몇 ms 뿐이다.
//! 이 판에 없는 것: HT/VHT(레거시 a/b/g), 칩 암호화, 절전(CAM), 속도 조절(고정 속도), BT 공존 세부, LTR, 빠른 재접속.

use crate::dev::{AssocState, DevState, KeyInfo, WifiDev};
use crate::dnote;
use crate::dot11::{self, Ap, ApList};
use crate::iwl::Chip;
use crate::iwl7_cmd::{self as k, Alive};
use crate::iwl_cmd::{self as c, get16, get32};
use crate::iwl_fw::{self as fw, Image};
pub use crate::rtw_io::Bus;
use crate::wpa::{self, Aes128};

// ---------------------------------------------------------------- DMA 배치 (4 GiB 아래, 시작은 4 KiB 맞춤)
/// 수신 빈 칸 링 (256 × 4 바이트, 256 맞춤) · 상태 (16 바이트)
pub const D_RBD: usize = 0x0000;
pub const D_STTS: usize = 0x0400;
/// keep-warm 쪽 (4 KiB)
pub const D_KW: usize = 0x1000;
/// 바이트 수 표 (31 큐 × 320 × 2 = 19840, 1 KiB 맞춤)
pub const D_BC: usize = 0x2000;
/// TFD 링 (256 × 128 = 32 KiB): 명령 큐 0 · 송신 큐 5 · 나머지 큐가 같이 가리키는 빈 링
pub const D_CMDQ: usize = 0x8000;
pub const D_TXQ: usize = 0x10000;
pub const D_DUMMY: usize = 0x18000;
/// 명령 버퍼 32 칸 × 4 KiB (PHY DB 한 칸이 클 수 있다) · 송신 버퍼 32 칸 × 2 KiB
pub const D_CMD_BUF: usize = 0x20000;
pub const D_TX_BUF: usize = 0x40000;
/// 펌웨어 조각 한 번 싣는 자리 (128 KiB, `FH_MEM_TB_MAX_LENGTH`)
pub const D_FWB: usize = 0x60000;
/// 수신 버퍼 256 × 4 KiB
pub const D_RXB: usize = 0x80000;
pub const DMA_NEED: usize = D_RXB + RXN * RB_SIZE;

const RXN: usize = 256;
const RB_SIZE: usize = 4096;
const RING: u16 = 256;
const CMD_WIN: usize = 32;
const CMD_SLOT: usize = 4096;
const TX_BUFS: u16 = 32;
const TX_SLOT: usize = 2048;
const FW_CHUNK: usize = 0x20000;
const RX_BUDGET: usize = 16;
/// 명령이 없을 때 칩 오류를 확인하는 간격 (ms). 명령을 보낸 동안은 poll 마다.
const ERR_CHECK_MS: u32 = 20;
/// 한 번의 poll 에 DMA 에서 읽는 바이트 (넘으면 다음 poll 로) — 캐시 안 되는 메모리라 많이 읽으면 MSX 가 멈춘다
const RX_BYTE_BUDGET: usize = 6 * 1024;
const CMD_TIMEOUT_MS: u32 = 2000;
const ALIVE_TIMEOUT_MS: u32 = 2000;
const INIT_TIMEOUT_MS: u32 = 2000;
/// 펌웨어 조각 하나 DMA 끝 비트를 이만큼 못 보면 그냥 다음으로 (128 KiB 는 1 ms 안에 끝난다; 리눅스는 5 초)
const CHUNK_FALLBACK_MS: u32 = 50;
const SCAN_PASS_MS: u32 = 8000;
const SCAN_PASSES: u32 = 2;
const PROT_WAIT_MS: u32 = 520;
const BCN_WAIT_MS: u32 = 300;
const TX_STALE_MS: u32 = 3000;
const BEACON_LOSS_MS: u32 = 10_000;

/// 켜기 실패 번호 (`DevState::Failed`, 22000 드라이버와 같은 뜻)
pub const FAIL_FWFILE: i32 = 1;
pub const FAIL_NODEV: i32 = 2;
pub const FAIL_PREPARE: i32 = 3;
pub const FAIL_CLOCK: i32 = 4;
pub const FAIL_DMA: i32 = 5;
pub const FAIL_ALIVE: i32 = 6;
pub const FAIL_CMD: i32 = 7;
pub const FAIL_FWERR: i32 = 8;
pub const FAIL_MAC: i32 = 9;
pub const FAIL_TIMEOUT: i32 = 11;
pub const FAIL_PHYDB: i32 = 14;

/// PHY DB (보정 결과) 보관
const PDB_BYTES: usize = 24 * 1024;
const PDB_N: usize = 48;

/// 켜기 단계
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Probe,
    /// 카드 준비 (`iwl_pcie_prepare_card_hw`) → `next`
    Prep,
    /// 레지스터 비트 기다림 → `next`
    WaitReg,
    Firmware,
    /// `start_hw`: SW 리셋 → 준비 → APM
    StartHw,
    /// APM 켜기 (`iwl_pcie_apm_init`): 비트 → NIC 켜기 → APMG
    Apm0,
    Apm1,
    /// `start_fw`: 준비 → 인터럽트 지우기 → APM → NIC 설정·수신·송신
    StartFw0,
    StartFw1,
    FwNic,
    FwLoad,
    AliveWait,
    Init,
    /// INIT 펌웨어 뒤 칩 멈춤 (`_iwl_trans_pcie_stop_device`) → 본 펌웨어
    Stop,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cx {
    Idle,
    Tear(u8),
    Setup(u8),
    Prot(u32),
    Auth(u8, u32),
    Assoc(u8, u32),
    Bss(u8),
    Done,
    Failed(i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Own {
    Init,
    Scan,
    Cx,
}

#[derive(Clone, Copy, Debug)]
struct Pend {
    seq: u16,
    id: u16,
    who: Own,
    t0: u32,
    done: bool,
}

enum Gate {
    Go,
    Wait,
    Timeout(u16),
}

const HAVE_PHY: u16 = 1;
const HAVE_BIND: u16 = 2;
const HAVE_MACB: u16 = 4;
const HAVE_STA: u16 = 8;
const HAVE_Q: u16 = 16;
const HAVE_ASSOC: u16 = 32;
const HAVE_QUOTA: u16 = 64;

const RXQ: usize = 16;
const RXQ_BYTES: usize = 1536;

/// 마지막 공유기 비콘 (MAC 문맥의 DTIM 시각)
#[derive(Clone, Copy, Debug, Default)]
struct Bcn {
    t: u32,
    tsf: u64,
    gp2: u32,
    bi: u32,
    dtim_count: u32,
    dtim_period: u32,
}

/// 인텔 7000 집안 칩 드라이버
pub struct Iwl7<'a, B: Bus> {
    bus: B,
    chip: &'static Chip,
    file: &'a [u8],
    img: Image,
    state: DevState,
    stage: Stage,
    next: Stage,
    apm_next: Stage,
    wake: u32,
    deadline: u32,
    sub: u32,
    prep_n: u32,
    wait_reg: u32,
    wait_mask: u32,
    wait_want: u32,
    wait_why: &'static str,
    in_start: bool,
    /// 지금 본 펌웨어(RT) 차례인가 (아니면 켜기용 INIT)
    rt: bool,
    fw_running: bool,
    pub hw_rev: u32,
    mac: [u8; 6],
    tx_ant: u8,
    rx_ant: u8,
    nvm_ver: u16,
    nvm_sku: u16,
    /// MCC 가 허락한 2.4 GHz 칸 (비트 0 = 1 번) · 5 GHz 칸 ([`k::CH5`])
    ch2: u16,
    ch5: u32,
    // 펌웨어 싣기
    sec_i: usize,
    sec_off: usize,
    chunk_busy: bool,
    chunk_ext: bool,
    chunk_t0: u32,
    chunks: u32,
    chunk_miss: u32,
    alive: Alive,
    got_alive: bool,
    init_done: bool,
    // PHY DB
    pdb: [u8; PDB_BYTES],
    pdb_used: usize,
    /// (종류, chg, 자리, 길이)
    pdb_ent: [(u16, u16, u32, u16); PDB_N],
    pdb_n: usize,
    pdb_last: i32,
    pdb_sent: u32,
    // 수신
    rx_read: usize,
    rx_wptr: u32,
    rb: [u8; RB_SIZE],
    fr: [u8; 2400],
    fr_len: usize,
    last_chan: u8,
    last_rssi: i32,
    last_gp2: u32,
    pub rx_frames: u32,
    pub rx_bad: u32,
    pub rx_notifs: u32,
    /// 마지막 수신 한 번: 버퍼 수 · 읽은 바이트 · 처음 4 패킷의 (묶음<<8 | 번호) — `IWL7.slow` 줄용
    rx_last: (u16, u16, [u16; 4]),
    /// 마지막 수신 한 번의 구간 시간 ms: 상태 읽기 · 버퍼 읽기·처리 · 쓰기 위치 알림
    rx_t: [u32; 3],
    /// 마지막 칩 오류 확인(`CSR_INT` 읽기) 때 — 쉬는 동안은 [`ERR_CHECK_MS`] 에 한 번 (2번 PC: 이 읽기 한 번이 가끔 9~10 ms)
    err_at: u32,
    /// 마지막으로 읽은 `CSR_INT` (느린 줄용)
    last_int: u32,
    pub tx_done: u32,
    // 명령
    cmd_wp: u16,
    cmd_rp: u16,
    pend: Option<Pend>,
    hold: bool,
    rsp: [u8; 2112],
    rsp_len: usize,
    err_logged: bool,
    // 송신 (큐 5)
    tx_wp: u16,
    tx_rp: u16,
    tx_live: bool,
    tx_t: u32,
    // 스캔
    aps: ApList,
    scan_active: bool,
    scan_sent: bool,
    scan_done: bool,
    scan_pass: u32,
    scan_deadline: u32,
    // 접속
    cx: Cx,
    want_cx: bool,
    have: u16,
    tgt: Ap,
    tgt_ssid: [u8; 32],
    tgt_ssid_len: usize,
    listen: bool,
    bcq: bool,
    auth_status: Option<u16>,
    assoc_status: Option<(u16, u16)>,
    deauthed: bool,
    prot_started: bool,
    te_uid: u32,
    te_live: bool,
    bss_t0: u32,
    bcn: Bcn,
    linked: bool,
    lost: bool,
    last_bcn: u32,
    saw_bcn: bool,
    aid: u16,
    tk: Option<Aes128>,
    gtk: Option<Aes128>,
    gtk_raw: [u8; 16],
    grp_tkip: bool,
    txpn: [u8; 6],
    port_open: bool,
    rxq: [[u8; RXQ_BYTES]; RXQ],
    rxq_len: [u16; RXQ],
    rxq_head: usize,
    rxq_tail: usize,
    plain: [u8; 2400],
}

impl<'a, B: Bus> Iwl7<'a, B> {
    /// `fw` = `iwlwifi-7265D-29.ucode` 파일 내용
    pub fn new(bus: B, fw: &'a [u8], chip: &'static Chip) -> Self {
        Self {
            bus,
            chip,
            file: fw,
            img: Image::default(),
            state: DevState::Off,
            stage: Stage::Probe,
            next: Stage::Probe,
            apm_next: Stage::StartFw0,
            wake: 0,
            deadline: 0,
            sub: 0,
            prep_n: 0,
            wait_reg: 0,
            wait_mask: 0,
            wait_want: 0,
            wait_why: "",
            in_start: false,
            rt: false,
            fw_running: false,
            hw_rev: 0,
            mac: [0; 6],
            tx_ant: 1,
            rx_ant: 1,
            nvm_ver: 0,
            nvm_sku: 0,
            ch2: 0,
            ch5: 0,
            sec_i: 0,
            sec_off: 0,
            chunk_busy: false,
            chunk_ext: false,
            chunk_t0: 0,
            chunks: 0,
            chunk_miss: 0,
            alive: Alive::default(),
            got_alive: false,
            init_done: false,
            pdb: [0; PDB_BYTES],
            pdb_used: 0,
            pdb_ent: [(0, 0, 0, 0); PDB_N],
            pdb_n: 0,
            pdb_last: -1,
            pdb_sent: 0,
            rx_read: 0,
            rx_wptr: 0,
            rb: [0; RB_SIZE],
            fr: [0; 2400],
            fr_len: 0,
            last_chan: 0,
            last_rssi: -128,
            last_gp2: 0,
            rx_frames: 0,
            rx_bad: 0,
            rx_notifs: 0,
            rx_last: (0, 0, [0; 4]),
            rx_t: [0; 3],
            err_at: 0u32.wrapping_sub(ERR_CHECK_MS),
            last_int: 0,
            tx_done: 0,
            cmd_wp: 0,
            cmd_rp: 0,
            pend: None,
            hold: false,
            rsp: [0; 2112],
            rsp_len: 0,
            err_logged: false,
            tx_wp: 0,
            tx_rp: 0,
            tx_live: false,
            tx_t: 0,
            aps: ApList::new(),
            scan_active: false,
            scan_sent: false,
            scan_done: false,
            scan_pass: 0,
            scan_deadline: 0,
            cx: Cx::Idle,
            want_cx: false,
            have: 0,
            tgt: Ap::EMPTY,
            tgt_ssid: [0; 32],
            tgt_ssid_len: 0,
            listen: false,
            bcq: false,
            auth_status: None,
            assoc_status: None,
            deauthed: false,
            prot_started: false,
            te_uid: 0,
            te_live: false,
            bss_t0: 0,
            bcn: Bcn::default(),
            linked: false,
            lost: false,
            last_bcn: 0,
            saw_bcn: false,
            aid: 0,
            tk: None,
            gtk: None,
            gtk_raw: [0; 16],
            grp_tkip: false,
            txpn: [0; 6],
            port_open: false,
            rxq: [[0; RXQ_BYTES]; RXQ],
            rxq_len: [0; RXQ],
            rxq_head: 0,
            rxq_tail: 0,
            plain: [0; 2400],
        }
    }

    pub fn into_bus(self) -> B {
        self.bus
    }

    pub fn bus(&mut self) -> &mut B {
        &mut self.bus
    }

    pub fn chip(&self) -> &'static Chip {
        self.chip
    }

    pub fn stage(&self) -> Stage {
        self.stage
    }

    pub fn begin(&mut self) {
        if self.state == DevState::Off {
            self.state = DevState::Starting;
            self.stage = Stage::Probe;
            self.sub = 0;
            self.rt = false;
            self.pend = None;
            self.wake = self.bus.ms();
        }
    }

    /// 막고 끝까지 켠다 (부팅 때 메인 코어가 한 번). 최대 30 초.
    pub fn start(&mut self) -> DevState {
        self.begin();
        self.in_start = true;
        let t0 = self.bus.ms();
        while self.state == DevState::Starting {
            if self.bus.ms().wrapping_sub(t0) > 30_000 {
                dnote!(self.bus, "IWL7.fail stage={:?} code={} why=start_timeout", self.stage, FAIL_TIMEOUT);
                self.state = DevState::Failed(FAIL_TIMEOUT);
                break;
            }
            let now = self.bus.ms();
            if (now.wrapping_sub(self.wake) as i32) < 0 {
                self.bus.delay_us(200);
                continue;
            }
            self.init_step();
            self.bus.delay_us(20);
        }
        self.in_start = false;
        self.state
    }

    /// 칩을 멈추고 돌려준다 (`_iwl_trans_pcie_stop_device` + `iwl_trans_pcie_op_mode_leave`: ME 에 WAKE_ME 를 알림)
    pub fn power_off(&mut self) {
        self.listen = false;
        if self.state == DevState::Off {
            return;
        }
        self.stop_dma();
        let v = self.prph_r(k::APMG_PCIDEV_STT);
        self.prph_w(k::APMG_PCIDEV_STT, v | k::APMG_STT_WAKE_ME);
        self.bus.delay_us(5000);
        self.apm_stop();
        self.bus.w32(c::CSR_INT_MASK, 0);
        self.bus.w32(c::CSR_INT, 0xFFFF_FFFF);
        self.state = DevState::Off;
    }

    fn fail(&mut self, code: i32, why: &str) {
        dnote!(self.bus, "IWL7.fail stage={:?} rt={} sub={} code={} why={}", self.stage, u8::from(self.rt), self.sub, code, why);
        let _ = why;
        self.state = DevState::Failed(code);
    }

    fn after_ms(&mut self, ms: u32) {
        self.wake = self.bus.ms().wrapping_add(ms);
    }

    fn set_deadline(&mut self, ms: u32) {
        self.deadline = self.bus.ms().wrapping_add(ms);
    }

    fn past_deadline(&mut self) -> bool {
        (self.bus.ms().wrapping_sub(self.deadline) as i32) >= 0
    }

    // ------------------------------------------------------------ 레지스터
    fn set_bit(&mut self, r: u32, b: u32) {
        let v = self.bus.r32(r);
        self.bus.w32(r, v | b);
    }

    fn clr_bit(&mut self, r: u32, b: u32) {
        let v = self.bus.r32(r);
        self.bus.w32(r, v & !b);
    }

    fn poll_bits(&mut self, r: u32, mask: u32, want: u32, us: u32) -> bool {
        let mut t = 0;
        loop {
            if self.bus.r32(r) & mask == want {
                return true;
            }
            if t >= us {
                return false;
            }
            self.bus.delay_us(10);
            t += 10;
        }
    }

    /// NIC 접근 잡기 (`iwl_trans_pcie_grab_nic_access`, 7000 은 기다림 없이 바로 확인, 최대 15 ms)
    fn grab(&mut self) -> bool {
        self.set_bit(c::CSR_GP_CNTRL, c::GP_MAC_ACCESS_REQ);
        let ok = self.poll_bits(c::CSR_GP_CNTRL, c::GP_MAC_CLOCK_READY | c::GP_GOING_TO_SLEEP, c::GP_MAC_CLOCK_READY, 15_000);
        if !ok {
            if !self.hold {
                self.clr_bit(c::CSR_GP_CNTRL, c::GP_MAC_ACCESS_REQ);
            }
            dnote!(self.bus, "IWL7.nic res=fail why=grab gp={:#x}", self.bus.r32(c::CSR_GP_CNTRL));
        }
        ok
    }

    /// 놓기 — 명령을 보내는 중(`hold`)이면 깨워 둔 채로 (`apmg_wake_up_wa`)
    fn release(&mut self) {
        if !self.hold {
            self.clr_bit(c::CSR_GP_CNTRL, c::GP_MAC_ACCESS_REQ);
        }
    }

    fn prph_r(&mut self, reg: u32) -> u32 {
        if !self.grab() {
            return 0xFFFF_FFFF;
        }
        self.bus.w32(c::HBUS_TARG_PRPH_RADDR, c::prph_addr(reg));
        let v = self.bus.r32(c::HBUS_TARG_PRPH_RDAT);
        self.release();
        v
    }

    fn prph_w(&mut self, reg: u32, v: u32) {
        if !self.grab() {
            return;
        }
        self.bus.w32(c::HBUS_TARG_PRPH_WADDR, c::prph_addr(reg));
        self.bus.w32(c::HBUS_TARG_PRPH_WDAT, v);
        self.release();
    }

    fn prph_set(&mut self, reg: u32, b: u32) {
        let v = self.prph_r(reg);
        self.prph_w(reg, v | b);
    }

    fn prph_clr(&mut self, reg: u32, b: u32) {
        let v = self.prph_r(reg);
        self.prph_w(reg, v & !b);
    }

    fn sram_r(&mut self, addr: u32, out: &mut [u32]) {
        if !self.grab() {
            return;
        }
        self.bus.w32(c::HBUS_TARG_MEM_RADDR, addr);
        for w in out.iter_mut() {
            *w = self.bus.r32(c::HBUS_TARG_MEM_RDAT);
        }
        self.release();
    }

    fn sram_w(&mut self, addr: u32, vals: &[u32]) {
        if !self.grab() {
            return;
        }
        self.bus.w32(k::HBUS_TARG_MEM_WADDR, addr);
        for &v in vals {
            self.bus.w32(k::HBUS_TARG_MEM_WDAT, v);
        }
        self.release();
    }

    fn pa(&self, off: usize) -> u32 {
        self.bus.dma_addr(off)
    }

    fn set_hw_ready(&mut self) -> bool {
        self.set_bit(c::CSR_HW_IF_CONFIG, c::HW_IF_PCI_OWN_SET);
        let ok = self.poll_bits(c::CSR_HW_IF_CONFIG, c::HW_IF_PCI_OWN_SET, c::HW_IF_PCI_OWN_SET, 50);
        if ok {
            self.set_bit(c::CSR_MBOX_SET, c::MBOX_OS_ALIVE);
        }
        ok
    }

    fn go_prep(&mut self, next: Stage) {
        self.next = next;
        self.prep_n = 0;
        self.stage = Stage::Prep;
    }

    fn go_wait(&mut self, reg: u32, mask: u32, want: u32, ms: u32, why: &'static str, next: Stage) {
        self.wait_reg = reg;
        self.wait_mask = mask;
        self.wait_want = want;
        self.wait_why = why;
        self.next = next;
        self.set_deadline(ms);
        self.stage = Stage::WaitReg;
    }

    /// `iwl_pcie_activate_nic`: INIT_DONE → MAC 시계 (최대 25 ms)
    fn go_activate(&mut self, next: Stage) {
        self.set_bit(c::CSR_GP_CNTRL, c::GP_INIT_DONE);
        self.go_wait(c::CSR_GP_CNTRL, c::GP_MAC_CLOCK_READY, c::GP_MAC_CLOCK_READY, 25, "clock", next);
    }

    fn sw_reset(&mut self, next: Stage) {
        self.set_bit(c::CSR_RESET, c::RESET_SW_RESET);
        self.after_ms(5);
        self.go_prep(next);
    }

    fn st_prep(&mut self) {
        if self.set_hw_ready() {
            self.stage = self.next;
            return;
        }
        if self.prep_n == 0 {
            self.set_bit(c::CSR_DBG_LINK_PWR_MGMT, c::RESET_LINK_PWR_MGMT_DISABLED);
            self.set_bit(c::CSR_HW_IF_CONFIG, c::HW_IF_WAKE_ME);
            self.set_deadline(1800);
            self.prep_n = 1;
            self.after_ms(1);
            return;
        }
        if self.past_deadline() {
            self.fail(FAIL_PREPARE, "prepare_card");
        } else {
            if self.prep_n.is_multiple_of(150) {
                self.set_bit(c::CSR_HW_IF_CONFIG, c::HW_IF_WAKE_ME);
            }
            self.prep_n += 1;
            self.after_ms(1);
        }
    }

    // ------------------------------------------------------------ 켜기 걸음
    fn init_step(&mut self) {
        if self.state != DevState::Starting {
            return;
        }
        let now = self.bus.ms();
        if self.fw_running {
            if self.check_fw_error() {
                return;
            }
            self.rx_poll(now);
        }
        match self.stage {
            Stage::Probe => {
                self.hw_rev = self.bus.r32(c::CSR_HW_REV);
                if self.hw_rev == 0xFFFF_FFFF || self.hw_rev == 0 {
                    self.fail(FAIL_NODEV, "hw_rev");
                    return;
                }
                let d = self.hw_rev & 0xFFF0 == 0x210;
                dnote!(self.bus, "IWL7.probe res=ok hw_rev={:#x} type_7265d={} chip={}", self.hw_rev, u8::from(d), self.chip.name);
                if !d && self.chip.devices.contains(&0x095A) {
                    // 7265 (D 아님)·3160 은 다른 펌웨어(7265-17 등)가 필요하다
                    self.fail(FAIL_FWFILE, "not_7265d");
                    return;
                }
                self.go_prep(Stage::Firmware);
            }
            Stage::Prep => self.st_prep(),
            Stage::WaitReg => {
                if self.bus.r32(self.wait_reg) & self.wait_mask == self.wait_want {
                    self.stage = self.next;
                } else if self.past_deadline() {
                    let w = self.wait_why;
                    self.fail(FAIL_CLOCK, w);
                } else {
                    self.after_ms(1);
                }
            }
            Stage::Firmware => self.st_firmware(),
            Stage::StartHw => {
                self.apm_next = Stage::StartFw0;
                self.sw_reset(Stage::Apm0);
            }
            Stage::Apm0 => {
                // `iwl_pcie_apm_init` (7000: L0S 나가기 시계 끔이 더 있다)
                self.set_bit(c::CSR_GIO_CHICKEN_BITS, k::GIO_CHICKEN_DIS_L0S_EXIT_TIMER);
                self.set_bit(c::CSR_GIO_CHICKEN_BITS, c::GIO_CHICKEN_L1A_NO_L0S_RX);
                self.set_bit(c::CSR_DBG_HPET_MEM, c::HPET_MEM_VAL);
                self.set_bit(c::CSR_HW_IF_CONFIG, c::HW_IF_HAP_WAKE);
                self.set_bit(c::CSR_GIO, c::GIO_L0S_DISABLED);
                self.go_activate(Stage::Apm1);
            }
            Stage::Apm1 => {
                // APMG: DMA 시계 켜기 → 20 µs → L1-Active 끔 → RF-kill 끼어들기 지우기
                self.prph_w(k::APMG_CLK_EN, k::APMG_CLK_DMA_RQT);
                self.bus.delay_us(20);
                self.prph_set(k::APMG_PCIDEV_STT, k::APMG_STT_L1_ACT_DIS);
                self.prph_w(k::APMG_RTC_INT_STT, k::APMG_RTC_INT_RFKILL);
                if self.apm_next == Stage::StartFw0 {
                    self.bus.w32(c::CSR_INT_MASK, c::INT_RF_KILL);
                    let rf_on = self.bus.r32(c::CSR_GP_CNTRL) & c::GP_HW_RF_KILL_SW != 0;
                    dnote!(self.bus, "IWL7.start_hw res=ok rt={} rfkill={}", u8::from(self.rt), u8::from(!rf_on));
                }
                self.stage = self.apm_next;
            }
            Stage::StartFw0 => self.go_prep(Stage::StartFw1),
            Stage::StartFw1 => {
                // `iwl_trans_pcie_start_fw`: 인터럽트 끄고 지우기 → RF·명령 막힘 비트 → NIC 초기화(APM 다시)
                self.bus.w32(c::CSR_INT_MASK, 0);
                self.bus.w32(c::CSR_INT, 0xFFFF_FFFF);
                self.bus.w32(c::CSR_FH_INT_STATUS, 0xFFFF_FFFF);
                self.bus.w32(c::CSR_GP1_CLR, c::GP1_SW_BIT_RFKILL);
                self.bus.w32(c::CSR_GP1_CLR, c::GP1_CMD_BLOCKED);
                self.bus.w32(c::CSR_INT, 0xFFFF_FFFF);
                self.apm_next = Stage::FwNic;
                self.stage = Stage::Apm0;
            }
            Stage::FwNic => self.st_fw_nic(),
            Stage::FwLoad => self.st_fw_load(now),
            Stage::AliveWait => {
                if self.got_alive {
                    let a = self.alive;
                    dnote!(
                        self.bus,
                        "IWL7.alive res={} rt={} status={:#06x} len={} ver={}.{} lmac_err={:#x} scd={:#x} chunks={} miss={}",
                        if a.status == c::ALIVE_OK { "ok" } else { "fail" },
                        u8::from(self.rt),
                        a.status,
                        a.len,
                        a.major,
                        a.minor,
                        a.lmac_err,
                        a.scd_base,
                        self.chunks,
                        self.chunk_miss
                    );
                    if a.status != c::ALIVE_OK {
                        self.fail(FAIL_ALIVE, "status");
                        return;
                    }
                    self.tx_start();
                    self.stage = Stage::Init;
                    self.sub = 0;
                    self.deadline = 0;
                } else if self.past_deadline() {
                    dnote!(self.bus, "IWL7.alive res=fail why=timeout rt={} int={:#x} rx_read={} notifs={}", u8::from(self.rt), self.bus.r32(c::CSR_INT), self.rx_read, self.rx_notifs);
                    self.fail(FAIL_ALIVE, "timeout");
                } else {
                    self.after_ms(1);
                }
            }
            Stage::Init => {
                if self.rt {
                    self.st_rt(now);
                } else {
                    self.st_init(now);
                }
            }
            Stage::Stop => {
                if self.sub == 0 {
                    // INIT 펌웨어 끝 → 칩 멈춤 (본 펌웨어는 처음부터 다시 싣는다)
                    self.fw_running = false;
                    self.pend = None;
                    self.stop_dma();
                    self.set_bit(c::CSR_RESET, c::RESET_STOP_MASTER);
                    let _ = self.poll_bits(c::CSR_RESET, c::RESET_MASTER_DISABLED, c::RESET_MASTER_DISABLED, 100);
                    self.set_bit(c::CSR_RESET, c::RESET_SW_RESET);
                    self.sub = 1;
                    self.after_ms(5);
                } else {
                    self.clr_bit(c::CSR_GP_CNTRL, c::GP_INIT_DONE);
                    self.bus.w32(c::CSR_INT_MASK, 0);
                    self.bus.w32(c::CSR_INT, 0xFFFF_FFFF);
                    self.rt = true;
                    self.sub = 0;
                    self.stage = Stage::StartHw;
                }
            }
            Stage::Done => {}
        }
    }

    fn st_firmware(&mut self) {
        let name = self.chip.fw_files[0];
        if self.file.is_empty() {
            dnote!(self.bus, "IWL7.fw res=fail why=missing name={}", name);
            self.fail(FAIL_FWFILE, "missing");
            return;
        }
        match fw::parse_gen1(self.file) {
            Ok(im) => {
                let rt: usize = im.lmac[..im.n_lmac].iter().map(|s| s.len as usize).sum();
                let ini: usize = im.init[..im.n_init].iter().map(|s| s.len as usize).sum();
                dnote!(
                    self.bus,
                    "IWL7.fw res=ok name={} ver={} rt_secs={} rt_bytes={} init_secs={} init_bytes={} cpus={} scan_ch={} phy_sku={:#x} calib_rt={:#x}/{:#x} calib_init={:#x}/{:#x}",
                    name,
                    im.ver,
                    im.n_lmac,
                    rt,
                    im.n_init,
                    ini,
                    im.n_cpu,
                    im.n_scan_channels,
                    im.phy_sku,
                    im.calib[0].0,
                    im.calib[0].1,
                    im.calib[1].0,
                    im.calib[1].1
                );
                if im.n_cpu > 1 {
                    // 7265D 는 CPU 하나 — 둘이면 다른 펌웨어
                    self.fail(FAIL_FWFILE, "dual_cpu");
                    return;
                }
                if self.bus.dma_size() < DMA_NEED {
                    self.fail(FAIL_DMA, "dma_small");
                    return;
                }
                self.img = im;
                let (t, r) = (im.tx_ant(), im.rx_ant());
                self.tx_ant = if t == 0 { 1 } else { t };
                self.rx_ant = if r == 0 { 1 } else { r };
                self.rt = false;
                self.stage = Stage::StartHw;
            }
            Err(e) => {
                dnote!(self.bus, "IWL7.fw res=fail why=parse err={:?} name={}", e, name);
                let _ = e;
                self.fail(FAIL_FWFILE, "parse");
            }
        }
    }

    /// `iwl_pcie_nic_init`: 전원(VMAIN) → NIC 설정 → 수신 → 송신 → 그림자 레지스터 → 펌웨어 싣기 준비
    fn st_fw_nic(&mut self) {
        let v = self.prph_r(k::APMG_PS_CTRL);
        self.prph_w(k::APMG_PS_CTRL, v & !k::APMG_PS_VAL_MSK);
        // `iwl_mvm_nic_config`: MAC 단계 · PHY 종류·단계·대시 · RADIO_SI (8000 앞)
        let phy = self.img.phy_sku;
        let mut val = self.hw_rev & c::HW_IF_MSK_MAC_STEP_DASH;
        val |= (phy & 3) << 10 | ((phy >> 2) & 3) << 14 | ((phy >> 4) & 3) << 12 | c::HW_IF_BIT_RADIO_SI;
        let mask = c::HW_IF_MSK_MAC_STEP_DASH | c::HW_IF_MSK_PHY_TYPE | c::HW_IF_MSK_PHY_STEP | c::HW_IF_MSK_PHY_DASH | c::HW_IF_BIT_RADIO_SI | c::HW_IF_BIT_MAC_SI;
        let cur = self.bus.r32(c::CSR_HW_IF_CONFIG);
        self.bus.w32(c::CSR_HW_IF_CONFIG, (cur & !mask) | val);
        self.prph_set(k::APMG_PS_CTRL, k::APMG_PS_EARLY_PWR_OFF_RESET_DIS);
        self.rx_init();
        self.tx_init();
        self.set_bit(c::CSR_MAC_SHADOW_REG_CTRL, 0x800F_FFFF);
        // 펌웨어 싣기 끼어들기만 (`iwl_enable_fw_load_int`) · RF 비트 두 번
        self.bus.w32(c::CSR_INT_MASK, k::INT_FH_TX);
        self.bus.w32(c::CSR_GP1_CLR, c::GP1_SW_BIT_RFKILL);
        self.bus.w32(c::CSR_GP1_CLR, c::GP1_SW_BIT_RFKILL);
        self.sec_i = 0;
        self.sec_off = 0;
        self.chunk_busy = false;
        self.chunks = 0;
        self.chunk_miss = 0;
        self.got_alive = false;
        self.init_done = false;
        self.stage = Stage::FwLoad;
    }

    /// 수신 (`iwl_pcie_rx_init` → `iwl_pcie_rx_hw_init`): 빈 칸 256 개 모두 버퍼 i, 쓰기 자리 248
    fn rx_init(&mut self) {
        let mut rbd = [0u8; RXN * 4];
        for (i, e) in rbd.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            e.copy_from_slice(&(self.pa(D_RXB + i * RB_SIZE) >> 8).to_le_bytes());
        }
        self.bus.dma_write(D_RBD, &rbd);
        self.bus.dma_write(D_STTS, &[0u8; 16]);
        self.bus.fence();
        let (base, stts) = (self.pa(D_RBD) >> 8, self.pa(D_STTS) >> 4);
        if self.grab() {
            self.bus.w32(k::FH_RX_CONFIG, 0);
            self.bus.w32(k::FH_RX_RBDCB_WPTR, 0);
            self.bus.w32(k::FH_RX_FLUSH, 0);
            self.bus.w32(k::FH_RX_RDPTR, 0);
            self.bus.w32(k::FH_RX_WPTR, 0);
            self.bus.w32(k::FH_RX_RBDCB_BASE, base);
            self.bus.w32(k::FH_RX_STTS_WPTR, stts);
            self.bus.w32(k::FH_RX_CONFIG, k::FH_RX_CONFIG_VAL);
            self.release();
        }
        self.bus.w8(c::CSR_INT_COALESCING, c::INT_TIMEOUT_DEF);
        self.rx_read = 0;
        self.rx_wptr = (RXN as u32 - 1) & !7;
        self.bus.w32(k::FH_RX_WPTR, self.rx_wptr);
    }

    /// 송신 (`iwl_pcie_tx_init`): FIFO 끔 → keep-warm → 31 큐 링 바닥 → 스케줄러 자동 켜기·31 큐
    fn tx_init(&mut self) {
        self.bus.dma_write(D_KW, &[0u8; 4096]);
        self.bus.dma_write(D_BC, &[0u8; k::BC_TBL_BYTES]);
        for base in [D_CMDQ, D_TXQ, D_DUMMY] {
            self.bus.dma_write(base, &[0u8; RING as usize * k::TFD_SIZE]);
        }
        self.bus.fence();
        self.prph_w(k::SCD_TXFACT, 0);
        let kw = self.pa(D_KW) >> 4;
        let mut rings = [0u32; k::N_QUEUES as usize];
        for (q, r) in rings.iter_mut().enumerate() {
            let off = match q as u16 {
                k::Q_CMD => D_CMDQ,
                k::Q_MGMT => D_TXQ,
                _ => D_DUMMY,
            };
            *r = self.pa(off) >> 8;
        }
        if self.grab() {
            self.bus.w32(k::FH_KW_MEM_ADDR, kw);
            for (q, &r) in rings.iter().enumerate() {
                self.bus.w32(k::fh_cbbc(q as u32), r);
            }
            self.release();
        }
        self.prph_set(k::SCD_GP_CTRL, k::SCD_GP_AUTO_ACTIVE | k::SCD_GP_31_QUEUES);
        self.cmd_wp = 0;
        self.cmd_rp = 0;
        self.tx_wp = 0;
        self.tx_rp = 0;
        self.tx_live = false;
    }

    /// 펌웨어 조각 싣기 (`iwl_pcie_load_given_ucode` → `iwl_pcie_load_section` → `iwl_pcie_load_firmware_chunk_fh`): 한 번에 한 덩이
    fn st_fw_load(&mut self, now: u32) {
        if self.chunk_busy {
            let int = self.bus.r32(c::CSR_INT);
            let waited = now.wrapping_sub(self.chunk_t0);
            if int & k::INT_FH_TX == 0 && waited < CHUNK_FALLBACK_MS {
                self.after_ms(0);
                return;
            }
            if int & k::INT_FH_TX != 0 {
                self.bus.w32(c::CSR_INT, k::INT_FH_TX);
                self.bus.w32(c::CSR_FH_INT_STATUS, k::FH_INT_TX_MASK);
            } else {
                self.chunk_miss += 1;
                dnote!(self.bus, "IWL7.fwload int=miss sec={} off={:#x} waited={} tssr={:#x}", self.sec_i, self.sec_off, waited, self.bus.r32(k::FH_TSSR_TX_STATUS));
            }
            if self.chunk_ext {
                self.prph_clr(k::LMPM_CHICK, 1);
            }
            self.chunk_busy = false;
            let len = self.cur_secs().get(self.sec_i).map_or(0, |s| s.len as usize);
            self.sec_off += FW_CHUNK;
            if self.sec_off >= len {
                self.sec_i += 1;
                self.sec_off = 0;
            }
        }
        let secs = self.cur_secs();
        let Some(&s) = secs.get(self.sec_i) else {
            // 다 실었다 → CPU 시작 (`CSR_RESET = 0`)
            dnote!(self.bus, "IWL7.fwload res=ok rt={} secs={} chunks={} miss={}", u8::from(self.rt), secs.len(), self.chunks, self.chunk_miss);
            self.bus.w32(c::CSR_INT_MASK, 0);
            self.bus.w32(c::CSR_RESET, 0);
            self.fw_running = true;
            self.got_alive = false;
            self.set_deadline(ALIVE_TIMEOUT_MS);
            self.stage = Stage::AliveWait;
            return;
        };
        let n = (s.len as usize - self.sec_off).min(FW_CHUNK);
        let a = s.off as usize + self.sec_off;
        let Some(d) = self.file.get(a..a + n) else {
            self.fail(FAIL_FWFILE, "section_range");
            return;
        };
        self.bus.dma_write(D_FWB, d);
        self.bus.fence();
        let dst = s.addr + self.sec_off as u32;
        self.chunk_ext = (k::FW_MEM_EXT_START..=k::FW_MEM_EXT_END).contains(&dst);
        if self.chunk_ext {
            self.prph_set(k::LMPM_CHICK, 1);
        }
        let pa = self.pa(D_FWB);
        if !self.grab() {
            self.fail(FAIL_CLOCK, "fwload_grab");
            return;
        }
        self.bus.w32(k::fh_tx_config(k::FH_SRVC_CHNL), 0);
        self.bus.w32(k::FH_SRVC_SRAM_ADDR, dst);
        self.bus.w32(k::FH_TFDIB_CTRL0, pa);
        self.bus.w32(k::FH_TFDIB_CTRL1, n as u32);
        self.bus.w32(k::FH_TX_BUF_STS, k::FH_TX_BUF_STS_VAL);
        self.bus.w32(k::fh_tx_config(k::FH_SRVC_CHNL), k::FH_TX_CONFIG_LOAD);
        self.release();
        self.chunk_busy = true;
        self.chunk_t0 = self.bus.ms();
        self.chunks += 1;
    }

    fn cur_secs(&self) -> &[fw::Sec] {
        if self.rt { &self.img.lmac[..self.img.n_lmac] } else { &self.img.init[..self.img.n_init] }
    }

    /// ALIVE 뒤 스케줄러 (`iwl_pcie_tx_start`): SRAM 문맥 지우기 → 바이트 수 표 → 명령 큐(0, FIFO 7) 켜기 → FIFO·DMA 채널 → L1-Active
    fn tx_start(&mut self) {
        let base = self.prph_r(k::SCD_SRAM_BASE);
        self.sram_w(base + k::SCD_CTX_OFF, &[0u32; k::SCD_CLEAR_DWORDS]);
        let bc = self.pa(D_BC) >> 10;
        self.prph_w(k::SCD_DRAM_BASE, bc);
        self.prph_w(k::SCD_EN_CTRL, 0);
        self.prph_w(k::scd_status(0), k::SCD_INACTIVE);
        self.prph_clr(k::SCD_AGGR_SEL, 1);
        if self.grab() {
            self.bus.w32(c::HBUS_TARG_WRPTR, 0);
            self.release();
        }
        self.prph_w(k::scd_rdptr(0), 0);
        self.sram_w(base + k::SCD_CTX_OFF, &[0, k::SCD_CTX2_64]);
        self.prph_w(k::scd_status(0), k::SCD_CMDQ_STATUS);
        self.prph_w(k::SCD_EN_CTRL, 1);
        self.prph_w(k::SCD_TXFACT, 0xFF);
        if self.grab() {
            for ch in 0..8 {
                self.bus.w32(k::fh_tx_config(ch), k::FH_TX_CONFIG_RUN);
            }
            let v = self.bus.r32(k::FH_TX_CHICKEN_BITS);
            self.bus.w32(k::FH_TX_CHICKEN_BITS, v | k::FH_TX_CHICKEN_SCD_AUTO_RETRY_EN);
            self.release();
        }
        self.prph_clr(k::APMG_PCIDEV_STT, k::APMG_STT_L1_ACT_DIS);
        self.cmd_wp = 0;
        self.cmd_rp = 0;
        dnote!(self.bus, "IWL7.txstart scd_base={:#x} alive_scd={:#x}", base, self.alive.scd_base);
    }

    /// DMA 멈춤 (`iwl_pcie_tx_stop` · `iwl_pcie_rx_stop` · DMA 시계 끔)
    fn stop_dma(&mut self) {
        self.bus.w32(c::CSR_INT_MASK, 0);
        self.bus.w32(c::CSR_INT, 0xFFFF_FFFF);
        self.bus.w32(c::CSR_FH_INT_STATUS, 0xFFFF_FFFF);
        self.bus.w32(k::CSR_DRAM_INT_TBL, 0);
        self.prph_w(k::SCD_TXFACT, 0);
        if self.grab() {
            for ch in 0..8 {
                self.bus.w32(k::fh_tx_config(ch), 0);
            }
            let ok = self.poll_bits(k::FH_TSSR_TX_STATUS, 0x00FF_0000, 0x00FF_0000, 5000);
            self.bus.w32(k::FH_RX_CONFIG, 0);
            let rok = self.poll_bits(k::FH_RX_STATUS, k::FH_RX_STATUS_IDLE, k::FH_RX_STATUS_IDLE, 1000);
            if !ok || !rok {
                dnote!(self.bus, "IWL7.stop tx_idle={} rx_idle={}", u8::from(ok), u8::from(rok));
            }
            self.release();
        }
        self.prph_w(k::APMG_CLK_DIS, k::APMG_CLK_DMA_RQT);
        self.bus.delay_us(5);
        self.hold = false;
        self.clr_bit(c::CSR_GP_CNTRL, c::GP_MAC_ACCESS_REQ);
        self.tx_live = false;
    }

    /// `iwl_pcie_apm_stop`: 버스 주인 멈춤 → SW 리셋 → INIT_DONE 끔
    fn apm_stop(&mut self) {
        self.set_bit(c::CSR_RESET, c::RESET_STOP_MASTER);
        let _ = self.poll_bits(c::CSR_RESET, c::RESET_MASTER_DISABLED, c::RESET_MASTER_DISABLED, 100);
        self.set_bit(c::CSR_RESET, c::RESET_SW_RESET);
        self.bus.delay_us(5000);
        self.clr_bit(c::CSR_GP_CNTRL, c::GP_INIT_DONE);
    }

    fn check_fw_error(&mut self) -> bool {
        let int = self.bus.r32(c::CSR_INT);
        self.last_int = int;
        if int == 0xFFFF_FFFF || int & (c::INT_SW_ERR | c::INT_HW_ERR) == 0 {
            return false;
        }
        if !self.err_logged {
            self.err_logged = true;
            let a = self.alive.lmac_err;
            let mut l = [0u32; 32];
            if a != 0 {
                self.sram_r(a, &mut l);
            }
            dnote!(self.bus, "IWL7.fwerr int={:#x} rt={} stage={:?} sub={} ptr={:#x} last_cmd={:#06x}", int, u8::from(self.rt), self.stage, self.sub, a, self.pend.map_or(0, |p| p.id));
            // `iwl_error_event_table`: valid · error_id · trm0 · trm1 · blink2 · ilink1 · ilink2 · data1 · data2 · data3 · bcon_time · tsf_lo · tsf_hi · gp1 · gp2 · … · hcmd(23) · isr0~4 · last_cmd_id(29)
            dnote!(self.bus, "IWL7.fwerr valid={:#x} id={:#x} trm0={:#x} trm1={:#x} blink2={:#x} ilink1={:#x} ilink2={:#x}", l[0], l[1], l[2], l[3], l[4], l[5], l[6]);
            dnote!(self.bus, "IWL7.fwerr data1={:#x} data2={:#x} data3={:#x} gp1={:#x} gp2={:#x} hcmd={:#x} isr0={:#x} last={:#x}", l[7], l[8], l[9], l[13], l[14], l[23], l[24], l[29]);
            let _ = (l, int, a);
        }
        self.fail(FAIL_FWERR, "fw_error");
        true
    }

    // ------------------------------------------------------------ 명령
    /// 명령 하나 (리눅스 `iwl_pcie_enqueue_hcmd`): 묶음 0 은 4 바이트 머리. TFD 는 링 칸 `wp`(0..255), 버퍼는 `wp % 32`.
    fn send(&mut self, who: Own, id: u16, data: &[u8]) -> bool {
        let hl = if id >> 8 == 0 { 4 } else { 8 };
        let total = hl + data.len();
        if self.pend.is_some() || total > CMD_SLOT {
            return false;
        }
        let wp = self.cmd_wp;
        let slot = D_CMD_BUF + (usize::from(wp) % CMD_WIN) * CMD_SLOT;
        let mut h = [0u8; 8];
        let _ = k::cmd_hdr(&mut h, id, wp, data.len() as u16, 0);
        self.bus.dma_write(slot, &h[..hl]);
        self.bus.dma_write(slot + hl, data);
        let a = self.pa(slot);
        let mut t = [0u8; k::TFD_SIZE];
        if total > k::FIRST_TB {
            k::tfd(&mut t, &[(a, k::FIRST_TB as u16), (a + k::FIRST_TB as u32, (total - k::FIRST_TB) as u16)]);
        } else {
            k::tfd(&mut t, &[(a, total as u16)]);
        }
        self.bus.dma_write(D_CMDQ + usize::from(wp) * k::TFD_SIZE, &t);
        self.bus.fence();
        // `apmg_wake_up_wa`: 명령 큐가 빌 때까지 MAC 을 깨워 둔다
        if !self.hold {
            if !self.grab() {
                return false;
            }
            self.hold = true;
        }
        self.cmd_wp = (wp + 1) % RING;
        self.bus.w32(c::HBUS_TARG_WRPTR, u32::from(self.cmd_wp));
        let now = self.bus.ms();
        dnote!(self.bus, "IWL7.cmd id={:#06x} len={} seq={}", id, data.len(), wp);
        self.pend = Some(Pend { seq: wp, id, who, t0: now, done: false });
        true
    }

    fn gate(&mut self, who: Own, now: u32) -> Gate {
        match self.pend {
            None => Gate::Go,
            Some(p) if p.who != who => Gate::Wait,
            Some(p) if p.done => {
                self.pend = None;
                Gate::Go
            }
            Some(p) if now.wrapping_sub(p.t0) > CMD_TIMEOUT_MS => {
                self.pend = None;
                self.hold = false;
                self.release();
                Gate::Timeout(p.id)
            }
            Some(_) => Gate::Wait,
        }
    }

    fn init_gate(&mut self, now: u32) -> bool {
        match self.gate(Own::Init, now) {
            Gate::Go => true,
            Gate::Wait => {
                self.after_ms(1);
                false
            }
            Gate::Timeout(id) => {
                dnote!(self.bus, "IWL7.cmd res=fail id={:#06x} why=timeout rt={} sub={}", id, u8::from(self.rt), self.sub);
                let _ = id;
                self.fail(FAIL_CMD, "init_cmd");
                false
            }
        }
    }

    /// 켜기용(INIT) 펌웨어 (`iwl_run_init_mvm_ucode`): BT → NVM(HW·SW) → TX_ANT → PHY_CFG(INIT 보정) → INIT_COMPLETE 까지 PHY DB 모으기
    fn st_init(&mut self, now: u32) {
        if !self.init_gate(now) {
            return;
        }
        let mut b = [0u8; 64];
        let ok = match self.sub {
            0 => {
                let n = c::bt_config(&mut b, self.img.has_capa(fw::CAPA_BT_MPLUT));
                self.send(Own::Init, k::C_BT_CONFIG, &b[..n])
            }
            1 => {
                let n = k::nvm_read(&mut b, 0, 0, 2048);
                self.send(Own::Init, k::C_NVM_ACCESS, &b[..n])
            }
            2 => {
                match k::parse_nvm_rsp(&self.rsp[..self.rsp_len]) {
                    Some((_, len, 0)) => {
                        let hw = &self.rsp[8..8 + usize::from(len)];
                        if let Some(m) = k::nvm_mac(hw) {
                            self.mac = m;
                        }
                        dnote!(self.bus, "IWL7.nvm section=0 len={} mac={:02x}:{:02x}:{:02x}:..", len, self.mac[0], self.mac[1], self.mac[2]);
                    }
                    r => {
                        dnote!(self.bus, "IWL7.nvm res=fail section=0 rsp={:?} rsp_len={}", r, self.rsp_len);
                    }
                }
                let n = k::nvm_read(&mut b, 1, 0, 2048);
                self.send(Own::Init, k::C_NVM_ACCESS, &b[..n])
            }
            3 => {
                match k::parse_nvm_rsp(&self.rsp[..self.rsp_len]) {
                    Some((_, len, 0)) => {
                        if let Some((v, s)) = k::nvm_sw(&self.rsp[8..8 + usize::from(len)]) {
                            self.nvm_ver = v;
                            self.nvm_sku = s;
                        }
                        dnote!(self.bus, "IWL7.nvm section=1 len={} ver={:#x} sku={:#x}", len, self.nvm_ver, self.nvm_sku);
                    }
                    r => {
                        dnote!(self.bus, "IWL7.nvm res=fail section=1 rsp={:?} rsp_len={}", r, self.rsp_len);
                    }
                }
                if !c::mac_valid(&self.mac) {
                    self.fail(FAIL_MAC, "no_mac");
                    return;
                }
                let rf_on = self.bus.r32(c::CSR_GP_CNTRL) & c::GP_HW_RF_KILL_SW != 0;
                if !rf_on {
                    // 리눅스도 RF-kill 이면 여기서 그만둔다 (보정 없음)
                    dnote!(self.bus, "IWL7.rfkill res=on — 무선 스위치가 꺼져 있다");
                }
                let n = c::tx_ant(&mut b, self.tx_ant);
                self.send(Own::Init, k::C_TX_ANT, &b[..n])
            }
            4 => {
                let (fl, ev) = self.img.calib[1];
                let n = k::phy_cfg(&mut b, self.img.phy_sku, fl, ev);
                self.send(Own::Init, k::C_PHY_CFG, &b[..n])
            }
            5 => {
                if self.deadline == 0 {
                    self.set_deadline(INIT_TIMEOUT_MS);
                }
                if !self.init_done {
                    if self.past_deadline() {
                        dnote!(self.bus, "IWL7.init_complete res=fail why=timeout phydb={}", self.pdb_n);
                        self.fail(FAIL_CMD, "init_complete");
                    } else {
                        self.after_ms(1);
                    }
                    return;
                }
                let cnt = |t: u16, s: &Self| s.pdb_ent[..s.pdb_n].iter().filter(|e| e.0 == t).count();
                dnote!(
                    self.bus,
                    "IWL7.init_complete res=ok phydb cfg={} nch={} papd={} txp={} bytes={}",
                    cnt(1, self),
                    cnt(2, self),
                    cnt(4, self),
                    cnt(5, self),
                    self.pdb_used
                );
                self.stage = Stage::Stop;
                self.sub = 0;
                return;
            }
            _ => return,
        };
        if ok {
            self.sub += 1;
            if self.sub == 5 {
                self.deadline = 0;
            }
        } else {
            self.after_ms(1);
        }
    }

    /// PHY DB 다음 칸 (리눅스 `iwl_send_phy_db_data` 순서: CFG → NCH → PAPD 0.. → TXP 0..)
    fn pdb_next(&self) -> Option<usize> {
        let rank = |t: u16| match t {
            1 => 0,
            2 => 1,
            4 => 2,
            _ => 3,
        };
        let key = |e: &(u16, u16, u32, u16)| (rank(e.0) << 16) | i32::from(e.1);
        self.pdb_ent[..self.pdb_n].iter().enumerate().filter(|(_, e)| key(e) > self.pdb_last).min_by_key(|(_, e)| key(e)).map(|(i, _)| i)
    }

    /// 본 펌웨어 (`iwl_mvm_load_rt_fw` → `iwl_mvm_up`)
    fn st_rt(&mut self, now: u32) {
        if !self.init_gate(now) {
            return;
        }
        let mut b = [0u8; 160];
        let ok = match self.sub {
            0 => {
                self.pdb_last = -1;
                self.pdb_sent = 0;
                let n = k::sf_cfg_init_off(&mut b);
                self.send(Own::Init, k::C_SF_CFG, &b[..n])
            }
            1 => {
                let n = c::tx_ant(&mut b, self.tx_ant);
                self.send(Own::Init, k::C_TX_ANT, &b[..n])
            }
            2 => {
                // 보정 돌려주기: 받은 칸을 그대로 (CFG·NCH 가 없으면 리눅스처럼 길이 0 으로)
                let Some(i) = self.pdb_next() else {
                    let papd = self.pdb_ent[..self.pdb_n].iter().any(|e| e.0 == 4);
                    let txp = self.pdb_ent[..self.pdb_n].iter().any(|e| e.0 == 5);
                    dnote!(self.bus, "IWL7.phydb res={} sent={} papd={} txp={}", if papd && txp { "ok" } else { "partial" }, self.pdb_sent, u8::from(papd), u8::from(txp));
                    self.sub = 3;
                    return;
                };
                let (ty, chg, off, len) = self.pdb_ent[i];
                let rank = match ty {
                    1 => 0,
                    2 => 1,
                    4 => 2,
                    _ => 3,
                };
                let mut cb = [0u8; CMD_SLOT];
                let (o, l) = (off as usize, usize::from(len));
                let n = k::phy_db(&mut cb, ty, &self.pdb[o..o + l]);
                let ok = self.send(Own::Init, k::C_PHY_DB, &cb[..n]);
                if ok {
                    self.pdb_last = (rank << 16) | i32::from(chg);
                    self.pdb_sent += 1;
                }
                if !ok {
                    self.after_ms(1);
                }
                return;
            }
            3 => {
                let (fl, ev) = self.img.calib[0];
                let n = k::phy_cfg(&mut b, self.img.phy_sku, fl, ev);
                self.send(Own::Init, k::C_PHY_CFG, &b[..n])
            }
            4 => {
                let n = c::bt_config(&mut b, self.img.has_capa(fw::CAPA_BT_MPLUT));
                self.send(Own::Init, k::C_BT_CONFIG, &b[..n])
            }
            5 => {
                if !self.img.has_capa(fw::CAPA_DQA_SUPPORT) {
                    dnote!(self.bus, "IWL7.dqa res=missing — 이 드라이버는 DQA 펌웨어만 안다");
                    self.fail(FAIL_FWFILE, "no_dqa");
                    return;
                }
                let n = k::zeros(&mut b, 4);
                self.send(Own::Init, k::C_DQA_ENABLE, &b[..n])
            }
            6 => {
                // 보조 STA 큐 1 (`iwl_mvm_add_aux_sta`): 호스트는 쓰기 자리만, 스케줄러는 펌웨어가
                self.txq_wrptr(k::Q_AUX, 0);
                let n = k::scd_txq_cfg(&mut b, k::STA_AUX, k::TID_NON_QOS, k::Q_AUX, true, k::FIFO_MCAST);
                self.send(Own::Init, k::C_SCD_QUEUE_CFG, &b[..n])
            }
            7 => {
                let s = k::Sta { sta_id: k::STA_AUX, mac_id: k::MAC_INDEX_AUX, queues: 1 << k::Q_AUX, ..k::Sta::default() };
                let n = k::add_sta(&mut b, &s);
                self.send(Own::Init, k::C_ADD_STA, &b[..n])
            }
            8 => {
                let st = get32(&self.rsp, 0);
                if self.rsp_len < 4 || st & 0xFF != k::ADD_STA_SUCCESS {
                    dnote!(self.bus, "IWL7.aux_sta res=fail status={:#x} len={}", st, self.rsp_len);
                }
                // 74 CT_KILL_BY_FW + 75 TEMP_THS_REPORT: 온도 보호를 펌웨어에 맡긴다
                if !(self.img.has_capa(74) && self.img.has_capa(75)) {
                    self.sub += 1;
                    return;
                }
                let n = k::zeros(&mut b, 20);
                self.send(Own::Init, k::C_TEMP_THS, &b[..n])
            }
            9 => {
                let n = k::zeros(&mut b, 4);
                self.send(Own::Init, k::C_POWER_TABLE, &b[..n])
            }
            10 => {
                if !self.img.has_capa(fw::CAPA_LAR_SUPPORT) {
                    self.ch2 = 0x07FF;
                    self.sub += 1;
                    return;
                }
                // API 9 (WIFI_MCC_UPDATE) 또는 능력 29 → 원천 0x10 GET_CURRENT
                let src = if self.img.has_api(9) || self.img.has_capa(29) { c::MCC_SOURCE_GET_CURRENT } else { c::MCC_SOURCE_OLD_FW };
                let n = c::mcc_update(&mut b, *b"ZZ", src);
                self.rsp_len = 0;
                self.send(Own::Init, k::C_MCC_UPDATE, &b[..n])
            }
            11 => {
                if self.rsp_len > 0 {
                    match k::parse_mcc(&self.rsp[..self.rsp_len]) {
                        Some((cc, m2, m5)) => {
                            self.ch2 = m2;
                            self.ch5 = if self.nvm_sku & k::NVM_SKU_5GHZ != 0 || self.nvm_sku == 0 { m5 } else { 0 };
                            dnote!(self.bus, "IWL7.mcc cc={}{} status={} ch2={:#x} ch5={} mask={:#x} len={}", char::from(cc[0]), char::from(cc[1]), get32(&self.rsp, 0), m2, self.ch5.count_ones(), self.ch5, self.rsp_len);
                        }
                        None => dnote!(self.bus, "IWL7.mcc res=fail len={}", self.rsp_len),
                    }
                }
                if self.ch2 == 0 {
                    self.ch2 = 0x07FF;
                }
                let m = k::Mac { action: k::ACT_ADD, mac: self.mac, ..k::Mac::default() };
                let n = k::mac_ctx(&mut b, &m);
                self.send(Own::Init, k::C_MAC_CONTEXT, &b[..n])
            }
            // 리눅스 `iwl_mvm_mac_add_interface`: MAC 추가 → MAC 전원 → 비콘 거르기 끔
            12 => {
                let n = k::mac_power(&mut b);
                self.send(Own::Init, k::C_MAC_PM_POWER, &b[..n])
            }
            13 => {
                let n = k::beacon_filter_off(&mut b, self.img.has_api(47));
                self.send(Own::Init, k::C_BEACON_FILTER, &b[..n])
            }
            _ => {
                dnote!(self.bus, "IWL7.ready res=ok chip={} fw={} hw_rev={:#x}", self.chip.name, self.img.ver, self.hw_rev);
                // DMA 메모리 읽기 속도 (2번 PC 수신 6~9 ms 원인 찾기): 4 KiB 를 16 번 — 진단판만
                #[cfg(any(feature = "diag", test))]
                {
                    let mut tmp = [0u8; RB_SIZE];
                    let b0 = self.bus.ms();
                    for i in 0..16 {
                        self.bus.dma_read(D_RXB + i * RB_SIZE, &mut tmp);
                    }
                    let b1 = self.bus.ms();
                    for _ in 0..64 {
                        let _ = self.bus.r32(c::CSR_INT);
                    }
                    let b2 = self.bus.ms();
                    dnote!(self.bus, "IWL7.bench dma_64k_ms={} csr_read_x64_ms={}", b1.wrapping_sub(b0), b2.wrapping_sub(b1));
                }
                // 펌웨어 명령 판 표와 우리 모양 대조 (표는 옛 명령을 묶음 0 으로 적는다)
                for &(name, cmd, want) in VER_EXPECT {
                    let got = self.img.cmd_ver_raw(self.file, 0, cmd, 0);
                    if got != 0 && got != want {
                        dnote!(self.bus, "IWL7.ver differs cmd={} id={:#x} fw={} ours={}", name, cmd, got, want);
                    }
                }
                self.stage = Stage::Done;
                self.state = DevState::Ready;
                return;
            }
        };
        if ok {
            self.sub += 1;
        } else {
            self.after_ms(1);
        }
    }

    /// 큐 쓰기 자리 (`iwl_trans_pcie_txq_enable` cfg 없음: `HBUS_TARG_WRPTR = ssn | q << 8`)
    fn txq_wrptr(&mut self, q: u16, ssn: u16) {
        if self.grab() {
            self.bus.w32(c::HBUS_TARG_WRPTR, u32::from(ssn & 0xFF) | u32::from(q) << 8);
            self.release();
        }
    }

    // ------------------------------------------------------------ 수신
    fn rx_poll(&mut self, now: u32) {
        let ta = self.bus.ms();
        let mut st = [0u8; 2];
        self.bus.dma_read(D_STTS, &mut st);
        let tb = self.bus.ms();
        let closed = usize::from(u16::from_le_bytes(st) & 0xFFF) % RXN;
        self.rx_last = (0, 0, [0; 4]);
        let (mut n, mut bytes) = (0, 0);
        while self.rx_read != closed && n < RX_BUDGET && bytes < RX_BYTE_BUDGET {
            bytes += self.rx_rb(now, D_RXB + self.rx_read * RB_SIZE);
            self.rx_read = (self.rx_read + 1) % RXN;
            n += 1;
        }
        self.rx_last.0 = n as u16;
        self.rx_last.1 = bytes.min(0xFFFF) as u16;
        let tc = self.bus.ms();
        if n > 0 {
            // 칸 i = 버퍼 i 고정: 읽은 칸까지 돌려준다 (8 의 배수)
            let w = ((self.rx_read + RXN - 1) % RXN) as u32 & !7;
            if w != self.rx_wptr {
                self.bus.fence();
                self.bus.w32(k::FH_RX_WPTR, w);
                self.rx_wptr = w;
            }
        }
        let td = self.bus.ms();
        self.rx_t = [tb.wrapping_sub(ta), tc.wrapping_sub(tb), td.wrapping_sub(tc)];
    }

    /// 수신 버퍼 하나 안의 패킷들 (`iwl_pcie_rx_handle_rb`, 64 바이트 맞춤)
    /// 버퍼 전체(4 KiB)가 아니라 패킷마다 길이만큼만 읽는다 (DMA 메모리 읽기가 느리다). 읽은 바이트 수를 돌려준다.
    fn rx_rb(&mut self, now: u32, base: usize) -> usize {
        let mut off = 0usize;
        let mut read = 0;
        while off + 12 < RB_SIZE {
            let mut h = [0u8; 4];
            self.bus.dma_read(base + off, &mut h);
            read += 4;
            let lnf = u32::from_le_bytes(h);
            if lnf == c::FRAME_INVALID {
                break;
            }
            let len = (lnf & 0x3FFF) as usize;
            if len < 4 || off + 4 + len > RB_SIZE {
                break;
            }
            self.rb[off..off + 4].copy_from_slice(&h);
            self.bus.dma_read(base + off + 4, &mut self.rb[off + 4..off + 4 + len]);
            read += len;
            self.rx_packet(now, off + 4, len);
            off += (len + 4).div_ceil(c::FRAME_ALIGN) * c::FRAME_ALIGN;
        }
        read
    }

    fn rx_packet(&mut self, now: u32, p: usize, len: usize) {
        let cmd = self.rb[p];
        let grp = self.rb[p + 1];
        if let Some(s) = self.rx_last.2.iter_mut().find(|s| **s == 0) {
            *s = u16::from(grp) << 8 | u16::from(cmd);
        }
        let seq = get16(&self.rb, p + 2);
        let pl = p + 4;
        let plen = len - 4;
        if grp == 0 && cmd == k::N_TX {
            self.tx_resp(seq, pl, plen);
            return;
        }
        if seq & c::SEQ_RX_FRAME == 0 {
            if (seq >> 8) & 0x1F == 0
                && let Some(pd) = self.pend.as_mut()
                && pd.seq == seq & 0xFF
                && !pd.done
            {
                pd.done = true;
                let n = plen.min(self.rsp.len());
                self.rsp[..n].copy_from_slice(&self.rb[pl..pl + n]);
                self.rsp_len = n;
                self.cmd_rp = self.cmd_wp;
                // 명령 큐가 비었다 → MAC 깨움 풀기
                if self.hold {
                    self.hold = false;
                    self.release();
                }
            }
            return;
        }
        self.rx_notifs += 1;
        if grp != 0 {
            return;
        }
        match cmd {
            k::N_ALIVE => match k::parse_alive(&self.rb[pl..pl + plen]) {
                Some(a) => {
                    self.alive = a;
                    self.got_alive = true;
                }
                None => {
                    dnote!(self.bus, "IWL7.alive res=fail why=short len={}", plen);
                }
            },
            k::N_INIT_COMPLETE => self.init_done = true,
            k::N_CALIB_RES => self.pdb_store(pl, plen),
            k::N_RX_PHY => {
                if let Some((ch, rssi, gp2)) = k::parse_rx_phy(&self.rb[pl..pl + plen]) {
                    self.last_chan = ch;
                    self.last_rssi = rssi;
                    self.last_gp2 = gp2;
                }
            }
            k::N_RX_MPDU => self.rx_mpdu(now, pl, plen),
            k::N_SCAN_COMPLETE => {
                let st = self.rb.get(pl + 2).copied().unwrap_or(0);
                dnote!(self.bus, "IWL7.scan_done status={} aps={}", st, self.aps.len());
                let _ = st;
                self.scan_done = true;
            }
            k::N_TIME_EVENT => {
                if let Some((uid, act, st)) = k::parse_te_notif(&self.rb[pl..pl + plen]) {
                    dnote!(self.bus, "IWL7.te notif uid={} ours={} action={} status={}", uid, self.te_uid, act, st);
                }
                if let Some((uid, act, st)) = k::parse_te_notif(&self.rb[pl..pl + plen])
                    && uid == self.te_uid
                {
                    if act & 1 != 0 && st != 0 {
                        self.prot_started = true;
                    }
                    if act & 2 != 0 || st == 0 {
                        self.te_live = false;
                        self.prot_started |= st == 0;
                    }
                }
            }
            k::N_REPLY_ERROR => {
                dnote!(self.bus, "IWL7.reply_error type={:#x} cmd={:#x} seq={:#x} info={:#x}", get32(&self.rb, pl), self.rb[pl + 4], get16(&self.rb, pl + 6), get32(&self.rb, pl + 8));
            }
            _ => {}
        }
    }

    /// CALIB_RES_NOTIF_PHY_DB (`iwl_phy_db_set_section`): 종류 1·2 는 하나, 4·5 는 chg 번호마다
    fn pdb_store(&mut self, pl: usize, plen: usize) {
        if plen < 4 {
            return;
        }
        let ty = get16(&self.rb, pl);
        let len = usize::from(get16(&self.rb, pl + 2));
        if plen < 4 + len || !matches!(ty, 1 | 2 | 4 | 5) {
            dnote!(self.bus, "IWL7.phydb skip type={} len={} plen={}", ty, len, plen);
            return;
        }
        let chg = if ty >= 4 && len >= 2 { get16(&self.rb, pl + 4) } else { 0 };
        if 8 + len > CMD_SLOT {
            dnote!(self.bus, "IWL7.phydb res=fail why=too_big type={} len={}", ty, len);
            self.fail(FAIL_PHYDB, "phydb_big");
            return;
        }
        // 같은 칸이 다시 오면 새로 (자리는 새로 잡는다)
        let idx = self.pdb_ent[..self.pdb_n].iter().position(|e| e.0 == ty && e.1 == chg);
        if self.pdb_used + len > PDB_BYTES || (idx.is_none() && self.pdb_n >= PDB_N) {
            dnote!(self.bus, "IWL7.phydb res=fail why=full type={} chg={} used={} n={}", ty, chg, self.pdb_used, self.pdb_n);
            self.fail(FAIL_PHYDB, "phydb_full");
            return;
        }
        let off = self.pdb_used;
        self.pdb[off..off + len].copy_from_slice(&self.rb[pl + 4..pl + 4 + len]);
        self.pdb_used += len;
        let e = (ty, chg, off as u32, len as u16);
        match idx {
            Some(i) => self.pdb_ent[i] = e,
            None => {
                self.pdb_ent[self.pdb_n] = e;
                self.pdb_n += 1;
            }
        }
    }

    fn tx_resp(&mut self, seq: u16, pl: usize, plen: usize) {
        let Some((st, ssn)) = k::parse_tx_resp(&self.rb[pl..pl + plen]) else { return };
        self.tx_done += 1;
        let q = (seq >> 8) & 0x1F;
        let s = st & 0xFF;
        if s != k::TX_STATUS_SUCCESS && s != k::TX_STATUS_DIRECT_DONE {
            dnote!(self.bus, "IWL7.tx res=fail status={:#x} q={} retries={}", st, q, self.rb[pl + 3]);
        }
        if q == k::Q_MGMT && self.tx_live {
            let target = ssn & 0xFF;
            let mut n = 0;
            while self.tx_rp != target && self.tx_rp != self.tx_wp && n < RING {
                self.tx_rp = (self.tx_rp + 1) % RING;
                n += 1;
            }
        }
    }

    fn rx_mpdu(&mut self, now: u32, pl: usize, plen: usize) {
        let Some((n, status)) = k::parse_rx_mpdu(&self.rb[pl..pl + plen]) else {
            self.rx_bad += 1;
            return;
        };
        if status & (k::RX_CRC_OK | k::RX_OVERRUN_OK) != (k::RX_CRC_OK | k::RX_OVERRUN_OK) || n < 10 || n > self.fr.len() {
            self.rx_bad += 1;
            return;
        }
        let s = pl + 4;
        self.fr[..n].copy_from_slice(&self.rb[s..s + n]);
        self.fr_len = n;
        self.rx_frames += 1;
        let (ch, rssi) = (self.last_chan, self.last_rssi);
        self.rx_frame(now, ch, rssi);
    }

    fn rx_frame(&mut self, now: u32, chan: u8, rssi: i32) {
        let flen = self.fr_len;
        let f0 = self.fr[0];
        let ty = (f0 >> 2) & 3;
        let st = (f0 >> 4) & 15;
        if ty == 0 && (st == 8 || st == 5) && flen >= 36 {
            let f = &self.fr[..flen];
            if st == 8 && f[16..22] == self.tgt.bssid {
                if self.linked {
                    self.last_bcn = now;
                    self.saw_bcn = true;
                }
                // DTIM 시각용 (`iwl_mvm_mac_ctxt_cmd_fill_sta`: 비콘의 TSF·장치 시각·TIM)
                let mut tsf = [0u8; 8];
                tsf.copy_from_slice(&f[24..32]);
                let (dc, dp) = tim(f).unwrap_or((0, 1));
                self.bcn = Bcn { t: now, tsf: u64::from_le_bytes(tsf), gp2: self.last_gp2, bi: u32::from(get16(f, 32)).max(1), dtim_count: dc, dtim_period: dp.max(1) };
            }
            let freq = dot11::chan_freq(u32::from(chan));
            if let Some(mut ap) = dot11::parse_beacon(f, freq, rssi) {
                if ap.chan == 0 {
                    ap.chan = u32::from(chan);
                }
                if self.chan_ok(ap.chan) {
                    self.aps.add(&ap);
                }
            }
            return;
        }
        if !self.listen || (ty == 0 && st == 4) || flen < 24 {
            return;
        }
        let a1 = &self.fr[4..10];
        let ok_dest = if a1[0] & 1 != 0 { self.bcq } else { a1 == self.mac };
        if !ok_dest {
            return;
        }
        if ty == 0 {
            if flen < 26 || self.fr[10..16] != self.tgt.bssid {
                return;
            }
            let d = &self.fr[..flen];
            match f0 {
                0xB0 if flen >= 30 => self.auth_status = Some(u16::from(d[28]) | u16::from(d[29]) << 8),
                0x10 if flen >= 30 => self.assoc_status = Some((u16::from(d[26]) | u16::from(d[27]) << 8, (u16::from(d[28]) | u16::from(d[29]) << 8) & 0x3FFF)),
                0xC0 | 0xA0 => {
                    self.deauthed = true;
                    if self.linked {
                        dnote!(self.bus, "IWL7.link res=down why=deauth");
                        self.lost = true;
                    }
                }
                _ => {}
            }
        } else if ty == 2 {
            self.rx_data(flen);
        }
    }

    /// 받은 데이터 → (소프트웨어 복호) → 이더넷 (22000 드라이버와 같은 규칙)
    fn rx_data(&mut self, flen: usize) {
        let f = &self.fr[..flen];
        let hl = 24 + if f[0] & 0x80 != 0 { 2 } else { 0 };
        if flen < hl + 8 || f[1] & 3 != 2 || (f[0] >> 4) & 4 != 0 || f[10..16] != self.tgt.bssid {
            return;
        }
        let body = &f[hl..];
        let protected = f[1] & 0x40 != 0;
        let mc = f[4] & 1 != 0;
        let plen = if protected {
            if mc {
                if self.grp_tkip {
                    match wpa::tkip_decrypt(&self.gtk_raw, &f[..hl], body, &mut self.plain) {
                        Ok(n) => n,
                        Err(_) => return,
                    }
                } else {
                    let Some(k) = self.gtk.as_ref() else { return };
                    match wpa::ccmp_decrypt(k, &f[..hl], body, &mut self.plain) {
                        Some((n, _)) => n,
                        None => return,
                    }
                }
            } else {
                let Some(k) = self.tk.as_ref() else { return };
                match wpa::ccmp_decrypt(k, &f[..hl], body, &mut self.plain) {
                    Some((n, _)) => n,
                    None => return,
                }
            }
        } else {
            if body.len() > self.plain.len() {
                return;
            }
            self.plain[..body.len()].copy_from_slice(body);
            body.len()
        };
        let pl = &self.plain[..plen];
        if plen < 8 || pl[0] != 0xAA || pl[1] != 0xAA || pl[2] != 3 {
            return;
        }
        let et = [pl[6], pl[7]];
        let eapol = et == [0x88, 0x8E];
        if !(et == [0x08, 0x00] || et == [0x08, 0x06] || eapol) {
            return;
        }
        if !protected && self.tk.is_some() && !eapol {
            return;
        }
        if f[16..22] == self.mac {
            return;
        }
        let n = plen - 8 + 14;
        let next = (self.rxq_head + 1) % RXQ;
        if next == self.rxq_tail || n > RXQ_BYTES {
            return;
        }
        let slot = &mut self.rxq[self.rxq_head];
        slot[0..6].copy_from_slice(&f[4..10]);
        slot[6..12].copy_from_slice(&f[16..22]);
        slot[12..14].copy_from_slice(&et);
        slot[14..n].copy_from_slice(&pl[8..]);
        self.rxq_len[self.rxq_head] = n as u16;
        self.rxq_head = next;
    }

    // ------------------------------------------------------------ 송신 (큐 5, TID 8)
    fn tx_stale(&mut self, now: u32) {
        if self.tx_live && self.tx_rp != self.tx_wp && now.wrapping_sub(self.tx_t) > TX_STALE_MS {
            self.tx_rp = self.tx_wp;
        }
    }

    /// 802.11 프레임 하나 (`iwl_trans_pcie_tx`): TB0 = 앞 20, TB1 = 나머지 명령 + 802.11 머리(64), TB2 = 몸 · 바이트 수 칸 (4 바이트 단위 | STA)
    fn tx_frame(&mut self, fr: &[u8], mgmt: bool, rate: u32, pm: u16) -> bool {
        let used = (self.tx_wp + RING - self.tx_rp) % RING;
        if !self.tx_live || fr.len() < 24 || k::TX_HDR + fr.len() > TX_SLOT || used + 1 >= TX_BUFS {
            return false;
        }
        let wp = self.tx_wp;
        let slot = D_TX_BUF + usize::from(wp % TX_BUFS) * TX_SLOT;
        let a = self.pa(slot);
        let mut h = [0u8; k::TX_HDR];
        let ucast = fr[4] & 1 == 0;
        let flags = k::TX_FLG_SEQ_CTL | if ucast { k::TX_FLG_ACK } else { 0 };
        k::tx_cmd(&mut h, k::Q_MGMT << 8 | wp, fr.len() as u16, flags, rate, k::TID_NON_QOS, mgmt, pm, a + 12);
        self.bus.dma_write(slot, &h);
        self.bus.dma_write(slot + k::TX_HDR, fr);
        let hl = 24usize;
        let body = fr.len() - hl;
        let tb1 = (k::TX_HDR + hl - k::FIRST_TB) as u16;
        let all = [(a, k::FIRST_TB as u16), (a + k::FIRST_TB as u32, tb1), (a + (k::TX_HDR + hl) as u32, body as u16)];
        let tbs = if body > 0 { &all[..] } else { &all[..2] };
        let mut t = [0u8; k::TFD_SIZE];
        k::tfd(&mut t, tbs);
        self.bus.dma_write(D_TXQ + usize::from(wp) * k::TFD_SIZE, &t);
        let bce = k::bc_entry(fr.len(), k::STA_AP).to_le_bytes();
        let qb = D_BC + usize::from(k::Q_MGMT) * k::BC_PER_Q * 2;
        self.bus.dma_write(qb + usize::from(wp) * 2, &bce);
        if wp < 64 {
            self.bus.dma_write(qb + (256 + usize::from(wp)) * 2, &bce);
        }
        self.bus.fence();
        self.tx_wp = (wp + 1) % RING;
        self.tx_t = self.bus.ms();
        self.bus.w32(c::HBUS_TARG_WRPTR, u32::from(self.tx_wp) | u32::from(k::Q_MGMT) << 8);
        true
    }

    /// 관리 프레임: 2.4 GHz CCK 1M, 5 GHz OFDM 6M · 결합 요청은 PM 3, 나머지 2
    fn tx_mgmt(&mut self, fr: &[u8]) -> bool {
        let pm = if fr[0] == 0x00 || fr[0] == 0x20 { 3 } else { 2 };
        self.tx_frame(fr, true, k::mgmt_rate(self.tgt.chan), pm)
    }

    /// 데이터 (이더넷 → 802.11, 짝 키가 있으면 CCMP). EAPOL 은 관리 속도·PM 2, 나머지는 OFDM 6M.
    fn tx_data(&mut self, eth: &[u8]) -> bool {
        let mut fr = [0u8; 1800];
        let n = dot11::eth_to_data(eth, &self.tgt.bssid, &mut fr);
        if n == 0 {
            return false;
        }
        let eapol = eth[12] == 0x88 && eth[13] == 0x8E;
        let mut out = [0u8; 1800];
        let total;
        if let Some(key) = self.tk.as_ref() {
            fr[1] |= 0x40;
            let mut pn = self.txpn;
            for b in pn.iter_mut() {
                *b = b.wrapping_add(1);
                if *b != 0 {
                    break;
                }
            }
            if 24 + 16 + (n - 24) > out.len() {
                return false;
            }
            out[..24].copy_from_slice(&fr[..24]);
            let k2 = wpa::ccmp_encrypt(key, &fr[..24], &pn, 0, &fr[24..n], &mut out[24..]);
            self.txpn = pn;
            total = 24 + k2;
        } else {
            out[..n].copy_from_slice(&fr[..n]);
            total = n;
        }
        if eapol { self.tx_frame(&out[..total], false, k::mgmt_rate(self.tgt.chan), 2) } else { self.tx_frame(&out[..total], false, k::RATE_OFDM6, 0) }
    }

    /// 쓸 수 있는 채널 (MCC 가 허락한 것)
    fn chan_ok(&self, ch: u32) -> bool {
        if (1..=14).contains(&ch) {
            return self.ch2 >> (ch - 1) & 1 != 0;
        }
        k::CH5.iter().position(|&x| u32::from(x) == ch).is_some_and(|i| self.ch5 >> i & 1 != 0)
    }

    // ------------------------------------------------------------ 스캔 (LMAC)
    fn scan_poll(&mut self, now: u32) {
        if !self.scan_active {
            return;
        }
        match self.gate(Own::Scan, now) {
            Gate::Go => {}
            Gate::Wait => return,
            Gate::Timeout(id) => {
                dnote!(self.bus, "IWL7.cmd res=fail id={:#06x} why=timeout", id);
                let _ = id;
                self.scan_active = false;
                return;
            }
        }
        if !self.scan_sent {
            let nsc = match self.img.n_scan_channels as usize {
                1..=64 => self.img.n_scan_channels as usize,
                _ => 40,
            };
            let mut chans = [0u8; 14 + k::CH5.len()];
            let mut nc = 0;
            for ch in 1..=14u8 {
                if self.ch2 >> (ch - 1) & 1 != 0 {
                    chans[nc] = ch;
                    nc += 1;
                }
            }
            for (i, &ch) in k::CH5.iter().enumerate() {
                if self.ch5 >> i & 1 != 0 {
                    chans[nc] = ch;
                    nc += 1;
                }
            }
            let nc = nc.min(nsc);
            let mut b = [0u8; 2048];
            if k::scan_size(nsc) > b.len() {
                self.scan_active = false;
                return;
            }
            let mac = self.mac;
            let n = k::scan_req(&mut b, &chans[..nc], nsc, &mac, self.rx_ant);
            self.scan_done = false;
            if self.send(Own::Scan, k::C_SCAN_REQ, &b[..n]) {
                self.scan_sent = true;
                self.scan_deadline = now.wrapping_add(SCAN_PASS_MS);
                dnote!(self.bus, "IWL7.scan res=start pass={} chans={} size={}", self.scan_pass, nc, n);
            }
            return;
        }
        let timeout = (now.wrapping_sub(self.scan_deadline) as i32) >= 0;
        if self.scan_done || timeout {
            if timeout && !self.scan_done {
                let _ = self.send(Own::Scan, k::C_SCAN_ABORT, &[]);
                dnote!(self.bus, "IWL7.scan res=timeout pass={}", self.scan_pass);
            }
            self.scan_pass += 1;
            self.scan_sent = false;
            if self.scan_pass >= SCAN_PASSES {
                self.scan_active = false;
            }
        }
    }

    // ------------------------------------------------------------ 접속
    fn cx_fail(&mut self, code: i32, stage: &str) {
        dnote!(self.bus, "IWL7.conn res=fail stage={} code={}", stage, code);
        let _ = stage;
        self.want_cx = false;
        self.cx = Cx::Failed(code);
    }

    fn cx_poll(&mut self, now: u32) {
        if matches!(self.cx, Cx::Idle | Cx::Done | Cx::Failed(_)) {
            return;
        }
        let waiting_frame = matches!(self.cx, Cx::Prot(_) | Cx::Auth(..) | Cx::Assoc(..));
        if !waiting_frame {
            match self.gate(Own::Cx, now) {
                Gate::Go => {}
                Gate::Wait => return,
                Gate::Timeout(id) => {
                    dnote!(self.bus, "IWL7.cmd res=fail id={:#06x} why=timeout", id);
                    let _ = id;
                    self.cx_fail(3, "cmd");
                    return;
                }
            }
        } else if self.pend.is_some_and(|p| p.who == Own::Cx) {
            let _ = self.gate(Own::Cx, now);
        }
        match self.cx {
            Cx::Tear(s) => self.cx_tear(s),
            Cx::Setup(s) => self.cx_setup(s, now),
            Cx::Prot(t0) => {
                if self.prot_started {
                    dnote!(self.bus, "IWL7.prot res=ok ch={}", self.tgt.chan);
                    self.cx = Cx::Auth(0, 0);
                } else if now.wrapping_sub(t0) > PROT_WAIT_MS {
                    // 리눅스는 시작 알림을 기다리지 않고 인증을 보낸다
                    dnote!(self.bus, "IWL7.prot res=timeout ch={}", self.tgt.chan);
                    self.cx = Cx::Auth(0, 0);
                }
            }
            Cx::Auth(tr, t0) => {
                if t0 == 0 {
                    let mut fr = [0u8; 40];
                    let n = dot11::build_auth(&mut fr, &self.tgt.bssid, &self.mac);
                    self.auth_status = None;
                    self.deauthed = false;
                    let _ = self.tx_mgmt(&fr[..n]);
                    self.cx = Cx::Auth(tr, now.max(1));
                    return;
                }
                if let Some(s) = self.auth_status {
                    dnote!(self.bus, "IWL7.auth try={} status={:04x}", tr, s);
                    if s == 0 {
                        self.cx = Cx::Assoc(0, 0);
                        return;
                    }
                    self.auth_status = None;
                    self.cx = Cx::Auth(tr + 1, 0);
                } else if self.deauthed || now.wrapping_sub(t0) > 600 {
                    self.cx = Cx::Auth(tr + 1, 0);
                } else {
                    return;
                }
                if let Cx::Auth(t, _) = self.cx
                    && t >= 4
                {
                    self.cx_fail(1, "auth");
                }
            }
            Cx::Assoc(tr, t0) => {
                if t0 == 0 {
                    let mut fr = [0u8; 160];
                    let ssid = self.tgt_ssid;
                    let rsn = self.tgt.rsn;
                    let n = dot11::build_assoc(&mut fr, &self.tgt.bssid, &self.mac, &ssid[..self.tgt_ssid_len], self.tgt.cap, false, &rsn[..usize::from(self.tgt.rsn_len)]);
                    self.assoc_status = None;
                    self.deauthed = false;
                    let _ = self.tx_mgmt(&fr[..n]);
                    self.cx = Cx::Assoc(tr, now.max(1));
                    return;
                }
                if let Some((s, aid)) = self.assoc_status {
                    dnote!(self.bus, "IWL7.assoc try={} status={:04x} aid={:04x}", tr, s, aid);
                    if s == 0 {
                        self.aid = aid;
                        self.bss_t0 = now;
                        self.cx = Cx::Bss(0);
                        return;
                    }
                    self.assoc_status = None;
                    self.cx = Cx::Assoc(tr + 1, 0);
                } else if self.deauthed || now.wrapping_sub(t0) > 800 {
                    self.cx = Cx::Assoc(tr + 1, 0);
                } else {
                    return;
                }
                if let Cx::Assoc(t, _) = self.cx
                    && t >= 4
                {
                    self.cx_fail(2, "assoc");
                }
            }
            Cx::Bss(s) => self.cx_bss(s, now),
            Cx::Idle | Cx::Done | Cx::Failed(_) => {}
        }
    }

    fn ap_sta(&self, modify: bool, mask: u8, aid: u16) -> k::Sta {
        let queues = if self.tx_live { 1 << k::Q_MGMT } else { 0 };
        k::Sta { modify, sta_id: k::STA_AP, mac_id: 0, addr: self.tgt.bssid, modify_mask: mask, flags: 0, flags_msk: k::STA_FLG_LEGACY_MSK, aid, queues }
    }

    fn mac_cmd(&self, action: u32, bssid: [u8; 6], assoc: bool) -> k::Mac {
        let b = self.bcn;
        let offs = u64::from(b.dtim_count) * u64::from(b.bi) * 1024;
        k::Mac {
            action,
            mac: self.mac,
            bssid,
            five: self.tgt.chan > 14,
            cap: self.tgt.cap,
            assoc,
            aid: if assoc || bssid != [0; 6] { self.aid } else { 0 },
            bi: b.bi.max(100),
            dtim_period: b.dtim_period,
            dtim_tsf: b.tsf.wrapping_add(offs),
            dtim_time: b.gp2.wrapping_add(offs as u32),
        }
    }

    fn sta_ok(&mut self, what: &str) -> bool {
        let st = get32(&self.rsp, 0);
        if self.rsp_len < 4 || st & 0xFF != k::ADD_STA_SUCCESS {
            dnote!(self.bus, "IWL7.sta res=fail step={} status={:#x}", what, st);
            let _ = what;
            self.cx_fail(4, "add_sta");
            return false;
        }
        true
    }

    /// 접속 준비 (리눅스 `assign_vif_chanctx` → `bss_info(BSSID)` → `sta_state(NONE)` → 큐 → `mgd_prepare_tx`)
    fn cx_setup(&mut self, s: u8, now: u32) {
        let mut b = [0u8; 160];
        let ok = match s {
            0 => {
                let n = k::phy_ctx(&mut b, k::ACT_ADD, self.tgt.chan as u8, self.tx_ant, self.rx_ant);
                self.have |= HAVE_PHY;
                self.send(Own::Cx, k::C_PHY_CONTEXT, &b[..n])
            }
            1 => {
                let n = k::binding(&mut b, k::ACT_ADD);
                self.have |= HAVE_BIND;
                self.send(Own::Cx, k::C_BINDING, &b[..n])
            }
            // `assign_vif_chanctx`: BINDING 뒤 MAC 전원 ("전원을 시간 몫보다 먼저 — 아니면 펌웨어가 투덜댐")
            2 => {
                let n = k::mac_power(&mut b);
                self.send(Own::Cx, k::C_MAC_PM_POWER, &b[..n])
            }
            3 => {
                self.bcn = Bcn::default();
                let m = self.mac_cmd(k::ACT_MODIFY, self.tgt.bssid, false);
                let n = k::mac_ctx(&mut b, &m);
                self.have |= HAVE_MACB;
                self.send(Own::Cx, k::C_MAC_CONTEXT, &b[..n])
            }
            4 => {
                let st = self.ap_sta(false, 0, 0);
                let n = k::add_sta(&mut b, &st);
                self.have |= HAVE_STA;
                self.send(Own::Cx, k::C_ADD_STA, &b[..n])
            }
            5 => {
                if !self.sta_ok("add") {
                    return;
                }
                // 관리·QoS 없는 데이터 큐 5 (TID 8, FIFO VO): 쓰기 자리 0 → SCD_QUEUE_CFG
                self.bus.dma_write(D_TXQ, &[0u8; RING as usize * k::TFD_SIZE]);
                self.tx_wp = 0;
                self.tx_rp = 0;
                self.txq_wrptr(k::Q_MGMT, 0);
                let n = k::scd_txq_cfg(&mut b, k::STA_AP, k::TID_NON_QOS, k::Q_MGMT, true, k::FIFO_VO);
                self.have |= HAVE_Q;
                self.send(Own::Cx, k::C_SCD_QUEUE_CFG, &b[..n])
            }
            6 => {
                self.tx_live = true;
                let st = self.ap_sta(true, k::STA_MODIFY_QUEUES, 0);
                let n = k::add_sta(&mut b, &st);
                self.send(Own::Cx, k::C_ADD_STA, &b[..n])
            }
            7 => {
                if !self.sta_ok("queues") {
                    return;
                }
                self.prot_started = false;
                self.rsp_len = 0;
                let n = k::time_event(&mut b, true, 0);
                self.send(Own::Cx, k::C_TIME_EVENT, &b[..n])
            }
            _ => {
                match k::parse_te_rsp(&self.rsp[..self.rsp_len]) {
                    Some((st, uid)) => {
                        self.te_uid = uid;
                        self.te_live = st == 0;
                        dnote!(self.bus, "IWL7.te add status={} uid={}", st, uid);
                    }
                    None => dnote!(self.bus, "IWL7.te add res=fail len={}", self.rsp_len),
                }
                self.cx = Cx::Prot(now);
                return;
            }
        };
        if ok {
            self.cx = Cx::Setup(s + 1);
        }
    }

    /// 결합 뒤 (`sta_state(ASSOC)` → `bss_info_changed(ASSOC)`): STA(aid) → 비콘 하나 기다려 MAC(결합·DTIM) → 시간 몫 → 시간 사건 지우기
    fn cx_bss(&mut self, s: u8, now: u32) {
        let mut b = [0u8; 160];
        let ok = match s {
            0 => {
                let st = self.ap_sta(true, 0, self.aid);
                let n = k::add_sta(&mut b, &st);
                self.send(Own::Cx, k::C_ADD_STA, &b[..n])
            }
            1 => {
                let fresh = (self.bcn.t.wrapping_sub(self.bss_t0) as i32) >= 0 && self.bcn.bi > 0 && self.bcn.t != 0;
                if !fresh && now.wrapping_sub(self.bss_t0) < BCN_WAIT_MS {
                    return;
                }
                let have = self.bcn.t != 0;
                dnote!(self.bus, "IWL7.bss aid={} beacon={} fresh={} bi={} dtim={}/{}", self.aid, u8::from(have), u8::from(fresh), self.bcn.bi, self.bcn.dtim_count, self.bcn.dtim_period);
                // 비콘을 하나도 못 봤으면 리눅스처럼 결합 표시 없이 aid 만 (DTIM 을 모름)
                let m = self.mac_cmd(k::ACT_MODIFY, self.tgt.bssid, have);
                let n = k::mac_ctx(&mut b, &m);
                self.have |= HAVE_ASSOC;
                self.send(Own::Cx, k::C_MAC_CONTEXT, &b[..n])
            }
            // `bss_info_changed(ASSOC)`: MAC 뒤 MAC 전원
            2 => {
                let n = k::mac_power(&mut b);
                self.send(Own::Cx, k::C_MAC_PM_POWER, &b[..n])
            }
            3 => {
                if self.img.has_capa(fw::CAPA_DYNAMIC_QUOTA) {
                    self.cx = Cx::Bss(4);
                    return;
                }
                let n = k::time_quota(&mut b, true);
                self.have |= HAVE_QUOTA;
                self.send(Own::Cx, k::C_TIME_QUOTA, &b[..n])
            }
            4 => {
                if !self.te_live {
                    self.cx = Cx::Bss(5);
                    return;
                }
                self.te_live = false;
                let n = k::time_event(&mut b, false, self.te_uid);
                self.send(Own::Cx, k::C_TIME_EVENT, &b[..n])
            }
            _ => {
                dnote!(self.bus, "IWL7.conn res=ok ch={} aid={}", self.tgt.chan, self.aid);
                self.linked = true;
                self.lost = false;
                self.saw_bcn = false;
                self.last_bcn = now;
                self.cx = Cx::Done;
                return;
            }
        };
        if ok {
            self.cx = Cx::Bss(s + 1);
        }
    }

    /// 앞 접속 정리 (`iwl_mvm_rm_sta` · `unassign_vif_chanctx`, 올린 것만): 시간 사건 → MAC(결합 아님) → 시간 몫 → 비우기 → 큐 끔 → STA → BINDING → PHY → MAC(BSSID 비움)
    fn cx_tear(&mut self, s: u8) {
        let mut b = [0u8; 160];
        let (bit, ok) = match s {
            0 if self.te_live => {
                self.te_live = false;
                let n = k::time_event(&mut b, false, self.te_uid);
                (0, self.send(Own::Cx, k::C_TIME_EVENT, &b[..n]))
            }
            1 if self.have & HAVE_ASSOC != 0 => {
                let m = self.mac_cmd(k::ACT_MODIFY, self.tgt.bssid, false);
                let n = k::mac_ctx(&mut b, &m);
                (HAVE_ASSOC, self.send(Own::Cx, k::C_MAC_CONTEXT, &b[..n]))
            }
            2 if self.have & HAVE_QUOTA != 0 => {
                let n = k::time_quota(&mut b, false);
                (HAVE_QUOTA, self.send(Own::Cx, k::C_TIME_QUOTA, &b[..n]))
            }
            3 if self.have & HAVE_Q != 0 => {
                let n = k::txpath_flush(&mut b, 1 << k::Q_MGMT);
                (0, self.send(Own::Cx, k::C_TXPATH_FLUSH, &b[..n]))
            }
            4 if self.have & HAVE_Q != 0 => {
                self.tx_live = false;
                let n = k::scd_txq_cfg(&mut b, k::STA_AP, k::TID_NON_QOS, k::Q_MGMT, false, 0);
                (HAVE_Q, self.send(Own::Cx, k::C_SCD_QUEUE_CFG, &b[..n]))
            }
            5 if self.have & HAVE_STA != 0 => {
                let n = k::remove_sta(&mut b, k::STA_AP);
                (HAVE_STA, self.send(Own::Cx, k::C_REMOVE_STA, &b[..n]))
            }
            6 if self.have & HAVE_BIND != 0 => {
                let n = k::binding(&mut b, k::ACT_REMOVE);
                (HAVE_BIND, self.send(Own::Cx, k::C_BINDING, &b[..n]))
            }
            7 if self.have & HAVE_PHY != 0 => {
                let n = k::phy_ctx(&mut b, k::ACT_REMOVE, self.tgt.chan as u8, self.tx_ant, self.rx_ant);
                (HAVE_PHY, self.send(Own::Cx, k::C_PHY_CONTEXT, &b[..n]))
            }
            8 if self.have & HAVE_MACB != 0 => {
                let m = self.mac_cmd(k::ACT_MODIFY, [0; 6], false);
                let n = k::mac_ctx(&mut b, &m);
                (HAVE_MACB, self.send(Own::Cx, k::C_MAC_CONTEXT, &b[..n]))
            }
            0..=8 => (0, true),
            _ => {
                self.have = 0;
                self.tx_live = false;
                self.cx = if self.want_cx { Cx::Setup(0) } else { Cx::Idle };
                return;
            }
        };
        if ok {
            self.have &= !bit;
            self.cx = Cx::Tear(s + 1);
        }
    }

    fn reset_link(&mut self) {
        self.tk = None;
        self.gtk = None;
        self.bcq = false;
        self.grp_tkip = false;
        self.txpn = [0; 6];
        self.port_open = false;
        self.linked = false;
        self.lost = false;
        self.aid = 0;
        self.rxq_head = 0;
        self.rxq_tail = 0;
    }
}

/// 펌웨어 명령 판 표 (묶음 0) 와 이 드라이버의 모양 — 다르면 로그로 남긴다
const VER_EXPECT: &[(&str, u8, u8)] = &[
    ("PHY_CONTEXT", 0x08, 1),
    ("ADD_STA", 0x18, 7),
    ("REMOVE_STA", 0x19, 2),
    ("SCD_QUEUE_CFG", 0x1d, 1),
    ("TXPATH_FLUSH", 0x1e, 1),
    ("MAC_CONTEXT", 0x28, 3),
    ("TIME_EVENT", 0x29, 2),
    ("BINDING", 0x2b, 1),
    ("SCAN_OFFLOAD", 0x51, 1),
    ("NVM_ACCESS", 0x88, 2),
];

/// 비콘의 TIM (DTIM 셈, DTIM 주기)
fn tim(f: &[u8]) -> Option<(u32, u32)> {
    let mut o = 36;
    while o + 2 <= f.len() {
        let (id, l) = (f[o], usize::from(f[o + 1]));
        if o + 2 + l > f.len() {
            return None;
        }
        if id == 5 && l >= 2 {
            return Some((u32::from(f[o + 2]), u32::from(f[o + 3])));
        }
        o += 2 + l;
    }
    None
}

impl<B: Bus> WifiDev for Iwl7<'_, B> {
    fn name(&self) -> &'static str {
        self.chip.name
    }

    fn mac(&self) -> [u8; 6] {
        self.mac
    }

    fn poll(&mut self, _now: u32) {
        let now = self.bus.ms();
        match self.state {
            DevState::Off | DevState::Failed(_) => {}
            DevState::Starting => {
                if (now.wrapping_sub(self.wake) as i32) >= 0 {
                    self.init_step();
                }
            }
            DevState::Ready => {
                if (self.pend.is_some() || self.hold || now.wrapping_sub(self.err_at) >= ERR_CHECK_MS) && {
                    self.err_at = now;
                    self.check_fw_error()
                } {
                    self.lost = self.linked;
                    return;
                }
                let t0 = self.bus.ms();
                let f0 = self.rx_frames;
                self.rx_poll(now);
                let t1 = self.bus.ms();
                self.tx_stale(now);
                self.scan_poll(now);
                self.cx_poll(now);
                // 한 번에 5 ms 넘게 걸리면 어디서인지 남긴다 (1218b 2번 PC: 찾는 중 `net 23.30 ms` 한 번)
                let t2 = self.bus.ms();
                if t2.wrapping_sub(now) >= 5 {
                    let (n, by, ids) = self.rx_last;
                    dnote!(
                        self.bus,
                        "IWL7.slow ms={} err_ms={} int={:#x} rx_ms={} (stts={} rb={} wptr={}) rbs={} bytes={} pkts={:#x},{:#x},{:#x},{:#x} frames={} scan={} cx={:?}",
                        t2.wrapping_sub(now),
                        t0.wrapping_sub(now),
                        self.last_int,
                        t1.wrapping_sub(t0),
                        self.rx_t[0],
                        self.rx_t[1],
                        self.rx_t[2],
                        n,
                        by,
                        ids[0],
                        ids[1],
                        ids[2],
                        ids[3],
                        self.rx_frames - f0,
                        u8::from(self.scan_active),
                        self.cx
                    );
                }
                if self.linked && !self.lost && self.saw_bcn && now.wrapping_sub(self.last_bcn) > BEACON_LOSS_MS {
                    dnote!(self.bus, "IWL7.link res=down why=no_beacon");
                    self.lost = true;
                }
            }
        }
    }

    fn state(&self) -> DevState {
        self.state
    }

    fn scan_start(&mut self) -> bool {
        if self.state != DevState::Ready || self.scan_active || self.linked || !matches!(self.cx, Cx::Idle | Cx::Failed(_) | Cx::Tear(_)) {
            return false;
        }
        self.aps.clear();
        self.scan_pass = 0;
        self.scan_sent = false;
        self.scan_done = false;
        self.scan_active = true;
        true
    }

    fn scanning(&self) -> bool {
        self.scan_active
    }

    fn aps(&self) -> &ApList {
        &self.aps
    }

    fn assoc_start(&mut self, ap: &Ap, ssid: &[u8]) -> bool {
        if self.state != DevState::Ready || ssid.len() > 32 || !self.chan_ok(ap.chan) {
            return false;
        }
        if self.scan_active {
            self.scan_active = false;
            if self.pend.is_some_and(|p| p.who == Own::Scan) {
                self.pend = None;
            }
        }
        self.tgt = *ap;
        self.tgt_ssid[..ssid.len()].copy_from_slice(ssid);
        self.tgt_ssid_len = ssid.len();
        self.reset_link();
        self.listen = true;
        self.want_cx = true;
        self.cx = if self.have != 0 { Cx::Tear(0) } else { Cx::Setup(0) };
        true
    }

    fn assoc_state(&self) -> AssocState {
        match self.cx {
            Cx::Idle => AssocState::Idle,
            Cx::Tear(_) if !self.want_cx => AssocState::Idle,
            Cx::Done => AssocState::Done,
            Cx::Failed(c) => AssocState::Failed(c),
            _ => AssocState::Working,
        }
    }

    fn install_key(&mut self, key: &KeyInfo) -> bool {
        if key.len < 16 || self.cx != Cx::Done {
            return false;
        }
        let mut raw = [0u8; 16];
        raw.copy_from_slice(&key.key[..16]);
        if key.pairwise {
            if !key.cipher_ccmp {
                return false;
            }
            self.tk = Some(Aes128::new(&raw));
            self.txpn = [0; 6];
        } else if key.cipher_ccmp {
            self.gtk = Some(Aes128::new(&raw));
            self.grp_tkip = false;
            self.bcq = true;
        } else {
            self.gtk_raw = raw;
            self.gtk = None;
            self.grp_tkip = true;
            self.bcq = true;
        }
        true
    }

    fn port_open(&mut self, open: bool) {
        self.port_open = open;
    }

    fn disassoc(&mut self) {
        if self.state == DevState::Ready && (self.cx == Cx::Done || self.linked) && self.tx_live {
            let mut fr = [0u8; 26];
            fr[0] = 0xC0;
            fr[4..10].copy_from_slice(&self.tgt.bssid);
            fr[10..16].copy_from_slice(&self.mac);
            fr[16..22].copy_from_slice(&self.tgt.bssid);
            fr[24] = 3;
            let _ = self.tx_mgmt(&fr);
        }
        if self.pend.is_some_and(|p| p.who == Own::Cx) {
            self.pend = None;
            self.hold = false;
            self.release();
        }
        self.want_cx = false;
        self.listen = false;
        self.reset_link();
        self.cx = if (self.have != 0 || self.te_live) && self.state == DevState::Ready { Cx::Tear(0) } else { Cx::Idle };
    }

    fn tx_eth(&mut self, eth: &[u8]) -> bool {
        if self.state != DevState::Ready || self.cx != Cx::Done || eth.len() < 14 {
            return false;
        }
        let eapol = eth[12] == 0x88 && eth[13] == 0x8E;
        if !eapol && !(self.port_open && self.tk.is_some()) {
            return false;
        }
        self.tx_data(eth)
    }

    fn rx_eth(&mut self, buf: &mut [u8]) -> usize {
        if self.rxq_head == self.rxq_tail {
            return 0;
        }
        let n = usize::from(self.rxq_len[self.rxq_tail]).min(buf.len());
        buf[..n].copy_from_slice(&self.rxq[self.rxq_tail][..n]);
        self.rxq_tail = (self.rxq_tail + 1) % RXQ;
        n
    }

    fn link_lost(&self) -> bool {
        self.lost
    }
}

#[cfg(test)]
#[path = "iwl7_tests.rs"]
mod tests;
