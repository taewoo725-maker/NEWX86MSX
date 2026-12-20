// made in Kim.T.W. 수정일 : 2026-12-19
//! Qualcomm Atheros QCA6174/QCA9377 (ath10k, PCIe) 무선랜 구동 — 9.0.23 `uefi/ath10k.c`(8.7.36~8.7.70)를 옮긴 것.
//!
//! 순서(C 와 같음): 칩 깨우기 → 콜드·웜 리셋 → 복사엔진(CE) 링 → 진단 CE 로 타깃 설정(init_config) → BMI 로 타깃 설정·보드데이터·OTP·펌웨어 올리기 → BMI_DONE
//! → HTC 준비(READY) → 서비스 연결(HTT·WMI) → 설정 완료 → WMI-TLV 초기화 → HTT 설정 → 채널·규제 도메인 → vdev 만들기 → 스캔 → (접속: vdev 시작 → peer → 인증 → 결합).
//! 값과 순서의 출처: 리눅스 ath10k(ISC 라이선스)의 숫자·구조 사실과 2번 PC(Lenovo 80TV) 실측 MMIO 추적. 소스는 복사하지 않고 다시 썼다.
//! 모든 단계는 시험판 로그 줄 `ATH.<단계> res=ok|fail ms=<걸린 시간> …` 로 남는다(`dnote!`, 제품판에는 없음).
//!
//! **C 와 다른 점**: ① 하드웨어는 [`Bus`] 특성 뒤에 있다(호스트에서 가짜 칩으로 시험) ② DMA 는 한 덩어리 영역 안의 오프셋으로 다룬다 ③ 스캔·접속·데이터는 기다리지 않고 `poll` 이 진행한다
//! (켜기 `start` 는 C 처럼 한 번에 하고 몇 초 걸린다) ④ C 의 진단 전용 부분(복구 시도 4 종·PCI 설정 덤프·MMIO 추적 덤프)은 옮기지 않았다.
//! ⑤ **C 에 없던 것**(접속 뒤의 키·데이터)은 이 판에서 새로 썼고 실기로만 확인할 수 있다 — `peer_assoc`·`vdev_up`·`install_key`·HTT 보내기/받기(모듈 아래쪽 "새로 쓴 부분").

use crate::dev::{AssocState, DevState, KeyInfo, LogSink, WifiDev};
use crate::dnote;
use crate::dot11::{self, Ap, ApList};

// ---------------------------------------------------------------- 하드웨어 상수 (BAR0 기준)
const A_PCIE_LOCAL: u32 = 0x0008_0000;
const A_SOC_WAKE: u32 = A_PCIE_LOCAL + 0x0004;
const A_RTC_STATE: u32 = A_PCIE_LOCAL;
const A_GLOBAL_RESET: u32 = A_PCIE_LOCAL + 0x0008;
const A_RTC_SOC: u32 = 0x0000_0800;
const A_WMAC: u32 = 0x0000_1000;
const A_SOC_CORE: u32 = 0x0003_A000;
const A_FW_IND: u32 = 0x0003_A028;
const A_CORE_CTRL: u32 = A_SOC_CORE;
const fn a_ce_base(n: u32) -> u32 {
    0x0003_4400 + 0x400 * n
}
const CE_SR_BA: u32 = 0x00;
const CE_SR_SIZE: u32 = 0x04;
const CE_DR_BA: u32 = 0x08;
const CE_DR_SIZE: u32 = 0x0C;
const CE_CTRL1: u32 = 0x10;
const CE_HOST_IE: u32 = 0x2C;
const CE_MISC_IE: u32 = 0x34;
const CE_SR_WR: u32 = 0x3C;
const CE_DST_WR: u32 = 0x40;
const CE_SRRI: u32 = 0x44;
const CE_DRRI: u32 = 0x48;
const CE_SRC_WM: u32 = 0x4C;
const CE_DST_WM: u32 = 0x50;
const FW_IND_EVENT_PENDING: u32 = 1;
const FW_IND_INITIALIZED: u32 = 2;

// 호스트 인터페이스 (타깃 메모리)
const HOST_INTEREST: u32 = 0x0040_0800;
const fn hi(off: u32) -> u32 {
    HOST_INTEREST + off
}
const HI_APP_HOST_INTEREST: u32 = 0x00;
const HI_OPTION_FLAG: u32 = 0x10;
const HI_BE: u32 = 0x44;
const HI_BOARD_DATA: u32 = 0x54;
const HI_BOARD_DATA_INIT: u32 = 0x58;
const HI_BOARD_EXT_DATA: u32 = 0xAC;
const HI_HCI_PWR_EXT: u32 = 0xBC;
const HI_OPTION_FLAG2: u32 = 0xCC;
const HI_INTERCONNECT: u32 = 0xF8;
const HI_EARLY_ALLOC: u32 = 0x100;
const HI_FW_SWAP: u32 = 0x104;
const HTC_PROTOCOL_VERSION: u32 = 0x0002;

/// 펌웨어·OTP 를 올리는 타깃 주소 (QCA9377 hw1.0, `patch_load_addr`)
const LOAD_ADDR: u32 = 0x1234;

// BMI 명령
const BMI_DONE: u32 = 1;
const BMI_READ_MEMORY: u32 = 2;
const BMI_WRITE_MEMORY: u32 = 3;
const BMI_EXECUTE: u32 = 4;
const BMI_READ_SOC_REGISTER: u32 = 6;
const BMI_WRITE_SOC_REGISTER: u32 = 7;
const BMI_GET_TARGET_INFO: u32 = 8;
const BMI_LZ_STREAM_START: u32 = 13;
const BMI_LZ_DATA: u32 = 14;

// HTC
const HTC_EP0: i32 = 0;
const HTC_MSG_READY: u16 = 1;
const HTC_MSG_CONNECT: u8 = 2;
const HTC_MSG_CONNECT_RESP: u16 = 3;
const HTC_MSG_SETUP_COMPLETE_EX: u8 = 5;
const SVC_WMI_CONTROL: u16 = 0x0100;
const SVC_HTT_DATA: u16 = 0x0300;
const HTC_FLAG_NEED_CREDIT_UPDATE: u8 = 0x01;
const HTC_FLAG_TRAILER: u8 = 0x02;

// WMI 명령·이벤트·태그
const WMI_INIT_CMDID: u32 = 0x0001;
const WMI_START_SCAN_CMDID: u32 = 0x3001;
const WMI_SCAN_CHAN_LIST_CMDID: u32 = 0x3003;
const WMI_PDEV_SET_REGDOMAIN_CMDID: u32 = 0x4001;
const WMI_PDEV_SET_PARAM_CMDID: u32 = 0x4003;
const WMI_VDEV_CREATE_CMDID: u32 = 0x5001;
const WMI_VDEV_DELETE_CMDID: u32 = 0x5002;
const WMI_VDEV_START_CMDID: u32 = 0x5003;
const WMI_VDEV_UP_CMDID: u32 = 0x5005;
const WMI_VDEV_DOWN_CMDID: u32 = 0x5007;
const WMI_VDEV_INSTALL_KEY_CMDID: u32 = 0x5009;
const WMI_PEER_CREATE_CMDID: u32 = 0x6001;
const WMI_PEER_DELETE_CMDID: u32 = 0x6002;
const WMI_PEER_SET_PARAM_CMDID: u32 = 0x6004;
/// 리눅스 `WMI_TLV_PEER_AUTHORIZE`: 이 값을 켜야 펌웨어가 암호화 데이터를 내보낸다
const WMI_PEER_AUTHORIZE: u32 = 3;
const WMI_PEER_ASSOC_CMDID: u32 = 0x6005;
const WMI_MGMT_TX_SEND_CMDID: u32 = 0x7008;
const WMI_SERVICE_MGMT_TX_WMI: u32 = 76;
const WMI_ECHO_CMDID: u32 = 0x1D001;
const WMI_PDEV_PARAM_DYNAMIC_BW: u32 = 0x0A;
const WMI_PDEV_PARAM_PMF_QOS: u32 = 0x22;
const WMI_PDEV_PARAM_ARP_AC_OVERRIDE: u32 = 0x23;
const WMI_PDEV_PARAM_ANI_ENABLE: u32 = 0x25;
const WMI_SERVICE_READY_EV: u32 = 0x0001;
const WMI_READY_EV: u32 = 0x0002;
const WMI_SCAN_EV: u32 = 0x3001;
const WMI_MGMT_RX_EV: u32 = 0x7001;
const TAG_ARRAY_UINT32: u32 = 0x10;
const TAG_ARRAY_BYTE: u32 = 0x11;
const TAG_ARRAY_STRUCT: u32 = 0x12;
const TAG_ARRAY_FIXED_STRUCT: u32 = 0x13;
const TAG_STRUCT_SERVICE_READY: u32 = 0x20;
const TAG_STRUCT_READY: u32 = 0x23;
const TAG_STRUCT_SCAN_EVENT: u32 = 0x24;
const TAG_STRUCT_MGMT_RX_HDR: u32 = 0x2C;
const TAG_STRUCT_INIT_CMD: u32 = 0x4A;
const TAG_STRUCT_RESOURCE_CONFIG: u32 = 0x4B;
const TAG_STRUCT_START_SCAN: u32 = 0x4D;
const TAG_STRUCT_PDEV_SET_REGDOMAIN: u32 = 0x51;
const TAG_STRUCT_SCAN_CHAN_LIST: u32 = 0x4F;
const TAG_STRUCT_CHANNEL: u32 = 0x50;
const TAG_STRUCT_VDEV_CREATE: u32 = 0x56;
const TAG_STRUCT_VDEV_DELETE: u32 = 0x57;
const TAG_STRUCT_VDEV_START: u32 = 0x58;
const TAG_STRUCT_PEER_CREATE: u32 = 0x61;
const TAG_STRUCT_PDEV_SET_PARAM: u32 = 0x52;
const TAG_STRUCT_MGMT_TX: u32 = 0x1A6;
const TAG_STRUCT_ECHO: u32 = 0x95;
// 새로 쓴 부분(C 에 없음, 리눅스 태그 열거 순서에서 센 값 — 실기로 확인 필요)
const TAG_STRUCT_VDEV_UP: u32 = 0x5C;
const TAG_STRUCT_VDEV_INSTALL_KEY: u32 = 0x60;
const TAG_STRUCT_PEER_DELETE: u32 = 0x62;
const TAG_STRUCT_PEER_SET_PARAM: u32 = 0x64;
const TAG_STRUCT_PEER_ASSOC: u32 = 0x65;
const TAG_STRUCT_VHT_RATE_SET: u32 = 0x66;
/// 리눅스 `wmi_tlv_peer_flags`: 인증됨 · 4-way 가 남음 (WPA2). QoS(0x2)는 결합 요청에 WMM 이 없으므로 켜지 않는다
const WMI_PEER_FLAG_AUTH: u32 = 0x1;
const WMI_PEER_FLAG_NEED_PTK_4_WAY: u32 = 0x4;
const TAG_STRUCT_VDEV_DOWN: u32 = 0x5E;

// HTT
const HTT_H2T_VERSION_REQ: u8 = 0;
/// 리눅스 `htt_h2t_msg_type`: TX_FRM = 1 (3 은 통계 요청이다 — 9.0.23 에서 새로 쓴 부분의 잘못)
const HTT_H2T_TX_FRM: u8 = 1;
/// 보내기 종류 (리눅스 `ath10k_hw_txrx_mode`): 네이티브 와이파이 · 관리 프레임(HTT 3.0 이상)
const HTT_TXMODE_NWIFI: u8 = 1;
const HTT_TXMODE_MGMT: u8 = 3;
/// 칩이 미리 받아 보는 앞쪽 길이 (리눅스 `htt->prefetch_len`)
const HTT_PREFETCH: usize = 50;
/// 보내기 칸 안에서 프레임 본문이 시작하는 자리
const TX_BODY: usize = 64;
const HTT_H2T_RX_RING_CFG: u8 = 2;
const HTT_H2T_AGGR_CFG: u8 = 5;
const HTT_T2H_VERSION_CONF: u8 = 0;
const HTT_T2H_PEER_MAP: u8 = 3;
const HTT_T2H_TX_COMPL: u8 = 7;
/// 관리 프레임 보내기 완료 (한 번에 하나)
const HTT_T2H_MGMT_TX_COMPL: u8 = 14;
/// 켠 뒤 WMI 크레딧이 돌아오기를 기다리는 최대 시간 (보통 몇 ms 안에 온다)
const CREDIT_WAIT_MS: u32 = 200;
/// 키를 넣기 전에, 앞서 보낸 프레임(4-way 마지막 답장)이 나갔다는 알림을 기다리는 최대 시간
const TX_DRAIN_MS: u32 = 100;
const HTT_T2H_RX_IN_ORD_PADDR_IND: u8 = 0x12;
const HTT_RING_SIZE: u32 = 128;
const HTT_RING_FILL: u32 = 63;
const HTT_RX_BUF_SZ: u32 = 2048;
/// 수신 서술자 크기(4 바이트 단위 75 = 페이로드 오프셋 300 바이트, htt_rx_desc_v1)
const HTT_RX_DESC_BYTES: usize = 300;

/// 호스트가 칩 접근에 쓰는 모든 것 (실제: BAR0 MMIO + PCI 설정 + 4GB 아래 DMA 영역 + 시계 + 포트 입출력)
pub trait Bus: LogSink {
    /// BAR0 레지스터 읽기·쓰기
    fn r32(&mut self, off: u32) -> u32;
    fn w32(&mut self, off: u32, v: u32);
    /// 이 장치(기능 0)의 PCI 설정 공간 읽기·쓰기 (dword 단위, `off` 는 4 의 배수)
    fn cfg_read(&mut self, off: u32) -> u32;
    fn cfg_write(&mut self, off: u32, v: u32);
    /// DMA 영역(4 GiB 아래, 장치와 같이 쓰는 메모리) 안 `off` 에서 읽기·쓰기. 장치가 바꾸는 메모리라 매번 실제로 읽고 쓴다.
    fn dma_read(&mut self, off: usize, out: &mut [u8]);
    fn dma_write(&mut self, off: usize, data: &[u8]);
    /// DMA 영역 안 `off` 의 장치 주소(32비트)
    fn dma_addr(&self, off: usize) -> u32;
    fn dma_size(&self) -> usize;
    /// 단조 증가 ms 시계
    fn ms(&mut self) -> u32;
    fn delay_us(&mut self, us: u32);
    /// 포트 입출력(Lenovo EC 의 무선 스위치용)
    fn inb(&mut self, port: u16) -> u8;
    fn outb(&mut self, port: u16, v: u8);
    /// 기종 블록(BOARD)이 무선 스위치를 켜 주나: `Some(켜졌나)` = 블록이 했다 (내장 EC 방법을 또 하지 않는다), `None` = 블록 없음·못 함 (내장 방법이 한다)
    fn board_wifi_on(&mut self) -> Option<bool> {
        None
    }
    /// 메모리 울타리(DMA 쓰기가 장치에 보이게)
    fn fence(&mut self) {}
    /// 켜기가 끝났다 — 켜는 동안만 쓰던 것(펌웨어를 부르는 PCI 설정 공간 접근 등)을 놓는다
    fn detach(&mut self) {}
}

#[derive(Clone, Copy, Default)]
struct Ce {
    base: u32,
    sr: usize,
    sr_n: u32,
    sr_sw: u32,
    sr_wr: u32,
    dr: usize,
    dr_n: u32,
    dr_sw: u32,
    dr_wr: u32,
    rxbuf: usize,
    rxsz: u32,
    rxcnt: u32,
}

/// 펌웨어·보드 파일 (USB 의 `DRV\ATH10K\firmware-6.bin`·`board-2.bin`)
#[derive(Clone, Copy)]
pub struct Files<'a> {
    pub fw: &'a [u8],
    pub board2: &'a [u8],
}

/// 펌웨어 파일에서 뽑은 본체·OTP
#[derive(Default)]
pub struct FwImg<'a> {
    pub fw: &'a [u8],
    pub otp: &'a [u8],
}

fn le32(p: &[u8]) -> u32 {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

fn put32(p: &mut [u8], v: u32) {
    p[..4].copy_from_slice(&v.to_le_bytes());
}

/// `firmware-N.bin`("QCA-ATH10K" + IE 들)을 풀어 본체(IE 3)와 OTP(IE 4)를 찾는다 (`fw_parse`). 오류 -1 매직, -2 길이, -3 본체 없음.
pub fn fw_parse(b: &[u8]) -> Result<FwImg<'_>, i32> {
    const MAGIC: &[u8; 10] = b"QCA-ATH10K";
    let n = b.len();
    if n < 16 || &b[..10] != MAGIC {
        return Err(-1);
    }
    let mut p = 12usize;
    let mut o = FwImg::default();
    while p + 8 <= n {
        let (t, l) = (le32(&b[p..]), le32(&b[p + 4..]) as usize);
        p += 8;
        if p + l > n {
            return Err(-2);
        }
        if t == 3 {
            o.fw = &b[p..p + l];
        }
        if t == 4 {
            o.otp = &b[p..p + l];
        }
        p += (l + 3) & !3;
    }
    if o.fw.is_empty() { Err(-3) } else { Ok(o) }
}

/// `board-2.bin` 에서 `want`("bus=pci,vendor=168c,device=…,subsystem-vendor=…,subsystem-device=…") 항목의 보드 데이터를 찾는다 (`board_find`). 오류 -1 매직, -2 길이, -3 항목 없음.
pub fn board_find<'a>(b: &'a [u8], want: &[u8]) -> Result<&'a [u8], i32> {
    const MAGIC: &[u8; 16] = b"QCA-ATH10K-BOARD";
    let n = b.len();
    if n < 24 || &b[..16] != MAGIC {
        return Err(-1);
    }
    let mut p = 20usize;
    while p + 8 <= n {
        let (t, l) = (le32(&b[p..]), le32(&b[p + 4..]) as usize);
        p += 8;
        if p + l > n {
            return Err(-2);
        }
        if t == 0 {
            let (mut nm, mut dt): (Option<&[u8]>, Option<&[u8]>) = (None, None);
            let mut q = 0usize;
            while q + 8 <= l {
                let (st, sl) = (le32(&b[p + q..]), le32(&b[p + q + 4..]) as usize);
                q += 8;
                if q + sl > l {
                    break;
                }
                if st == 0 {
                    nm = Some(&b[p + q..p + q + sl]);
                }
                if st == 1 {
                    dt = Some(&b[p + q..p + q + sl]);
                }
                q += (sl + 3) & !3;
            }
            if let (Some(nm), Some(dt)) = (nm, dt) {
                let wl = want.len();
                if nm.len() >= wl && &nm[..wl] == want && (nm.len() == wl || nm[wl] == 0) {
                    return Ok(dt);
                }
            }
        }
        p += (l + 3) & !3;
    }
    Err(-3)
}

/// 이 PC 의 보드 항목 이름을 만든다 (`bus=pci,vendor=168c,device=XXXX,subsystem-vendor=YYYY,subsystem-device=ZZZZ`)
pub fn board_name(id: u32, sub: u32, out: &mut [u8; 96]) -> usize {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut n = 0;
    let put = |s: &[u8], out: &mut [u8; 96], n: &mut usize| {
        out[*n..*n + s.len()].copy_from_slice(s);
        *n += s.len();
    };
    let h4 = |v: u32| -> [u8; 4] { [HEX[(v >> 12 & 15) as usize], HEX[(v >> 8 & 15) as usize], HEX[(v >> 4 & 15) as usize], HEX[(v & 15) as usize]] };
    put(b"bus=pci,vendor=168c,device=", out, &mut n);
    put(&h4(id >> 16), out, &mut n);
    put(b",subsystem-vendor=", out, &mut n);
    put(&h4(sub & 0xFFFF), out, &mut n);
    put(b",subsystem-device=", out, &mut n);
    put(&h4(sub >> 16), out, &mut n);
    n
}

/// QCA6174 집안(003E·0041)이 이 펌웨어(QCA6174 hw3.0, `ATH10K_QCA6174\firmware-6.bin`)로 켜질 수 있는 판인가: SOC_CHIP_ID 의 rev 칸(비트 8~11)이 8·9·10(hw3.0·3.1·3.2).
/// hw1.x·hw2.x 는 hw2.1 펌웨어가 따로 필요해 거부한다. 그 밖의 장치(QCA9377 = 0042 …)는 이 검사를 하지 않는다 (옛 길 그대로).
pub fn qca6174_hw_ok(chip_id: u32) -> bool {
    matches!((chip_id >> 8) & 0xF, 8..=10)
}

/// QCA6174 집안 장치 번호(003E·0041)인가
pub fn is_qca6174(dev: u32) -> bool {
    dev == 0x003E || dev == 0x0041
}

/// `board-2.bin` 의 항목을 차례로 (이름, 보드 데이터). 모양이 틀리면 거기서 멈춘다.
fn board_entries<'a>(b: &'a [u8], mut f: impl FnMut(&'a [u8], &'a [u8]) -> bool) {
    if b.len() < 24 || &b[..16] != b"QCA-ATH10K-BOARD" {
        return;
    }
    let n = b.len();
    let mut p = 20usize;
    while p + 8 <= n {
        let (t, l) = (le32(&b[p..]), le32(&b[p + 4..]) as usize);
        p += 8;
        if p + l > n {
            return;
        }
        if t == 0 {
            let (mut nm, mut dt): (Option<&[u8]>, Option<&[u8]>) = (None, None);
            let mut q = 0usize;
            while q + 8 <= l {
                let (st, sl) = (le32(&b[p + q..]), le32(&b[p + q + 4..]) as usize);
                q += 8;
                if q + sl > l {
                    break;
                }
                match st {
                    0 => nm = Some(&b[p + q..p + q + sl]),
                    1 => dt = Some(&b[p + q..p + q + sl]),
                    _ => {}
                }
                q += (sl + 3) & !3;
            }
            if let (Some(nm), Some(dt)) = (nm, dt) {
                let nm = &nm[..nm.iter().position(|&c| c == 0).unwrap_or(nm.len())];
                if f(nm, dt) {
                    return;
                }
            }
        }
        p += (l + 3) & !3;
    }
}

/// 이 PC 의 항목이 없을 때 대신 쓸 보드 항목 (이름, 데이터): `bus=pci,vendor=168c,device=XXXX,` 로 시작하고 `variant=` 가 없는 것 중
/// 칩 회사 기준판(`subsystem-vendor=168c`)을 먼저, 없으면 그 장치의 첫 항목. 리눅스는 이때 board.bin(API 1)을 쓴다 — 꾸러미에 그 파일이 없어 대신함.
pub fn board_fallback(b: &[u8], id: u32) -> Option<(&[u8], &[u8])> {
    let mut pre = [0u8; 96];
    let n = board_name(id, 0, &mut pre);
    // `…device=XXXX,subsystem-vendor=` 까지가 앞머리
    let cut = n - b"0000,subsystem-device=0000".len();
    let (pre, refv) = (&pre[..cut], b"168c,");
    let ok = |nm: &[u8]| nm.len() > cut && &nm[..cut] == pre && !nm.windows(8).any(|w| w == b"variant=");
    let (mut first, mut refb) = (None, None);
    board_entries(b, |nm, dt| {
        if ok(nm) {
            if first.is_none() {
                first = Some((nm, dt));
            }
            if nm[cut..].starts_with(refv) {
                refb = Some((nm, dt));
                return true;
            }
        }
        false
    });
    refb.or(first)
}

/// WMI TLV 한 개를 찾는다: (내용 위치, 길이). `nth` 번째.
fn tlv_find(p: &[u8], tag: u32, nth: usize) -> Option<(usize, usize)> {
    let mut o = 0;
    let mut seen = 0;
    while o + 4 <= p.len() {
        let l = usize::from(p[o]) | usize::from(p[o + 1]) << 8;
        let t = u32::from(p[o + 2]) | u32::from(p[o + 3]) << 8;
        o += 4;
        if o + l > p.len() {
            break;
        }
        if t == tag {
            if seen == nth {
                return Some((o, l));
            }
            seen += 1;
        }
        o += l;
    }
    None
}

#[derive(Clone, Copy, Default)]
struct MemReq {
    id: u32,
    unit: u32,
    info: u32,
    units: u32,
}

/// 접속 진행 (비동기)
#[derive(Clone, Copy, PartialEq, Eq)]
enum As {
    Idle,
    /// vdev 시작을 보냈고 응답(0x5001)을 기다림
    VdevWait(u32),
    /// peer 를 만들고 100 ms 기다림
    PeerWait(u32),
    /// 인증 요청을 보냈고 응답을 기다림 (시작 시각, 몇 번째)
    AuthWait(u32, u8),
    AssocWait(u32, u8),
    /// peer 결합 정보·vdev up 을 보낸 뒤 잠깐 기다림
    UpWait(u32),
    Done,
    Failed(i32),
}

const RXS: usize = 2112;
/// 받은 이더넷 프레임 보관 칸
const RXQ: usize = 8;
const FRAME: usize = 1536;
const TXSLOTS: usize = 16;
const TXSLOT_BYTES: usize = 2048;

/// 결합 정보의 `WMI_PHY_MODE` (HT 없이 레거시만): 11A = 0, 11G = 1. 2 는 11B 라서 5GHz 에 보내면 펌웨어가 멈춘다
/// (2026-12-08 실기: 5GHz 공유기에 붙은 뒤 WMI 크레딧이 안 돌아오고 공유기 목록도 비었음)
fn peer_phy(is24: bool) -> u32 {
    if is24 { 1 } else { 0 }
}

/// QCA6174/QCA9377 드라이버
pub struct Ath10k<'a, B: Bus> {
    pub bus: B,
    files: Files<'a>,
    state: DevState,
    t_start: u32,
    ce: [Ce; 8],
    dmaoff: usize,
    // DMA 버퍼 오프셋
    bmitx: usize,
    bmirx: usize,
    txbuf: usize,
    diag: usize,
    mgmt_bufs: usize,
    mgmt_next: usize,
    tx_slots: usize,
    tx_next: usize,
    btx: [u8; 272],
    brx: [u8; 272],
    rxs: [u8; RXS],
    // HTC
    credits: u32,
    credit_size: u32,
    seq: [u8; 9],
    ep_wmi: i32,
    ep_htt: i32,
    wmi_credits: i32,
    /// 켜는 동안(`start`)만 참 — 켠 뒤에는 크레딧을 [`CREDIT_WAIT_MS`] 까지만 기다린다(IO 코어가 파일 서비스를 오래 멈추지 않게)
    blocking: bool,
    /// HTT 로 보내고 아직 완료 알림을 못 받은 프레임 수
    tx_pending: u32,
    ctrl: [u8; 64],
    ctrl_len: usize,
    // WMI
    wmibuf: [u8; 2064],
    wmin: usize,
    mr: [MemReq; 8],
    nmr: usize,
    svc_bmap: [u8; 64],
    svc_n: usize,
    mac: [u8; 6],
    wmi_ready: bool,
    svc_ready: bool,
    // 스캔
    aps: ApList,
    scan_active: bool,
    scan_done: bool,
    scan_started: bool,
    scan_var: u8,
    scan_t0: u32,
    scan_sid: u32,
    // 접속
    asx: As,
    tgt: Ap,
    tgt_ssid: [u8; 32],
    tgt_ssid_len: usize,
    conn_active: bool,
    vdev_resp: bool,
    txc_got: bool,
    cx_got: bool,
    cx_want: u8,
    cx_len: usize,
    cx_buf: [u8; 512],
    aid: u32,
    up: bool,
    // HTT
    htt_ver_ok: bool,
    htt_ring: usize,
    htt_alloc: usize,
    htt_rxbufs: usize,
    htt_alloc_idx: u32,
    /// 적어 둔 알 수 없는 HTT 이벤트 수
    htt_ev_logged: u8,
    /// 적어 둔 받은 데이터 수
    rx_logged: u8,
    port_open: bool,
    rxq: [[u8; FRAME]; RXQ],
    rxq_len: [u16; RXQ],
    rxq_head: usize,
    rxq_tail: usize,
    pub tx_count: u32,
    pub rx_count: u32,
    pub drops: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fail {
    /// 단계 번호 (C 의 `FAIL(code, …)`)
    At(i32),
}

impl<'a, B: Bus> Ath10k<'a, B> {
    pub fn new(bus: B, files: Files<'a>) -> Self {
        Self {
            bus,
            files,
            state: DevState::Off,
            t_start: 0,
            ce: [Ce::default(); 8],
            dmaoff: 0,
            bmitx: 0,
            bmirx: 0,
            txbuf: 0,
            diag: 0,
            mgmt_bufs: 0,
            mgmt_next: 0,
            tx_slots: 0,
            tx_next: 0,
            btx: [0; 272],
            brx: [0; 272],
            rxs: [0; RXS],
            credits: 0,
            credit_size: 0,
            seq: [0; 9],
            ep_wmi: -1,
            ep_htt: -1,
            wmi_credits: 0,
            blocking: true,
            tx_pending: 0,
            ctrl: [0; 64],
            ctrl_len: 0,
            wmibuf: [0; 2064],
            wmin: 0,
            mr: [MemReq { id: 0, unit: 0, info: 0, units: 0 }; 8],
            nmr: 0,
            svc_bmap: [0; 64],
            svc_n: 0,
            mac: [0; 6],
            wmi_ready: false,
            svc_ready: false,
            aps: ApList::new(),
            scan_active: false,
            scan_done: false,
            scan_started: false,
            scan_var: 0,
            scan_t0: 0,
            scan_sid: 0,
            asx: As::Idle,
            tgt: Ap::EMPTY,
            tgt_ssid: [0; 32],
            tgt_ssid_len: 0,
            conn_active: false,
            vdev_resp: false,
            txc_got: false,
            cx_got: false,
            cx_want: 0,
            cx_len: 0,
            cx_buf: [0; 512],
            aid: 0,
            up: false,
            htt_ver_ok: false,
            htt_ring: 0,
            htt_alloc: 0,
            htt_rxbufs: 0,
            htt_alloc_idx: 0,
            htt_ev_logged: 0,
            rx_logged: 0,
            port_open: false,
            rxq: [[0; FRAME]; RXQ],
            rxq_len: [0; RXQ],
            rxq_head: 0,
            rxq_tail: 0,
            tx_count: 0,
            rx_count: 0,
            drops: 0,
        }
    }

    // ------------------------------------------------------------ 저수준
    fn r(&mut self, o: u32) -> u32 {
        self.bus.r32(o)
    }
    fn w(&mut self, o: u32, v: u32) {
        self.bus.w32(o, v)
    }
    fn delay_ms(&mut self, ms: u32) {
        let t0 = self.bus.ms();
        while self.bus.ms().wrapping_sub(t0) < ms {
            self.bus.delay_us(100);
        }
    }
    fn since(&mut self, t0: u32) -> u32 {
        self.bus.ms().wrapping_sub(t0)
    }

    /// 단계 로그: `ATH.<단계> res=ok|fail ms=<시작부터 걸린 시간>`
    fn stage(&mut self, name: &str, ok: bool) {
        let ms = self.bus.ms().wrapping_sub(self.t_start);
        dnote!(self.bus, "ATH.{} res={} ms={}", name, if ok { "ok" } else { "fail" }, ms);
        let _ = (name, ok, ms);
    }

    fn dalloc(&mut self, n: usize, align: usize) -> Option<usize> {
        let o = (self.dmaoff + align - 1) & !(align - 1);
        if o + n > self.bus.dma_size() {
            return None;
        }
        self.dmaoff = o + n;
        let z = [0u8; 256];
        let mut p = 0;
        while p < n {
            let k = (n - p).min(z.len());
            self.bus.dma_write(o + p, &z[..k]);
            p += k;
        }
        Some(o)
    }

    fn pa(&self, off: usize) -> u32 {
        self.bus.dma_addr(off)
    }

    fn off_of(&self, addr: u32) -> usize {
        addr.wrapping_sub(self.bus.dma_addr(0)) as usize
    }

    // ------------------------------------------------------------ 복사엔진(CE)
    fn ce_wr(&mut self, id: usize, off: u32, v: u32) {
        let b = self.ce[id].base;
        self.w(b + off, v);
    }
    fn ce_rd(&mut self, id: usize, off: u32) -> u32 {
        let b = self.ce[id].base;
        self.r(b + off)
    }

    /// 리눅스 `ath10k_ce_init_src_ring` 와 같은 순서(추적에서 확인)
    fn ce_init_src(&mut self, id: usize, n: u32, dmax: u32) -> Option<()> {
        let sr = self.dalloc(n as usize * 8, 8)?;
        let sw = self.ce_rd(id, CE_SRRI) & (n - 1);
        let wr = self.ce_rd(id, CE_SR_WR) & (n - 1);
        self.ce[id].sr = sr;
        self.ce[id].sr_n = n;
        self.ce[id].sr_sw = sw;
        self.ce[id].sr_wr = wr;
        let pa = self.pa(sr);
        self.ce_wr(id, CE_SR_BA, pa);
        self.ce_wr(id, CE_SR_SIZE, n);
        let c = self.ce_rd(id, CE_CTRL1);
        self.ce_wr(id, CE_CTRL1, (c & !0xFFFF) | (dmax & 0xFFFF));
        let v = self.ce_rd(id, CE_SRC_WM);
        self.ce_wr(id, CE_SRC_WM, v & 0xFFFF_0000); // 낮은 표시 0
        let v = self.ce_rd(id, CE_SRC_WM);
        self.ce_wr(id, CE_SRC_WM, (v & 0xFFFF_0000) | (n & 0xFFFF)); // 높은 표시 = 항목 수
        Some(())
    }

    fn ce_init_dst(&mut self, id: usize, n: u32, rxsz: u32, post: u32) -> Option<()> {
        let dr = self.dalloc(n as usize * 8, 8)?;
        let sw = self.ce_rd(id, CE_DRRI) & (n - 1);
        let wr = self.ce_rd(id, CE_DST_WR) & (n - 1);
        self.ce[id].dr = dr;
        self.ce[id].dr_n = n;
        self.ce[id].dr_sw = sw;
        self.ce[id].dr_wr = wr;
        let pa = self.pa(dr);
        self.ce_wr(id, CE_DR_BA, pa);
        self.ce_wr(id, CE_DR_SIZE, n);
        let c = self.ce_rd(id, CE_CTRL1);
        self.ce_wr(id, CE_CTRL1, c); // 리눅스 추적: 목적지 링도 CTRL1 읽고 되씀(바이트 스왑 비트)
        let v = self.ce_rd(id, CE_DST_WM);
        self.ce_wr(id, CE_DST_WM, v & 0xFFFF_0000);
        let v = self.ce_rd(id, CE_DST_WM);
        self.ce_wr(id, CE_DST_WM, (v & 0xFFFF_0000) | (n & 0xFFFF));
        self.ce[id].rxsz = rxsz;
        self.ce[id].rxcnt = post;
        self.ce[id].rxbuf = self.dalloc((rxsz * post) as usize, 16)?;
        Some(())
    }

    /// 수신 버퍼 하나를 링 쓰기 위치에 올린다
    fn ce_post_rx(&mut self, id: usize) {
        let c = self.ce[id];
        let free = (c.dr_sw + c.dr_n - 1 - c.dr_wr) & (c.dr_n - 1);
        if free == 0 {
            return;
        }
        let slot = c.dr_wr % c.rxcnt;
        let addr = self.pa(c.rxbuf + (slot * c.rxsz) as usize);
        let mut d = [0u8; 8];
        d[..4].copy_from_slice(&addr.to_le_bytes());
        self.bus.dma_write(c.dr + c.dr_wr as usize * 8, &d);
        self.bus.fence();
        let wr = (c.dr_wr + 1) & (c.dr_n - 1);
        self.ce[id].dr_wr = wr;
        self.ce_wr(id, CE_DST_WR, wr);
    }

    fn ce_post_all(&mut self, id: usize) {
        for _ in 0..self.ce[id].rxcnt.saturating_sub(1) {
            self.ce_post_rx(id);
        }
    }

    /// 받은 것이 있으면 (버퍼 오프셋, 길이)
    fn ce_recv(&mut self, id: usize) -> Option<(usize, u32)> {
        let c = self.ce[id];
        if c.dr_n == 0 {
            return None;
        }
        let mut d = [0u8; 8];
        self.bus.dma_read(c.dr + c.dr_sw as usize * 8, &mut d);
        let nb = u32::from(u16::from_le_bytes([d[4], d[5]]));
        if nb == 0 {
            return None;
        }
        Some((self.off_of(le32(&d)), nb))
    }

    fn ce_recv_done(&mut self, id: usize) {
        let c = self.ce[id];
        let mut d = [0u8; 8];
        self.bus.dma_read(c.dr + c.dr_sw as usize * 8, &mut d);
        d[4] = 0;
        d[5] = 0;
        self.bus.dma_write(c.dr + c.dr_sw as usize * 8, &d);
        self.ce[id].dr_sw = (c.dr_sw + 1) & (c.dr_n - 1);
        self.ce_post_rx(id); // 한 개 쓰면 한 개 다시 올림
    }

    /// 송신: 조각 목록(장치 주소, 길이). 마지막 조각 말고는 gather 표시. 링 여유가 없으면 `false`
    fn ce_send(&mut self, id: usize, parts: &[(u32, u32)]) -> bool {
        let c = self.ce[id];
        let used = c.sr_wr.wrapping_sub(c.sr_sw) & (c.sr_n - 1);
        if (used as usize) + parts.len() > c.sr_n as usize - 1 {
            return false;
        }
        let mut wr = c.sr_wr;
        for (i, &(pa, n)) in parts.iter().enumerate() {
            let last = i + 1 == parts.len();
            let mut d = [0u8; 8];
            d[..4].copy_from_slice(&pa.to_le_bytes());
            d[4..6].copy_from_slice(&(n as u16).to_le_bytes());
            let flags: u16 = 0xFFFC | if last { 0 } else { 1 }; // transfer id = -1 (리눅스 BMI 와 같음), gather
            d[6..8].copy_from_slice(&flags.to_le_bytes());
            self.bus.dma_write(c.sr + wr as usize * 8, &d);
            wr = (wr + 1) & (c.sr_n - 1);
        }
        self.bus.fence();
        self.ce[id].sr_wr = wr;
        self.ce_wr(id, CE_SR_WR, wr);
        true
    }

    /// 소스 링이 다 빌 때까지 기다림: 0 성공, -1 시간 초과, -2 칩 응답 없음
    fn ce_send_wait(&mut self, id: usize, ms: u32) -> i32 {
        let t0 = self.bus.ms();
        loop {
            let ri = self.ce_rd(id, CE_SRRI);
            if ri == 0xFFFF_FFFF {
                return -2;
            }
            let c = self.ce[id];
            if (ri & (c.sr_n - 1)) == c.sr_wr {
                self.ce[id].sr_sw = c.sr_wr;
                return 0;
            }
            if self.since(t0) > ms {
                return -1;
            }
            self.bus.delay_us(20);
        }
    }

    /// 추적(리눅스 첫 probe)과 같은 순서: CE 마다 링 레지스터를 0 으로, 그다음 CE 마다 인터럽트 허용 0
    fn ce_deinit_all(&mut self) {
        for n in 0..8 {
            let b = a_ce_base(n);
            self.w(b + CE_SR_BA, 0);
            self.w(b + CE_SR_SIZE, 0);
            let _ = self.r(b + CE_CTRL1);
            self.w(b + CE_CTRL1, 0);
            let _ = self.r(b + CE_SRC_WM);
            self.w(b + CE_SRC_WM, 0);
            self.w(b + CE_DR_BA, 0);
            self.w(b + CE_DR_SIZE, 0);
            let _ = self.r(b + CE_DST_WM);
            self.w(b + CE_DST_WM, 0);
        }
        for n in 0..8 {
            let b = a_ce_base(n);
            let _ = self.r(b + CE_HOST_IE);
            self.w(b + CE_HOST_IE, 0);
            let _ = self.r(b + CE_MISC_IE);
            self.w(b + CE_MISC_IE, 0);
            let _ = self.r(b + CE_HOST_IE);
            self.w(b + CE_HOST_IE, 0);
        }
    }

    fn irq_disable(&mut self) {
        self.w(A_SOC_CORE + 0x08, 0);
        self.w(A_SOC_CORE + 0x14, 0x0007_FC00);
        let _ = self.r(A_SOC_CORE + 0x08);
        let v = self.r(A_SOC_CORE);
        self.w(A_SOC_CORE, v & !0x800); // CORE_CTRL_PCIE_REG_31 끄기
    }

    /// 호스트 속성표(리눅스 `pci_host_ce_config_wlan`, CE5 덮어쓴 뒤)로 CE 링을 올린다
    fn ce_init_pipes(&mut self) -> Option<()> {
        self.dmaoff = 0;
        for (i, c) in self.ce.iter_mut().enumerate() {
            *c = Ce { base: a_ce_base(i as u32), ..Ce::default() };
        }
        self.ce_init_src(0, 16, 256)?; // CE0: 호스트→타깃 HTC 제어, BMI
        self.ce_init_dst(1, 512, 2048, 64)?; // CE1: 타깃→호스트 HTC 제어·HTT·BMI 응답
        self.ce_init_dst(2, 128, 2048, 32)?; // CE2: 타깃→호스트 WMI
        self.ce_init_src(3, 32, 2048)?; // CE3: 호스트→타깃 WMI
        self.ce_init_src(4, 8192, 256)?; // CE4: 호스트→타깃 HTT
        self.ce_init_src(7, 2, 2048)?; // CE7: 진단(타깃 메모리 읽기·쓰기)
        self.ce_init_dst(7, 2, 16, 1)?;
        Some(())
    }

    // ------------------------------------------------------------ 칩 켜기·리셋
    fn wake(&mut self) -> bool {
        self.w(A_SOC_WAKE, 1);
        for t in 0..700u32 {
            let v = self.r(A_RTC_STATE);
            if v & 7 == 3 {
                return true;
            }
            let d = (5 * (t + 1)).min(50);
            self.bus.delay_us(d);
        }
        false
    }

    /// 타깃 초기화 대기: 0 성공, -1 시간 초과, -2 이벤트(펌웨어 오류 알림)
    fn wait_target_init(&mut self, ms: u32) -> i32 {
        let t0 = self.bus.ms();
        loop {
            let v = self.r(A_FW_IND);
            if v == 0xFFFF_FFFF {
                self.delay_ms(10);
            } else if v & FW_IND_EVENT_PENDING != 0 {
                return -2;
            } else if v & FW_IND_INITIALIZED != 0 {
                return 0;
            } else {
                self.delay_ms(10);
            }
            if self.since(t0) >= ms {
                return -1;
            }
        }
    }

    fn soc_set(&mut self, off: u32, set: u32, clr: u32) {
        let v = self.r(A_RTC_SOC + off);
        self.w(A_RTC_SOC + off, (v | set) & !clr);
    }

    /// 콜드·웜 리셋 (`chip_reset`): 0 성공, -1 부트 ROM 신호 없음(계속 가볼 수 있음), -2 칩 응답 없음, -3 DMA 부족
    fn chip_reset(&mut self) -> i32 {
        // 콜드 리셋 (pci_cold_reset)
        let v = self.r(A_GLOBAL_RESET);
        self.w(A_GLOBAL_RESET, v | 1);
        self.delay_ms(20);
        let v = self.r(A_GLOBAL_RESET);
        self.w(A_GLOBAL_RESET, v & !1);
        self.delay_ms(20);
        // 콜드 리셋 뒤 대기: UEFI 로 막 부팅해 칩이 부팅된 적 없으면 FW_IND 가 0 인 채라 기다려도 2 가 안 나온다 — 기록만 하고 계속(웜 리셋에서 ROM 준비 신호가 나옴)
        let r = self.wait_target_init(300);
        let fi = self.r(A_FW_IND);
        dnote!(self.bus, "ATH.cold_reset res={} fwind={:#010x}", if r == 0 { "ok" } else { "wait_timeout(continue)" }, fi);
        if fi == 0xFFFF_FFFF {
            return -2;
        }
        // 웜 리셋 (pci_warm_reset): irq 끄기 → CPU 리셋 → 파이프 → 대기 → LF 타이머 끄기 → CE 리셋 → CPU 리셋 → 파이프 → 대기
        self.irq_disable();
        self.w(A_FW_IND, 0);
        self.soc_set(0x00, 0x40, 0);
        if self.ce_init_pipes().is_none() {
            return -3;
        }
        let r = self.wait_target_init(3000);
        let fi = self.r(A_FW_IND);
        dnote!(self.bus, "ATH.warm_reset step=1 res={} fwind={:#010x}", if r == 0 { "ok" } else { "wait_timeout(continue)" }, fi);
        self.soc_set(0x50, 0, 0x4);
        self.soc_set(0x00, 0x1, 0);
        self.delay_ms(10);
        self.soc_set(0x00, 0, 0x1);
        self.w(A_FW_IND, 0);
        self.soc_set(0x00, 0x40, 0);
        if self.ce_init_pipes().is_none() {
            return -3;
        }
        let mut r = self.wait_target_init(3000);
        let fi = self.r(A_FW_IND);
        dnote!(self.bus, "ATH.warm_reset res={} fwind={:#010x}", if r == 0 { "ok" } else { "fail" }, fi);
        if r != 0 {
            // 구제책: 타깃 CPU 깨우기(리눅스는 BMI 직전에 하는 것) 뒤 다시 기다림
            let v = self.r(A_CORE_CTRL);
            self.w(A_CORE_CTRL, v | 0x2000);
            r = self.wait_target_init(500);
            dnote!(self.bus, "ATH.rescue wake_cpu res={}", if r == 0 { "ok" } else { "fail" });
        }
        if r == 0 { 0 } else { -1 }
    }

    /// 능력 목록에서 `id` 의 오프셋 (없으면 0)
    fn cap_find(&mut self, id: u32) -> u32 {
        if self.bus.cfg_read(4) & 0x0010_0000 == 0 {
            return 0;
        }
        let mut p = self.bus.cfg_read(0x34) & 0xFC;
        for _ in 0..24 {
            if p < 0x40 {
                break;
            }
            let h = self.bus.cfg_read(p);
            if h & 0xFF == id {
                return p;
            }
            p = (h >> 8) & 0xFC;
        }
        0
    }

    /// 리눅스는 칩 리셋 직전에 MSI 를 켠다. 실제 인터럽트는 받지 않으므로 MSI 주소는 DMA 영역 끝의 빈 곳(일반 메모리 쓰기)으로 둔다
    fn msi_enable(&mut self) {
        let c = self.cap_find(0x05);
        if c == 0 {
            dnote!(self.bus, "ATH.msi res=fail why=no_cap");
            return;
        }
        let d0 = self.bus.cfg_read(c);
        let mc = d0 >> 16;
        let is64 = (mc >> 7) & 1 != 0;
        let end = self.bus.dma_size().saturating_sub(64);
        let addr = self.pa(end);
        self.bus.cfg_write(c + 4, addr);
        if is64 {
            self.bus.cfg_write(c + 8, 0);
            self.bus.cfg_write(c + 0xC, 0);
        } else {
            self.bus.cfg_write(c + 8, 0);
        }
        self.bus.cfg_write(c, (d0 & 0xFFFF) | (((mc & !0x70) | 1) << 16)); // MME=0(벡터 1개), Enable=1
        let cmd = self.bus.cfg_read(4);
        self.bus.cfg_write(4, (cmd & 0xFFFF) | 0x0406); // MEM + BM + INTx Disable
        dnote!(self.bus, "ATH.msi res=ok cap={} addr={:#x}", c, addr);
    }

    // ------------------------------------------------------------ Lenovo ideapad 무선 스위치(EC)
    // 이 노트북은 EC 가 Wi-Fi 무선(RF)을 껐다 켠다. BIOS 기본은 꺼짐이라 칩은 부팅돼도 스캔이 채널을 못 돈다(8.7.62 까지 증상).
    // 프로토콜(DSDT VPC0.VPCW/VPCR): EC RAM VCMD(0x00)=명령, VDAT(0x01)=데이터, EC 가 VCMD 를 0 으로 지우면 끝. ACPI EC 포트: 명령 0x66 / 데이터 0x62, 읽기 0x80·쓰기 0x81.
    fn ec_wait(&mut self, obf: bool) -> bool {
        for _ in 0..200_000u32 {
            let st = self.bus.inb(0x66);
            if if obf { st & 1 != 0 } else { st & 2 == 0 } {
                return true;
            }
            self.bus.delay_us(1);
        }
        false
    }
    fn ec_rd(&mut self, a: u8) -> Option<u8> {
        if !self.ec_wait(false) {
            return None;
        }
        self.bus.outb(0x66, 0x80);
        if !self.ec_wait(false) {
            return None;
        }
        self.bus.outb(0x62, a);
        if !self.ec_wait(true) {
            return None;
        }
        Some(self.bus.inb(0x62))
    }
    fn ec_wr(&mut self, a: u8, v: u8) -> bool {
        if !self.ec_wait(false) {
            return false;
        }
        self.bus.outb(0x66, 0x81);
        if !self.ec_wait(false) {
            return false;
        }
        self.bus.outb(0x62, a);
        if !self.ec_wait(false) {
            return false;
        }
        self.bus.outb(0x62, v);
        self.ec_wait(false)
    }
    fn vpc_done(&mut self) -> bool {
        let t0 = self.bus.ms();
        while self.since(t0) < 500 {
            match self.ec_rd(0x00) {
                None => return false,
                Some(0) => return true,
                _ => self.bus.delay_us(200),
            }
        }
        false
    }
    fn vpc_read(&mut self, cmd: u8) -> Option<u8> {
        if !self.ec_wr(0x00, cmd) || !self.vpc_done() {
            return None;
        }
        self.ec_rd(0x01)
    }
    fn vpc_write(&mut self, cmd: u8, data: u8) -> bool {
        self.ec_wr(0x01, data) && self.ec_wr(0x00, cmd) && self.vpc_done() // 데이터 먼저, 명령 나중 (리눅스 write_ec_cmd 와 같은 순서)
    }
    fn vpc_write_alt(&mut self, cmd: u8, data: u8) -> bool {
        self.ec_wr(0x00, cmd) && self.ec_wr(0x01, data) && self.vpc_done() // 반대 순서: 데이터 먼저 순서가 안 먹을 때만
    }
    /// 리눅스 `ideapad_laptop`: W_RF(0x24)=1 (무선 전체 켜기) 뒤 rfkill 해제 W_WIFI(0x15)=1. EC RAM 0xA3 의 OSTY 를 6(Windows 2015)으로.
    fn ec_wifi_on(&mut self) {
        if let Some(v) = self.ec_rd(0xA3)
            && v & 7 != 6
        {
            let _ = self.ec_wr(0xA3, (v & !7) | 6);
            self.delay_ms(50);
        }
        let rf = self.vpc_read(0x23);
        let wf = self.vpc_read(0x14);
        if rf != Some(1) && !self.vpc_write(0x24, 1) {
            let _ = self.vpc_write_alt(0x24, 1);
        }
        if wf != Some(1) && !self.vpc_write(0x15, 1) {
            let _ = self.vpc_write_alt(0x15, 1);
        }
        self.delay_ms(300);
        let (a, b) = (self.vpc_read(0x23), self.vpc_read(0x14));
        dnote!(self.bus, "ATH.ec wifi_on rf={:?} wifi={:?}", a, b);
        let _ = (a, b);
    }

    // ------------------------------------------------------------ 진단 CE(CE7): 타깃 메모리 읽기·쓰기 (BMI 앞의 초기 설정에만 쓴다)
    // CE 주소 = ((CORE_CTRL & 0x7FF) << 21) | 0x100000 | (주소 & 0xFFFFF) — 리눅스 추적에서 매 접근마다 0x3A000 을 읽는 것이 이것
    fn targ_to_ce(&mut self, a: u32) -> u32 {
        ((self.r(A_CORE_CTRL) & 0x7FF) << 21) | 0x0010_0000 | (a & 0xF_FFFF)
    }

    fn diag_xfer(&mut self, dst_pa: u32, src_pa: u32, n: u32) -> i32 {
        let c = self.ce[7];
        let mut d = [0u8; 8];
        d[..4].copy_from_slice(&dst_pa.to_le_bytes());
        self.bus.dma_write(c.dr + c.dr_wr as usize * 8, &d);
        self.bus.fence();
        let dwr = (c.dr_wr + 1) & (c.dr_n - 1);
        self.ce[7].dr_wr = dwr;
        self.ce_wr(7, CE_DST_WR, dwr); // 목적지 먼저(리눅스 추적: DST_WR 다음 SR_WR)
        let mut s = [0u8; 8];
        s[..4].copy_from_slice(&src_pa.to_le_bytes());
        s[4..6].copy_from_slice(&(n as u16).to_le_bytes());
        self.bus.dma_write(c.sr + c.sr_wr as usize * 8, &s);
        self.bus.fence();
        let swr = (c.sr_wr + 1) & (c.sr_n - 1);
        self.ce[7].sr_wr = swr;
        self.ce_wr(7, CE_SR_WR, swr);
        let t0 = self.bus.ms();
        loop {
            let sri = self.ce_rd(7, CE_SRRI);
            if sri == 0xFFFF_FFFF {
                return -2;
            }
            let c = self.ce[7];
            let mut dd = [0u8; 8];
            self.bus.dma_read(c.dr + c.dr_sw as usize * 8, &mut dd);
            let nb = u32::from(u16::from_le_bytes([dd[4], dd[5]]));
            if (sri & (c.sr_n - 1)) == c.sr_wr && nb != 0 {
                break;
            }
            if self.since(t0) > 2000 {
                return -1;
            }
            self.bus.delay_us(20);
        }
        let c = self.ce[7];
        let mut dd = [0u8; 8];
        self.bus.dma_read(c.dr + c.dr_sw as usize * 8, &mut dd);
        let ok = u32::from(u16::from_le_bytes([dd[4], dd[5]])) == n;
        dd[4] = 0;
        dd[5] = 0;
        self.bus.dma_write(c.dr + c.dr_sw as usize * 8, &dd);
        self.ce[7].sr_sw = c.sr_wr;
        self.ce[7].dr_sw = (c.dr_sw + 1) & (c.dr_n - 1);
        if ok { 0 } else { -3 }
    }

    fn diag_read32(&mut self, addr: u32) -> Result<u32, i32> {
        self.bus.dma_write(self.diag, &0xDEAD_BEEFu32.to_le_bytes());
        let (dp, sp) = (self.pa(self.diag), self.targ_to_ce(addr));
        let r = self.diag_xfer(dp, sp, 4);
        if r != 0 {
            return Err(r);
        }
        self.bus.fence();
        let mut b = [0u8; 4];
        self.bus.dma_read(self.diag, &mut b);
        Ok(u32::from_le_bytes(b))
    }

    fn diag_write_mem(&mut self, addr: u32, d: &[u8]) -> i32 {
        let mut off = 0;
        while off < d.len() {
            let n = (d.len() - off).min(256);
            self.bus.dma_write(self.diag, &d[off..off + n]);
            self.bus.fence();
            let (dp, sp) = (self.targ_to_ce(addr + off as u32), self.pa(self.diag));
            let r = self.diag_xfer(dp, sp, n as u32);
            if r != 0 {
                return r;
            }
            off += n;
        }
        0
    }

    fn diag_write32(&mut self, addr: u32, v: u32) -> i32 {
        self.diag_write_mem(addr, &v.to_le_bytes())
    }

    // ------------------------------------------------------------ BMI (CE0 로 보내고 CE1 로 받음)
    /// 명령은 `self.btx[..txlen]` 에 만들어 둔다. 응답이 있으면 `rxlen>0` — `self.brx` 에 복사됨. 0 성공, 음수 실패.
    fn bmi_xfer(&mut self, txlen: usize, rxlen: usize) -> i32 {
        let tb = self.btx;
        self.bus.dma_write(self.bmitx, &tb[..txlen]);
        self.bus.fence();
        let pa = self.pa(self.bmitx);
        if !self.ce_send(0, &[(pa, txlen as u32)]) {
            return -1;
        }
        let r = self.ce_send_wait(0, 3000);
        if r != 0 {
            return -10 + r;
        }
        if rxlen == 0 {
            return 0;
        }
        let t0 = self.bus.ms();
        let (off, n) = loop {
            if let Some(x) = self.ce_recv(1) {
                break x;
            }
            if self.since(t0) > 3000 {
                return -3;
            }
            self.bus.delay_us(20);
        };
        if (n as usize) < rxlen {
            self.ce_recv_done(1);
            return -4;
        }
        let mut tmp = [0u8; 272];
        self.bus.dma_read(off, &mut tmp[..rxlen]);
        self.brx[..rxlen].copy_from_slice(&tmp[..rxlen]);
        self.ce_recv_done(1);
        0
    }

    fn bmi_get_target_info(&mut self) -> Result<(u32, u32), i32> {
        put32(&mut self.btx, BMI_GET_TARGET_INFO);
        let r = self.bmi_xfer(4, 12);
        if r != 0 {
            return Err(r);
        }
        Ok((le32(&self.brx[4..]), le32(&self.brx[8..])))
    }

    fn bmi_read_mem(&mut self, mut addr: u32, out: &mut [u8]) -> i32 {
        let mut o = 0;
        while o < out.len() {
            let n = (out.len() - o).min(256);
            put32(&mut self.btx, BMI_READ_MEMORY);
            put32(&mut self.btx[4..], addr);
            put32(&mut self.btx[8..], n as u32);
            let r = self.bmi_xfer(12, n);
            if r != 0 {
                return r;
            }
            out[o..o + n].copy_from_slice(&self.brx[..n]);
            addr += n as u32;
            o += n;
        }
        0
    }

    fn bmi_read32(&mut self, addr: u32) -> Result<u32, i32> {
        let mut b = [0u8; 4];
        let r = self.bmi_read_mem(addr, &mut b);
        if r != 0 { Err(r) } else { Ok(u32::from_le_bytes(b)) }
    }

    fn bmi_write_mem(&mut self, mut addr: u32, d: &[u8]) -> i32 {
        let mut o = 0;
        while o < d.len() {
            let n = (d.len() - o).min(244); // BMI_MAX_DATA_SIZE(256) - 헤더 12
            let padded = (n + 3) & !3;
            put32(&mut self.btx, BMI_WRITE_MEMORY);
            put32(&mut self.btx[4..], addr);
            put32(&mut self.btx[8..], padded as u32);
            for i in 0..padded {
                self.btx[12 + i] = if i < n { d[o + i] } else { 0 };
            }
            let r = self.bmi_xfer(12 + padded, 0);
            if r != 0 {
                return r;
            }
            addr += n as u32;
            o += n;
        }
        0
    }

    fn bmi_write32(&mut self, addr: u32, v: u32) -> i32 {
        self.bmi_write_mem(addr, &v.to_le_bytes())
    }

    fn bmi_read_soc(&mut self, addr: u32) -> Result<u32, i32> {
        put32(&mut self.btx, BMI_READ_SOC_REGISTER);
        put32(&mut self.btx[4..], addr);
        let r = self.bmi_xfer(8, 4);
        if r != 0 { Err(r) } else { Ok(le32(&self.brx)) }
    }

    fn bmi_write_soc(&mut self, addr: u32, v: u32) -> i32 {
        put32(&mut self.btx, BMI_WRITE_SOC_REGISTER);
        put32(&mut self.btx[4..], addr);
        put32(&mut self.btx[8..], v);
        self.bmi_xfer(12, 0)
    }

    fn bmi_lz_start(&mut self, addr: u32) -> i32 {
        put32(&mut self.btx, BMI_LZ_STREAM_START);
        put32(&mut self.btx[4..], addr);
        self.bmi_xfer(8, 0)
    }

    /// `bmi_fast_download`: 4 바이트 단위 머리 + 꼬리
    fn bmi_fast_download(&mut self, addr: u32, d: &[u8]) -> i32 {
        let head = d.len() & !3;
        let tail = d.len() - head;
        let r = self.bmi_lz_start(addr);
        if r != 0 {
            return r;
        }
        let mut o = 0;
        while o < head {
            let n = (head - o).min(248); // BMI_MAX_DATA_SIZE(256) - 헤더 8, 4 의 배수
            put32(&mut self.btx, BMI_LZ_DATA);
            put32(&mut self.btx[4..], n as u32);
            self.btx[8..8 + n].copy_from_slice(&d[o..o + n]);
            let r = self.bmi_xfer(8 + n, 0);
            if r != 0 {
                return r;
            }
            o += n;
        }
        if tail != 0 {
            put32(&mut self.btx, BMI_LZ_DATA);
            put32(&mut self.btx[4..], 4);
            for i in 0..4 {
                self.btx[8 + i] = if i < tail { d[head + i] } else { 0 };
            }
            let r = self.bmi_xfer(12, 0);
            if r != 0 {
                return r;
            }
        }
        self.bmi_lz_start(0) // 타깃 캐시 비우기
    }

    fn bmi_execute(&mut self, addr: u32, param: u32) -> Result<u32, i32> {
        put32(&mut self.btx, BMI_EXECUTE);
        put32(&mut self.btx[4..], addr);
        put32(&mut self.btx[8..], param);
        let r = self.bmi_xfer(12, 4);
        if r != 0 { Err(r) } else { Ok(le32(&self.brx)) }
    }

    fn bmi_done(&mut self) -> i32 {
        put32(&mut self.btx, BMI_DONE);
        self.bmi_xfer(4, 0)
    }

    /// `hw.c ath10k_hw_qca6174_enable_pll_clock` — 펌웨어 올리기를 빠르게 하는 클럭 설정. 0 성공, 음수 = 실패한 줄 번호
    fn enable_pll(&mut self) -> i32 {
        // (div, rnfrac, settle, refdiv, outdiv)
        const CLK: [(u32, u32, u32, u32, u32); 8] = [
            (0x0e, 0x2aaa8, 2400, 0, 1),
            (0x24, 0x2aaa8, 960, 0, 1),
            (0x1d, 0x15551, 1200, 0, 1),
            (0x1b, 0x4ec4, 1300, 0, 1),
            (0x12, 0x34b49, 1870, 0, 1),
            (0x12, 0x15551, 1920, 0, 1),
            (0x12, 0x26665, 2000, 0, 1),
            (0x1b, 0x4ec4, 2600, 0, 1),
        ];
        macro_rules! t {
            ($e:expr, $n:expr) => {
                match $e {
                    Ok(v) => v,
                    Err(_) => return $n,
                }
            };
        }
        macro_rules! z {
            ($e:expr, $n:expr) => {
                if $e != 0 {
                    return $n;
                }
            };
        }
        let v = t!(self.bmi_read_soc(A_RTC_SOC | 0x32C), -1); // EFUSE_OFFSET
        let sel = ((v >> 8) & 7) as usize;
        let (div, rnfrac, settle, refdiv, outdiv) = CLK[sel];
        dnote!(self.bus, "ATH.pll xtal_sel={}", sel);
        let v = t!(self.bmi_read_soc(A_RTC_SOC | 0x2F4), -3); // BB_PLL_CONFIG
        let v = (v & !(0x0003_FFFF | 0x001C_0000)) | (rnfrac & 0x3FFFF) | ((outdiv & 7) << 18);
        z!(self.bmi_write_soc(A_RTC_SOC | 0x2F4, v), -3);
        let v = t!(self.bmi_read_soc(A_WMAC | 0x18), -4); // WLAN_PLL_SETTLE
        let v = (v & !0x7FF) | (settle & 0x7FF);
        z!(self.bmi_write_soc(A_WMAC | 0x18, v), -4);
        let v = t!(self.bmi_read_soc(A_RTC_SOC | 0x114), -5); // SOC_CORE_CLK_CTRL
        z!(self.bmi_write_soc(A_RTC_SOC | 0x114, (v & !7) | 1), -5);
        z!(self.bmi_write32(0x0040_4028, 1), -6); // core_clk_div_address
        let v = t!(self.bmi_read_soc(A_WMAC | 0x14), -7); // WLAN_PLL_CONTROL
        z!(self.bmi_write_soc(A_WMAC | 0x14, v | (refdiv << 10) | div | (1 << 18)), -7); // REFDIV, DIV, NOPWD
        let mut v = 0;
        for _ in 0..100_000 {
            v = t!(self.bmi_read_soc(A_WMAC | 0x244), -8);
            if v & 0x20 == 0 {
                break;
            }
            self.bus.delay_us(10);
        }
        if v & 0x20 != 0 {
            return -8;
        }
        let mut v = t!(self.bmi_read_soc(A_WMAC | 0x14), -9);
        z!(self.bmi_write_soc(A_WMAC | 0x14, v & !0x10000), -9); // PLL_BYPASS 해제
        for _ in 0..100_000 {
            v = t!(self.bmi_read_soc(A_WMAC | 0x244), -10);
            if v & 0x20 == 0 {
                break;
            }
            self.bus.delay_us(10);
        }
        if v & 0x20 != 0 {
            return -10;
        }
        let v = t!(self.bmi_read_soc(A_RTC_SOC | 0x20), -11); // SOC_CPU_CLOCK
        z!(self.bmi_write_soc(A_RTC_SOC | 0x20, (v & !3) | 1), -11);
        let v = t!(self.bmi_read_soc(A_WMAC | 0x14), -12);
        z!(self.bmi_write_soc(A_WMAC | 0x14, v & !0x40000), -12); // NOPWD 끄기
        z!(self.bmi_write32(0x0040_4020, 1), -13); // cpu_pll_init_address
        z!(self.bmi_write32(0x0040_4024, 176_000_000), -14); // cpu_speed_address
        0
    }

    // ------------------------------------------------------------ HTC
    /// HTC 프레임 하나를 `ce_id` 로 보낸다(프레임은 공유 송신 버퍼에 만든다). 0 성공
    fn htc_send(&mut self, ce_id: usize, eid: i32, payload: &[u8], credit_flow: bool) -> i32 {
        let n = payload.len();
        let mut h = [0u8; 8];
        h[0] = eid as u8;
        h[1] = if credit_flow { HTC_FLAG_NEED_CREDIT_UPDATE } else { 0 };
        h[2..4].copy_from_slice(&(n as u16).to_le_bytes());
        h[5] = self.seq[(eid & 7) as usize];
        self.seq[(eid & 7) as usize] = self.seq[(eid & 7) as usize].wrapping_add(1);
        self.bus.dma_write(self.txbuf, &h);
        self.bus.dma_write(self.txbuf + 8, payload);
        self.bus.fence();
        let pa = self.pa(self.txbuf);
        if !self.ce_send(ce_id, &[(pa, 8 + n as u32)]) {
            return -1;
        }
        self.ce_send_wait(ce_id, 1000)
    }

    /// 트레일러(크레딧 보고)를 읽어 WMI 크레딧에 더한다. 8.7.57 실기 원본 `01 04 00 01 02 01 F8 06`: 레코드 머리 {id=1, len=4} + 보고 {eid, credits} 2 바이트씩.
    fn htc_trailer(&mut self, t: &[u8]) {
        let mut o = 0;
        while o + 2 <= t.len() {
            let (id, l) = (t[o], usize::from(t[o + 1]));
            if o + 2 + l > t.len() {
                break;
            }
            if id == 1 {
                let mut k = 0;
                while k + 2 <= l {
                    let (eid, n) = (t[o + 2 + k], t[o + 2 + k + 1]);
                    if i32::from(eid) == self.ep_wmi {
                        self.wmi_credits += i32::from(n);
                    }
                    k += 2;
                }
            }
            o += 2 + l;
        }
    }

    /// 한 CE 에서 HTC 프레임 하나를 받아 `self.rxs[..plen]` 에 페이로드를 둔다. (eid, plen) / `None` = 없음 / 형식 오류는 버리고 `Some((-1, 0))`
    fn htc_recv(&mut self, ce_id: usize) -> Option<(i32, usize)> {
        let (off, n) = self.ce_recv(ce_id)?;
        let n = n as usize;
        if !(8..=RXS).contains(&n) {
            self.ce_recv_done(ce_id);
            return Some((-1, 0));
        }
        let mut tmp = [0u8; RXS];
        self.bus.dma_read(off, &mut tmp[..n]);
        self.ce_recv_done(ce_id);
        let (eid, flags, len, tl) = (tmp[0], tmp[1], usize::from(u16::from_le_bytes([tmp[2], tmp[3]])), usize::from(tmp[4]));
        if len + 8 > n {
            return Some((-1, 0));
        }
        let tl = if flags & HTC_FLAG_TRAILER != 0 && tl <= len { tl } else { 0 };
        if tl > 0 {
            let tn = tl.min(32);
            let mut t = [0u8; 32];
            t[..tn].copy_from_slice(&tmp[8 + len - tl..8 + len - tl + tn]);
            self.htc_trailer(&t[..tn]);
        }
        let plen = len - tl;
        self.rxs[..plen].copy_from_slice(&tmp[8..8 + plen]);
        Some((i32::from(eid), plen))
    }

    /// EP0(CE1)에서 `want` 메시지를 기다려 `self.ctrl` 에 복사 (시간 제한 `ms`)
    fn htc_wait_ctrl_msg(&mut self, ms: u32, want: u16) -> bool {
        let t0 = self.bus.ms();
        while self.since(t0) < ms {
            match self.htc_recv(1) {
                None => self.bus.delay_us(50),
                Some((eid, pn)) => {
                    if eid == HTC_EP0 && pn >= 2 && u16::from_le_bytes([self.rxs[0], self.rxs[1]]) == want {
                        let n = pn.min(self.ctrl.len());
                        self.ctrl[..n].copy_from_slice(&self.rxs[..n]);
                        self.ctrl_len = n;
                        return true;
                    }
                }
            }
        }
        false
    }

    fn htc_connect(&mut self, svc: u16, flags: u16) -> Result<i32, i32> {
        let mut m = [0u8; 8];
        m[0] = HTC_MSG_CONNECT;
        m[2..4].copy_from_slice(&svc.to_le_bytes());
        m[4..6].copy_from_slice(&flags.to_le_bytes());
        if self.htc_send(0, HTC_EP0, &m, false) != 0 {
            return Err(-1);
        }
        if !self.htc_wait_ctrl_msg(1500, HTC_MSG_CONNECT_RESP) {
            return Err(-2);
        }
        if self.ctrl_len < 8 {
            return Err(-3);
        }
        let (rsvc, status, eid) = (u16::from_le_bytes([self.ctrl[2], self.ctrl[3]]), self.ctrl[4], self.ctrl[5]);
        dnote!(self.bus, "ATH.htc_connect svc={:#06x} resp_svc={:#06x} status={} eid={}", svc, rsvc, status, eid);
        let _ = rsvc;
        if status != 0 || eid >= 9 {
            return Err(-4);
        }
        Ok(i32::from(eid))
    }

    // ------------------------------------------------------------ WMI-TLV
    fn tlv_hdr(&mut self, tag: u32, len: usize) {
        let o = self.wmin;
        self.wmibuf[o..o + 2].copy_from_slice(&(len as u16).to_le_bytes());
        self.wmibuf[o + 2..o + 4].copy_from_slice(&(tag as u16).to_le_bytes());
        self.wmin += 4;
    }
    fn wmi_begin(&mut self, cmd: u32) {
        put32(&mut self.wmibuf, cmd);
        self.wmin = 4;
    }
    fn wmi_u32(&mut self, v: u32) {
        let o = self.wmin;
        put32(&mut self.wmibuf[o..], v);
        self.wmin += 4;
    }
    fn wmi_fill(&mut self, v: u8, n: usize) {
        let o = self.wmin;
        self.wmibuf[o..o + n].fill(v);
        self.wmin += n;
    }
    /// 만들어 둔 명령 길이(시험·로그용)
    pub fn wmi_len(&self) -> usize {
        self.wmin
    }
    pub fn wmi_bytes(&self) -> &[u8] {
        &self.wmibuf[..self.wmin]
    }

    /// 만든 WMI 명령을 보낸다. 크레딧이 없으면 이벤트를 받으며 기다린다(켜는 동안 3 초, 그 뒤 [`CREDIT_WAIT_MS`]). 0 성공, -9 크레딧 없음.
    /// 켠 뒤에 안 기다리면 키 둘을 넣은 바로 다음 명령(peer 인증)이 못 나간다 — 2026-12-08 실기: IP 못 받음
    fn wmi_send(&mut self) -> i32 {
        let cmd = le32(&self.wmibuf);
        let buf = self.wmibuf;
        let n = self.wmin;
        if self.wmi_credits <= 0 {
            let max = if self.blocking { 3000 } else { CREDIT_WAIT_MS };
            let t0 = self.bus.ms();
            while self.wmi_credits <= 0 && self.since(t0) < max {
                self.wmi_poll();
                self.bus.delay_us(100);
            }
            if self.wmi_credits <= 0 {
                dnote!(self.bus, "ATH.wmi_send res=fail why=no_credit cmd={:#06x}", cmd);
                return -9;
            }
        }
        let r = self.htc_send(3, self.ep_wmi, &buf[..n], true);
        if r == 0 {
            self.wmi_credits -= 1;
        }
        dnote!(self.bus, "ATH.wmi_send cmd={:#06x} res={} credits_left={}", cmd, if r == 0 { "ok" } else { "fail" }, self.wmi_credits);
        let _ = cmd;
        r
    }

    /// 펌웨어가 알린 기능 표에 `id` 가 있나. 표는 비트를 차례로 늘어놓은 것이 아니다 (리눅스 ath10k `wmi.h` 의 `WMI_SERVICE_IS_ENABLED`·`WMI_EXT_SERVICE_IS_ENABLED`):
    /// 길이(바이트)보다 작은 번호는 32 비트 낱말마다 **아래 4 비트**만, 그 이상은 낱말마다 **위 28 비트**를 쓴다.
    /// (QCA9377 펌웨어는 관리 프레임 WMI 보내기(76)를 알리지 않는다 — 2026-12-08 실기 기록. 그래서 [`Self::mgmt_send`] 가 HTT 로 보낸다)
    fn svc_has(&self, id: u32) -> bool {
        let len = self.svc_n as u32;
        let (word, bit) = if id < len { (id / 4, id % 4) } else { ((id - len) / 28, (id - len) % 28 + 4) };
        let o = word as usize * 4;
        o + 4 <= self.svc_n && le32(&self.svc_bmap[o..]) >> bit & 1 != 0
    }

    /// WMI 초기화 (wmi-tlv.c gen_init) — 자원 설정은 리눅스 값 그대로 (44개 항목 = 176바이트)
    fn wmi_init(&mut self) -> i32 {
        let mut cid = [0u32; 8];
        let mut cptr = [0u32; 8];
        let mut csz = [0u32; 8];
        let mut nch = 0usize;
        for i in 0..self.nmr {
            let m = self.mr[i];
            let mut units = m.units;
            if m.info & 4 != 0 || m.info & 2 != 0 {
                units = 33 + 1;
            } else if m.info & 1 != 0 {
                units = 4 + 1;
            }
            let size = units * ((m.unit + 3) & !3);
            dnote!(self.bus, "ATH.mem_req id={} unit={} info={} units={} bytes={}", m.id, m.unit, m.info, units, size);
            if size == 0 {
                continue;
            }
            let Some(p) = self.dalloc(size as usize, 16) else {
                dnote!(self.bus, "ATH.mem_req res=fail why=dma_full");
                return -5;
            };
            cid[nch] = m.id;
            cptr[nch] = self.pa(p);
            csz[nch] = size;
            nch += 1;
        }
        self.wmi_begin(WMI_INIT_CMDID);
        self.tlv_hdr(TAG_STRUCT_INIT_CMD, 28);
        for v in [0x0100_0000u32, 53, 0x5F41_4351, 0x0000_4C4D, 0, 0] {
            self.wmi_u32(v); // abi: ver0, ver1, ns0..ns3
        }
        self.wmi_u32(nch as u32); // num_host_mem_chunks
        self.tlv_hdr(TAG_STRUCT_RESOURCE_CONFIG, 176);
        let reorder = if self.svc_has(0x41) { 4u32 } else { 0 }; // WMI_SERVICE_RX_FULL_REORDER
        let cfg: [u32; 44] = [
            4, 33, reorder, reorder, 2, 66, 0x10, 7, 7, // num_vdevs, num_peers, offload_peers, offload_reorder_bufs, peer_keys, tids, ast_skid, tx_chain, rx_chain
            0x64, 0x64, 0x64, 0x28, // rx_timeout_pri[4]
            1, // rx_decap_mode = NATIVE_WIFI
            4, 4, 4, 8, // scan_max_pending_reqs, bmiss_offload_max_vdev, roam_offload_max_vdev, roam_offload_max_ap_profiles
            0, 0, 0, // num_mcast_groups, num_mcast_table_elems, mcast2ucast_mode
            0x400, 0x20, 0, 0, 0, 0, // tx_dbg_log_size, num_wds_entries, dma_burst_size, mac_aggr_delim, rx_skip_defrag..., vow_config
            2, 1056, 2, // gtk_offload_max_vdev, num_msdu_desc (1024+32), max_frag_entries
            1, 0x20, 2, 5, 22, 6, 0, 1, 1, // tdls_vdevs, tdls_conn_table, beacon_tx_offload_max_vdev, mcast_filter, wow_filters, keep_alive_pattern, size, tdls_sleep, tdls_buffer
            0, 0, 0, 0, 0x200, // wmi_send_separate, ocb_vdevs, ocb_channels, ocb_schedules, host_capab (MGMT_BUNDLE_TX_COMPL = BIT 9)
        ];
        for v in cfg {
            self.wmi_u32(v);
        }
        self.tlv_hdr(TAG_ARRAY_STRUCT, nch * 20);
        for i in 0..nch {
            self.tlv_hdr(0x4C, 16);
            self.wmi_u32(cid[i]); // WLAN_HOST_MEMORY_CHUNK: req_id, ptr, size, ptr_high
            self.wmi_u32(cptr[i]);
            self.wmi_u32(csz[i]);
            self.wmi_u32(0);
        }
        self.wmi_send()
    }

    fn wmi_set_regdomain(&mut self, rd: u32, rd2g: u32, rd5g: u32, ctl2g: u32, ctl5g: u32) -> i32 {
        self.wmi_begin(WMI_PDEV_SET_REGDOMAIN_CMDID);
        self.tlv_hdr(TAG_STRUCT_PDEV_SET_REGDOMAIN, 24);
        for v in [rd, rd2g, rd5g, ctl2g, ctl5g, 0] {
            self.wmi_u32(v); // 끝: DFS 지역(0 = 미지정) — 리눅스 명령 길이 32
        }
        self.wmi_send()
    }

    /// 채널 한 개: {mhz, band_center_freq1, band_center_freq2, flags(하위 1 바이트 = 모드), reg_info_1, reg_info_2} 6 워드.
    /// 모드: 2.4GHz = 11NG_HT20(5), 5GHz = 11NA_HT20(4). 플래그: ALLOW_HT(1<<10), 수동(1<<7), DFS(1<<9). 전력 단위 0.5 dBm: 20 dBm = 40
    fn wmi_scan_chan_list(&mut self) -> i32 {
        const F24: [u16; 13] = [2412, 2417, 2422, 2427, 2432, 2437, 2442, 2447, 2452, 2457, 2462, 2467, 2472];
        const F5: [u16; 25] = [5180, 5200, 5220, 5240, 5260, 5280, 5300, 5320, 5500, 5520, 5540, 5560, 5580, 5600, 5620, 5640, 5660, 5680, 5700, 5720, 5745, 5765, 5785, 5805, 5825];
        let n = F24.len() + F5.len();
        self.wmi_begin(WMI_SCAN_CHAN_LIST_CMDID);
        self.tlv_hdr(TAG_STRUCT_SCAN_CHAN_LIST, 4);
        self.wmi_u32(n as u32);
        self.tlv_hdr(TAG_ARRAY_STRUCT, n * 28);
        for i in 0..n {
            let is24 = i < F24.len();
            let fr = u32::from(if is24 { F24[i] } else { F5[i - F24.len()] });
            let mut flags = if is24 { 5u32 } else { 4 };
            flags |= 1 << 10; // ALLOW_HT
            if is24 && fr >= 2467 {
                flags |= 1 << 7; // 2.4GHz 12·13 채널은 수동(세계 공용)
            }
            if !is24 && (5260..=5720).contains(&fr) {
                flags |= (1 << 7) | (1 << 9); // 5GHz DFS 채널: 수동 + DFS
            }
            self.tlv_hdr(TAG_STRUCT_CHANNEL, 24);
            self.wmi_u32(fr);
            self.wmi_u32(fr);
            self.wmi_u32(0);
            self.wmi_u32(flags);
            self.wmi_u32((40 << 8) | (40 << 16)); // reg_info_1: 최소 0, 최대 20 dBm, 규제 20 dBm, 등급 0
            self.wmi_u32(0);
        }
        self.wmi_send()
    }

    fn wmi_vdev_create(&mut self, id: u32) -> i32 {
        self.wmi_begin(WMI_VDEV_CREATE_CMDID);
        self.tlv_hdr(TAG_STRUCT_VDEV_CREATE, 20);
        self.wmi_u32(id);
        self.wmi_u32(2); // type=STA
        self.wmi_u32(0); // subtype=NONE
        self.wmi_fill(0, 8);
        let (o, m) = (self.wmin - 8, self.mac);
        self.wmibuf[o..o + 6].copy_from_slice(&m);
        self.wmi_send()
    }

    fn wmi_vdev_delete(&mut self, id: u32) -> i32 {
        self.wmi_begin(WMI_VDEV_DELETE_CMDID);
        self.tlv_hdr(TAG_STRUCT_VDEV_DELETE, 4);
        self.wmi_u32(id);
        self.wmi_send()
    }

    fn wmi_echo(&mut self, v: u32) -> i32 {
        self.wmi_begin(WMI_ECHO_CMDID);
        self.tlv_hdr(TAG_STRUCT_ECHO, 4);
        self.wmi_u32(v);
        self.wmi_send()
    }

    fn wmi_pdev_set_param(&mut self, param: u32, val: u32) -> i32 {
        self.wmi_begin(WMI_PDEV_SET_PARAM_CMDID);
        self.tlv_hdr(TAG_STRUCT_PDEV_SET_PARAM, 12);
        self.wmi_u32(0);
        self.wmi_u32(param);
        self.wmi_u32(val);
        self.wmi_send()
    }

    #[allow(clippy::too_many_arguments)]
    fn wmi_start_scan(&mut self, vdev: u32, ctrl_flags: u32, freqs: &[u16], nssid: u32, dwell_active: u32, dwell_passive: u32, sid: u32) -> i32 {
        self.wmi_begin(WMI_START_SCAN_CMDID);
        self.tlv_hdr(TAG_STRUCT_START_SCAN, 21 * 4 + 16); // common(15) + burst·nch·nssid·nbssid·ie_len·probes(6) = 21 워드 + mac(8)+mask(8)
        self.wmi_u32(0xA000 | (sid * 2)); // scan_id (PREFIX|번호)
        self.wmi_u32(0xA000 | (sid * 2 + 1)); // scan_req_id
        self.wmi_u32(vdev);
        self.wmi_u32(1); // scan_priority LOW
        self.wmi_u32(1 | 2 | 4 | 8 | 0x100 | 0x10); // notify: STARTED|COMPLETED|BSS_CHANNEL|FOREIGN_CHANNEL|FOREIGN_CHANNEL_EXIT|DEQUEUED
        self.wmi_u32(dwell_active);
        self.wmi_u32(dwell_passive);
        self.wmi_u32(50); // min_rest
        self.wmi_u32(500); // max_rest
        self.wmi_u32(0); // repeat_probe
        self.wmi_u32(0); // probe_spacing
        self.wmi_u32(0); // idle
        self.wmi_u32(20000); // max_scan_time
        self.wmi_u32(5); // probe_delay
        self.wmi_u32(ctrl_flags); // scan_ctrl_flags
        self.wmi_u32(0); // burst_duration_ms
        self.wmi_u32(freqs.len() as u32); // num_channels
        self.wmi_u32(nssid); // num_ssids
        self.wmi_u32(1); // num_bssids (리눅스 순서)
        self.wmi_u32(0); // ie_len
        self.wmi_u32(3); // num_probes
        self.wmi_fill(0, 16); // mac_addr, mac_mask
        self.tlv_hdr(TAG_ARRAY_UINT32, freqs.len() * 4);
        for &f in freqs {
            self.wmi_u32(u32::from(f));
        }
        self.tlv_hdr(TAG_ARRAY_FIXED_STRUCT, 36 * nssid as usize); // ssid nssid 개 (길이 0 = 와일드카드)
        for _ in 0..nssid {
            self.wmi_u32(0);
            self.wmi_fill(0, 32);
        }
        self.tlv_hdr(TAG_ARRAY_FIXED_STRUCT, 8); // bssid 1개 (ff:ff:..)
        self.wmi_fill(0xFF, 8);
        self.tlv_hdr(TAG_ARRAY_BYTE, 0);
        self.wmi_send()
    }

    // 접속 명령 (8.7.70)
    /// `wmi_tlv_op_gen_vdev_start`: 시작 TLV 72 + 채널 24 + 빈 배열 = 명령 길이 112
    fn wmi_vdev_start(&mut self, vdev: u32, freq: u32) -> i32 {
        let is24 = freq < 3000;
        self.wmi_begin(WMI_VDEV_START_CMDID);
        self.tlv_hdr(TAG_STRUCT_VDEV_START, 72);
        for _ in 0..5 {
            self.wmi_u32(0); // vdev_id(아래서 덮음), requestor_id, bcn_intval, dtim_period, flags
        }
        let o = self.wmin - 20;
        put32(&mut self.wmibuf[o..], vdev);
        self.wmi_fill(0, 36); // ssid {길이, 32 바이트} — 스테이션은 비움
        for _ in 0..4 {
            self.wmi_u32(0); // bcn_tx_rate, bcn_tx_power, num_noa_descr, disable_hw_ack
        }
        self.tlv_hdr(TAG_STRUCT_CHANNEL, 24);
        self.wmi_u32(freq);
        self.wmi_u32(freq);
        self.wmi_u32(0);
        self.wmi_u32((if is24 { 5 } else { 4 }) | (1 << 10)); // 모드 HT20, ALLOW_HT
        self.wmi_u32((40 << 8) | (40 << 16));
        self.wmi_u32(0);
        self.tlv_hdr(TAG_ARRAY_STRUCT, 0);
        self.wmi_send()
    }

    /// 명령 길이 4 + 4 + 16 = 24
    fn wmi_peer_create(&mut self, vdev: u32, addr: &[u8; 6]) -> i32 {
        self.wmi_begin(WMI_PEER_CREATE_CMDID);
        self.tlv_hdr(TAG_STRUCT_PEER_CREATE, 16);
        self.wmi_u32(vdev);
        self.wmi_fill(0, 8);
        let o = self.wmin - 8;
        self.wmibuf[o..o + 6].copy_from_slice(addr);
        self.wmi_u32(0); // peer_type = DEFAULT
        self.wmi_send()
    }

    /// 관리 프레임 보내기(WMI_SERVICE_MGMT_TX_WMI): TLV 28 바이트 {vdev, desc_id, chanfreq, paddr(8), frame_len, buf_len} + 앞 64 바이트(4 배수로 올림)를 바이트 배열로.
    /// 전체 프레임은 paddr 의 DMA 버퍼에서 칩이 읽음. 명령 길이를 돌려준다(보내지는 않음).
    fn wmi_mgmt_tx_build(&mut self, vdev: u32, fr: &[u8], desc_id: u32, dmaaddr: u32) -> usize {
        let n = fr.len();
        let bl = ((n.min(64)) + 3) & !3;
        self.wmi_begin(WMI_MGMT_TX_SEND_CMDID);
        self.tlv_hdr(TAG_STRUCT_MGMT_TX, 28);
        for v in [vdev, desc_id, 0, dmaaddr, 0, n as u32, bl as u32] {
            self.wmi_u32(v);
        }
        self.tlv_hdr(TAG_ARRAY_BYTE, bl);
        let o = self.wmin;
        for i in 0..bl {
            self.wmibuf[o + i] = if i < n { fr[i] } else { 0 };
        }
        self.wmin += bl;
        self.wmin
    }

    fn wmi_mgmt_tx(&mut self, vdev: u32, fr: &[u8]) -> i32 {
        const BYTES: usize = 512;
        if self.mgmt_bufs == 0 || fr.len() > BYTES {
            dnote!(self.bus, "ATH.mgmt_tx res=fail why=dma");
            return -2;
        }
        let slot = self.mgmt_next;
        self.mgmt_next = (slot + 1) % 8;
        let off = self.mgmt_bufs + slot * BYTES;
        self.bus.dma_write(off, fr);
        self.bus.fence();
        let pa = self.pa(off);
        self.wmi_mgmt_tx_build(vdev, fr, slot as u32, pa);
        self.wmi_send()
    }

    // ------------------------------------------------------------ WMI 이벤트
    fn wmi_event(&mut self, p: &[u8]) {
        if p.len() < 4 {
            return;
        }
        let id = le32(p);
        let b = &p[4..];
        if id == WMI_SERVICE_READY_EV {
            self.svc_ready = true;
            let mut fw_build = 0;
            if let Some((o, l)) = tlv_find(b, TAG_STRUCT_SERVICE_READY, 0)
                && l >= 4
            {
                fw_build = le32(&b[o..]);
            }
            self.svc_n = 0;
            if let Some((o, l)) = tlv_find(b, TAG_ARRAY_UINT32, 0) {
                self.svc_n = l.min(self.svc_bmap.len());
                let n = self.svc_n;
                self.svc_bmap[..n].copy_from_slice(&b[o..o + n]);
            }
            self.nmr = 0;
            if let Some((ao, al)) = tlv_find(b, TAG_ARRAY_STRUCT, 0) {
                let ar = &b[ao..ao + al];
                let mut o = 0;
                while o + 4 <= ar.len() && self.nmr < 8 {
                    let el = usize::from(ar[o]) | usize::from(ar[o + 1]) << 8;
                    o += 4;
                    if o + el > ar.len() || el < 16 {
                        break;
                    }
                    self.mr[self.nmr] = MemReq { id: le32(&ar[o..]), unit: le32(&ar[o + 4..]), info: le32(&ar[o + 8..]), units: le32(&ar[o + 12..]) };
                    self.nmr += 1;
                    o += el;
                }
            }
            dnote!(self.bus, "ATH.service_ready fw_build={:#010x} svc_bytes={} mem_reqs={}", fw_build, self.svc_n, self.nmr);
            for (i, w) in self.svc_bmap[..self.svc_n].as_chunks::<16>().0.iter().enumerate() {
                dnote!(self.bus, "ATH.svc_map {} {:08x} {:08x} {:08x} {:08x}", i * 4, le32(w), le32(&w[4..]), le32(&w[8..]), le32(&w[12..]));
                let _ = (i, w);
            }
            let _ = fw_build;
        } else if id == WMI_READY_EV {
            if let Some((o, l)) = tlv_find(b, TAG_STRUCT_READY, 0)
                && l >= 36
            {
                self.mac.copy_from_slice(&b[o + 24..o + 30]);
                dnote!(self.bus, "ATH.ready mac={:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x} status={}", self.mac[0], self.mac[1], self.mac[2], self.mac[3], self.mac[4], self.mac[5], le32(&b[o + 32..]));
            } else {
                dnote!(self.bus, "ATH.ready res=fail why=short");
            }
            self.wmi_ready = true;
        } else if id == WMI_SCAN_EV {
            if let Some((o, l)) = tlv_find(b, TAG_STRUCT_SCAN_EVENT, 0)
                && l >= 24
            {
                let (ty, reason) = (le32(&b[o..]), le32(&b[o + 4..]));
                dnote!(self.bus, "ATH.scan_event type={:#x} reason={:#x} freq={}", ty, reason, le32(&b[o + 8..]));
                let _ = reason;
                if ty & 1 != 0 {
                    self.scan_started = true;
                }
                if ty & 2 != 0 || ty & 0x40 != 0 {
                    self.scan_done = true; // COMPLETED · START_FAILED
                }
            }
        } else if id == 0x5001 || id == 0x7006 || id == 0x6001 {
            // vdev 시작 응답 · 관리 프레임 보내기 완료 · 연결 끊김 통지
            if id == 0x5001 {
                self.vdev_resp = true;
            }
            if id == 0x7006 {
                self.txc_got = true;
            }
            dnote!(self.bus, "ATH.wmi_ev id={:#06x} n={}", id, p.len());
        } else if id == WMI_MGMT_RX_EV {
            let h = tlv_find(b, TAG_STRUCT_MGMT_RX_HDR, 0);
            let f = tlv_find(b, TAG_ARRAY_BYTE, 0);
            if let (Some((ho, hl)), Some((fo, fl))) = (h, f)
                && hl >= 24
            {
                let (chan, snr, blen) = (le32(&b[ho..]), le32(&b[ho + 4..]), le32(&b[ho + 16..]) as usize);
                let blen = blen.min(fl);
                let frame = &b[fo..fo + blen];
                if self.conn_active {
                    self.conn_rx(frame);
                }
                if let Some(ap) = dot11::parse_beacon(frame, chan, snr as i32 - 95) {
                    // 대략적인 dBm (SNR - 95)
                    self.aps.add(&ap);
                }
            }
        }
    }

    /// 접속 단계: 목표 공유기가 우리에게 보낸 인증·결합 응답·연결 끊김 프레임
    fn conn_rx(&mut self, f: &[u8]) {
        if f.len() < 24 {
            return;
        }
        if f[4..10] != self.mac || f[10..16] != self.tgt.bssid {
            return;
        }
        let fc0 = f[0];
        if fc0 != self.cx_want && fc0 != 0xC0 && fc0 != 0xA0 {
            return;
        }
        self.cx_len = f.len().min(self.cx_buf.len());
        let n = self.cx_len;
        self.cx_buf[..n].copy_from_slice(&f[..n]);
        dnote!(self.bus, "ATH.conn_rx fc0={:#04x} len={}", fc0, f.len());
        self.cx_got = true;
    }

    /// WMI(CE2)와 HTC 제어(CE1) 수신 처리: 처리한 개수
    fn wmi_poll(&mut self) -> usize {
        let mut cnt = 0;
        while let Some((eid, pn)) = self.htc_recv(2) {
            if eid == self.ep_wmi && eid >= 0 {
                let tmp = self.rxs;
                self.wmi_event(&tmp[..pn]);
            }
            cnt += 1;
        }
        while let Some((eid, pn)) = self.htc_recv(1) {
            // CE1: HTC 제어·HTT
            if eid >= 0 && eid == self.ep_htt && self.ep_htt > 0 {
                let tmp = self.rxs;
                self.htt_event(&tmp[..pn]);
            }
            cnt += 1;
        }
        cnt
    }

    fn wait_event(&mut self, ms: u32, f: impl Fn(&Self) -> bool) -> bool {
        let t0 = self.bus.ms();
        while self.since(t0) < ms {
            self.wmi_poll();
            if f(self) {
                return true;
            }
            self.bus.delay_us(100);
        }
        false
    }

    // ------------------------------------------------------------ HTT (8.7.69 — 리눅스 ath10k_htt_setup: 버전 요청 → 버전 응답 → rx ring 설정 → 집합(aggr) 설정)
    fn htt_build_rx_ring_cfg(m: &mut [u8], shadow_paddr: u32, ring_paddr: u32, fw_idx: u32) -> usize {
        let mut o = 0;
        m[o] = HTT_H2T_RX_RING_CFG;
        m[o + 1] = 1;
        m[o + 2] = 0;
        m[o + 3] = 0; // msg_type, num_rings=1, rsvd0
        o += 4;
        put32(&mut m[o..], shadow_paddr);
        put32(&mut m[o + 4..], ring_paddr);
        o += 8;
        m[o..o + 2].copy_from_slice(&(HTT_RING_SIZE as u16).to_le_bytes()); // rx_ring_len
        m[o + 2..o + 4].copy_from_slice(&(HTT_RX_BUF_SZ as u16).to_le_bytes()); // rx_ring_bufsize
        m[o + 4] = 0xFF;
        m[o + 5] = 0xFF; // flags: 전부
        m[o + 6..o + 8].copy_from_slice(&(fw_idx as u16).to_le_bytes()); // fw_idx_init_val
        o += 8;
        // mac80211_hdr, msdu_payload, ppdu_start, ppdu_end, mpdu_start, mpdu_end, msdu_start, msdu_end, rx_attention, frag_info
        const OFF: [u16; 10] = [59, 75, 21, 31, 3, 20, 6, 10, 1, 2];
        for v in OFF {
            m[o..o + 2].copy_from_slice(&v.to_le_bytes());
            o += 2;
        }
        o // 40
    }

    fn htt_setup(&mut self) -> i32 {
        let Some(ring) = self.dalloc(HTT_RING_SIZE as usize * 4, 8) else { return -1 };
        let Some(alloc) = self.dalloc(4, 8) else { return -1 };
        let Some(bufs) = self.dalloc((HTT_RING_FILL * HTT_RX_BUF_SZ) as usize, 8) else {
            dnote!(self.bus, "ATH.htt res=fail why=dma_buf");
            return -2;
        };
        self.htt_ring = ring;
        self.htt_alloc = alloc;
        self.htt_rxbufs = bufs;
        for i in 0..HTT_RING_FILL {
            let pa = self.pa(bufs + (i * HTT_RX_BUF_SZ) as usize);
            self.bus.dma_write(ring + i as usize * 4, &pa.to_le_bytes());
        }
        self.bus.fence();
        self.htt_alloc_idx = HTT_RING_FILL;
        self.bus.dma_write(alloc, &HTT_RING_FILL.to_le_bytes());
        self.bus.fence();
        dnote!(self.bus, "ATH.htt_ring size={} fill={} dma_used={}", HTT_RING_SIZE, HTT_RING_FILL, self.dmaoff);
        self.htt_ver_ok = false;
        let m = [HTT_H2T_VERSION_REQ, 0, 0, 0];
        if self.htc_send(4, self.ep_htt, &m, false) != 0 {
            dnote!(self.bus, "ATH.htt_ver_req res=fail");
            return -3;
        }
        if !self.wait_event(3000, |s| s.htt_ver_ok) {
            dnote!(self.bus, "ATH.htt_ver_req res=fail why=timeout");
            return -4;
        }
        let mut m = [0u8; 48];
        let (sp, rp) = (self.pa(alloc), self.pa(ring));
        let n = Self::htt_build_rx_ring_cfg(&mut m, sp, rp, self.htt_alloc_idx);
        if self.htc_send(4, self.ep_htt, &m[..n], false) != 0 {
            dnote!(self.bus, "ATH.htt_rx_ring_cfg res=fail");
            return -5;
        }
        dnote!(self.bus, "ATH.htt_rx_ring_cfg res=ok len={}", n);
        self.delay_ms(50);
        self.wmi_poll();
        let m = [HTT_H2T_AGGR_CFG, 64, 3]; // 집합 상한: A-MPDU 64, A-MSDU 3 (리눅스 기본)
        if self.htc_send(4, self.ep_htt, &m, false) != 0 {
            dnote!(self.bus, "ATH.htt_aggr_cfg res=fail");
            return -6;
        }
        dnote!(self.bus, "ATH.htt_aggr_cfg res=ok");
        self.delay_ms(50);
        self.wmi_poll();
        0
    }

    fn htt_event(&mut self, pl: &[u8]) {
        if pl.is_empty() {
            return;
        }
        match pl[0] {
            HTT_T2H_VERSION_CONF if pl.len() >= 3 => {
                self.htt_ver_ok = true;
                dnote!(self.bus, "ATH.htt_ver_conf major={} minor={}", pl[2], pl[1]);
            }
            HTT_T2H_PEER_MAP if pl.len() >= 10 => {
                // vdev_id(1) peer_id(2) addr(6) — 기록용
                let pid = u16::from_le_bytes([pl[2], pl[3]]);
                dnote!(self.bus, "ATH.htt_peer_map peer_id={} vdev={}", pid, pl[1]);
            }
            HTT_T2H_RX_IN_ORD_PADDR_IND => self.htt_rx_in_order(pl),
            t => {
                if t == HTT_T2H_TX_COMPL && pl.len() >= 3 {
                    self.tx_pending = self.tx_pending.saturating_sub(u32::from(pl[2]));
                } else if t == HTT_T2H_MGMT_TX_COMPL {
                    self.tx_pending = self.tx_pending.saturating_sub(1);
                }
                // 연결 뒤에는 보내기 완료가 프레임마다 오므로 앞의 것만 적는다
                if self.htt_ev_logged < 24 {
                    self.htt_ev_logged += 1;
                    let b = |i: usize| pl.get(i).copied().unwrap_or(0);
                    dnote!(self.bus, "ATH.htt_ev type={} n={} b={:02x} {:02x} {:02x} {:02x} {:02x}", t, pl.len(), b(1), b(2), b(3), b(4), b(5));
                    let _ = (t, b);
                }
            }
        }
    }

    // ============================================================ 새로 쓴 부분 (C 에 없음 — 실기로만 확인 가능)
    /// 수신(순서 보장 모드): `msg(1) info(1) peer_id(2) vdev(1) rsvd(1) msdu_count(2)` + 항목 `{paddr(4) len(2) fw_desc(1) offload(1)}`.
    /// 버퍼 맨 앞 [`HTT_RX_DESC_BYTES`] 바이트가 수신 서술자이고 그 뒤가 네이티브 와이파이 프레임(802.11 머리 + LLC)이라고 보고 이더넷으로 바꿔 쌓는다.
    fn htt_rx_in_order(&mut self, pl: &[u8]) {
        if pl.len() < 8 {
            return;
        }
        let cnt = usize::from(u16::from_le_bytes([pl[6], pl[7]]));
        for i in 0..cnt.min(16) {
            let o = 8 + i * 8;
            if o + 8 > pl.len() {
                break;
            }
            let pa = le32(&pl[o..]);
            let len = usize::from(u16::from_le_bytes([pl[o + 4], pl[o + 5]]));
            let off = self.off_of(pa);
            if self.htt_rxbufs == 0 || off < self.htt_rxbufs || off >= self.htt_rxbufs + (HTT_RING_FILL * HTT_RX_BUF_SZ) as usize {
                continue;
            }
            let n = len.min(HTT_RX_BUF_SZ as usize - HTT_RX_DESC_BYTES);
            let mut fr = [0u8; 1600];
            let n = n.min(fr.len());
            self.bus.dma_read(off + HTT_RX_DESC_BYTES, &mut fr[..n]);
            self.rx_count += 1;
            if n >= 34 && self.rx_logged < 12 {
                self.rx_logged += 1;
                dnote!(self.bus, "ATH.rx len={} fc={:02x}{:02x} at24={:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}", n, fr[0], fr[1], fr[24], fr[25], fr[26], fr[27], fr[28], fr[29], fr[30], fr[31], fr[32], fr[33]);
            }
            if n >= 24 {
                let mut eth = [0u8; FRAME];
                let el = dot11::data_to_eth(&fr[..n], &mut eth);
                if el > 0 {
                    self.rxq_push(&eth[..el]);
                }
            }
            // 같은 버퍼를 링에 다시 올린다
            let idx = (self.htt_alloc_idx & (HTT_RING_SIZE - 1)) as usize;
            self.bus.dma_write(self.htt_ring + idx * 4, &pa.to_le_bytes());
            self.htt_alloc_idx = self.htt_alloc_idx.wrapping_add(1);
        }
        self.bus.fence();
        let v = self.htt_alloc_idx & (HTT_RING_SIZE - 1);
        self.bus.dma_write(self.htt_alloc, &v.to_le_bytes());
    }

    fn rxq_push(&mut self, eth: &[u8]) {
        let next = (self.rxq_head + 1) % RXQ;
        if next == self.rxq_tail {
            self.drops += 1; // 가득이면 새로 온 것을 버림
            return;
        }
        let n = eth.len().min(FRAME);
        self.rxq[self.rxq_head][..n].copy_from_slice(&eth[..n]);
        self.rxq_len[self.rxq_head] = n as u16;
        self.rxq_head = next;
    }

    /// 데이터(이더넷 프레임) 보내기: 네이티브 와이파이로 바꿔 HTT TX_FRM 으로
    fn htt_tx(&mut self, eth: &[u8]) -> bool {
        if eth.len() < 14 {
            return false;
        }
        let mut fr = [0u8; 1600];
        let n = dot11::eth_to_data(eth, &self.tgt.bssid, &mut fr);
        if n == 0 {
            return false;
        }
        let eapol = n >= 32 && fr[30] == 0x88 && fr[31] == 0x8E;
        let flags0 = 0x01 /* MAC_HDR_PRESENT */ | if eapol { 0x04 /* NO_ENCRYPT */ } else { 0 };
        self.htt_frame(&fr[..n], HTT_TXMODE_NWIFI, flags0, 16 /* 비QoS */)
    }

    /// HTT TX_FRM 하나 (리눅스 `ath10k_htt_tx_32`). 복사 엔진에는 명령 머리와 프레임 **앞쪽만** 보내고, 전체는 칩이 `frags_paddr` 에서 DMA 로 읽는다.
    /// 명령: `msg_type(1) flags0(1) flags1(2) len(2) id(2) frags_paddr(4) peerid(2) freq(2)` = 16 바이트.
    /// 관리 프레임은 `frags_paddr` 가 프레임 자체, 그 밖은 {주소, 길이} 조각표를 가리킨다.
    fn htt_frame(&mut self, fr: &[u8], txmode: u8, flags0: u8, tid: u16) -> bool {
        let n = fr.len();
        if self.tx_slots == 0 || self.ep_htt < 0 || n == 0 || n > TXSLOT_BYTES - TX_BODY {
            return false;
        }
        let slot = self.tx_next;
        self.tx_next = (slot + 1) % TXSLOTS;
        let base = self.tx_slots + slot * TXSLOT_BYTES;
        // 배치: [0..8) HTC 머리, [8..24) HTT 명령, [32..48) 조각표, [64..) 프레임 전체
        let prefetch = (n.min(HTT_PREFETCH) + 3) & !3;
        let tbl_off = base + 32;
        let body_off = base + TX_BODY;
        let fp = self.pa(body_off);
        let mut cmd = [0u8; 16];
        cmd[0] = HTT_H2T_TX_FRM;
        cmd[1] = flags0 | (txmode << 5);
        let flags1: u16 = (1 << 11) /* POSTPONED */ | (tid << 6); // vdev 0
        cmd[2..4].copy_from_slice(&flags1.to_le_bytes());
        cmd[4..6].copy_from_slice(&(n as u16).to_le_bytes());
        cmd[6..8].copy_from_slice(&(slot as u16).to_le_bytes());
        let frags = if txmode == HTT_TXMODE_MGMT { fp } else { self.pa(tbl_off) };
        cmd[8..12].copy_from_slice(&frags.to_le_bytes());
        cmd[12..14].copy_from_slice(&0xFFFFu16.to_le_bytes()); // HTT_INVALID_PEERID, 주파수 0
        let mut hdr = [0u8; 8];
        hdr[0] = self.ep_htt as u8;
        hdr[2..4].copy_from_slice(&((16 + prefetch) as u16).to_le_bytes());
        hdr[5] = self.seq[(self.ep_htt & 7) as usize];
        self.seq[(self.ep_htt & 7) as usize] = hdr[5].wrapping_add(1);
        self.bus.dma_write(base, &hdr);
        self.bus.dma_write(base + 8, &cmd);
        let mut tbl = [0u8; 16];
        tbl[..4].copy_from_slice(&fp.to_le_bytes());
        tbl[4..8].copy_from_slice(&(n as u32).to_le_bytes());
        self.bus.dma_write(tbl_off, &tbl);
        if prefetch > n {
            self.bus.dma_write(body_off + n, &[0u8; 4][..prefetch - n]);
        }
        self.bus.dma_write(body_off, fr);
        self.bus.fence();
        let p0 = self.pa(base);
        let ok = self.ce_send(4, &[(p0, 24), (fp, prefetch as u32)]);
        if ok {
            self.tx_count += 1;
            self.tx_pending = self.tx_pending.saturating_add(1);
        } else {
            self.drops += 1;
        }
        ok
    }

    /// 관리 프레임(인증·결합) 보내기: 펌웨어가 WMI 보내기를 알리면 그 길, 아니면 HTT (리눅스 `ath10k_mac_tx_h_get_txpath` — QCA9377 은 HTT)
    fn mgmt_send(&mut self, fr: &[u8]) -> bool {
        if self.svc_has(WMI_SERVICE_MGMT_TX_WMI) {
            return self.wmi_mgmt_tx(0, fr) == 0;
        }
        let ok = self.htt_frame(fr, HTT_TXMODE_MGMT, 0x01 | 0x04, 17 /* 관리 */);
        dnote!(self.bus, "ATH.mgmt_tx path=htt fc={:#04x} len={} res={}", fr[0], fr.len(), if ok { "ok" } else { "fail" });
        ok
    }

    /// 칩에 결합 정보를 알린다 (리눅스 `struct wmi_tlv_peer_assoc_cmd` 와 `wmi_tlv_op_gen_peer_assoc`): **mac(8) 이 맨 앞**, 이어서 vdev, new_assoc, assoc_id, flags, caps,
    /// listen_intval, ht_caps, max_mpdu, mpdu_density, rate_caps, nss, vht_caps, phy_mode, ht_info[2], num_legacy_rates, num_ht_rates. 뒤에 legacy 속도·HT 속도·VHT 속도 집합.
    fn wmi_peer_assoc(&mut self, vdev: u32, addr: &[u8; 6], aid: u32, cap: u16, is24: bool) -> i32 {
        const LEG24: [u8; 12] = [2, 4, 11, 22, 12, 18, 24, 36, 48, 72, 96, 108];
        const LEG5: [u8; 8] = [12, 18, 24, 36, 48, 72, 96, 108];
        let leg: &[u8] = if is24 { &LEG24 } else { &LEG5 };
        self.wmi_begin(WMI_PEER_ASSOC_CMDID);
        self.tlv_hdr(TAG_STRUCT_PEER_ASSOC, 8 + 4 * 17);
        self.wmi_fill(0, 8);
        let o = self.wmin - 8;
        self.wmibuf[o..o + 6].copy_from_slice(addr);
        let flags = WMI_PEER_FLAG_AUTH | WMI_PEER_FLAG_NEED_PTK_4_WAY;
        for v in [vdev, 1, aid, flags, u32::from(cap), 10, 0, 0, 0, 0, 1, 0, peer_phy(is24), 0, 0, leg.len() as u32, 0] {
            self.wmi_u32(v);
        }
        self.tlv_hdr(TAG_ARRAY_BYTE, (leg.len() + 3) & !3);
        let o = self.wmin;
        self.wmibuf[o..o + ((leg.len() + 3) & !3)].fill(0);
        self.wmibuf[o..o + leg.len()].copy_from_slice(leg);
        self.wmin += (leg.len() + 3) & !3;
        self.tlv_hdr(TAG_ARRAY_BYTE, 0); // HT 속도 없음
        self.tlv_hdr(TAG_STRUCT_VHT_RATE_SET, 16);
        self.wmi_fill(0, 16);
        self.wmi_send()
    }

    fn wmi_vdev_up(&mut self, vdev: u32, aid: u32, bssid: &[u8; 6]) -> i32 {
        self.wmi_begin(WMI_VDEV_UP_CMDID);
        self.tlv_hdr(TAG_STRUCT_VDEV_UP, 16);
        self.wmi_u32(vdev);
        self.wmi_u32(aid);
        self.wmi_fill(0, 8);
        let o = self.wmin - 8;
        self.wmibuf[o..o + 6].copy_from_slice(bssid);
        self.wmi_send()
    }

    fn wmi_vdev_down(&mut self, vdev: u32) -> i32 {
        self.wmi_begin(WMI_VDEV_DOWN_CMDID);
        self.tlv_hdr(TAG_STRUCT_VDEV_DOWN, 4);
        self.wmi_u32(vdev);
        self.wmi_send()
    }

    /// peer 값 하나 바꾸기 (리눅스 `wmi_tlv_op_gen_peer_set_param`): vdev, mac(8), 번호, 값
    fn wmi_peer_set_param(&mut self, vdev: u32, addr: &[u8; 6], id: u32, value: u32) -> i32 {
        self.wmi_begin(WMI_PEER_SET_PARAM_CMDID);
        self.tlv_hdr(TAG_STRUCT_PEER_SET_PARAM, 20);
        self.wmi_u32(vdev);
        self.wmi_fill(0, 8);
        let o = self.wmin - 8;
        self.wmibuf[o..o + 6].copy_from_slice(addr);
        self.wmi_u32(id);
        self.wmi_u32(value);
        self.wmi_send()
    }

    fn wmi_peer_delete(&mut self, vdev: u32, addr: &[u8; 6]) -> i32 {
        self.wmi_begin(WMI_PEER_DELETE_CMDID);
        self.tlv_hdr(TAG_STRUCT_PEER_DELETE, 12);
        self.wmi_u32(vdev);
        self.wmi_fill(0, 8);
        let o = self.wmin - 8;
        self.wmibuf[o..o + 6].copy_from_slice(addr);
        self.wmi_send()
    }

    /// 키 넣기 (리눅스 `struct wmi_vdev_install_key_cmd`, 고정 92 바이트): vdev, **mac(8)**, 번호, flags(짝 0 · 그룹 1), 암호 종류(TKIP 2 · CCMP 4),
    /// 순번 셋(8 씩)과 WAPI 순번 둘(16 씩), 키 길이, 보내기·받기 MIC 길이. 스테이션의 그룹 키도 mac 은 **공유기(BSSID)** 다
    fn wmi_install_key(&mut self, vdev: u32, k: &KeyInfo) -> i32 {
        self.wmi_begin(WMI_VDEV_INSTALL_KEY_CMDID);
        let kl = usize::from(k.len);
        self.tlv_hdr(TAG_STRUCT_VDEV_INSTALL_KEY, 92);
        self.wmi_u32(vdev);
        let peer = if k.pairwise { k.peer } else { self.tgt.bssid };
        self.wmi_fill(0, 8);
        let o = self.wmin - 8;
        self.wmibuf[o..o + 6].copy_from_slice(&peer);
        for v in [u32::from(k.idx), u32::from(!k.pairwise), if k.cipher_ccmp { 4 } else { 2 }] {
            self.wmi_u32(v);
        }
        self.wmi_fill(0, 24 + 32);
        let mic = if k.cipher_ccmp { 0 } else { 8 };
        for v in [kl as u32, mic, mic] {
            self.wmi_u32(v);
        }
        let padded = (kl + 3) & !3;
        self.tlv_hdr(TAG_ARRAY_BYTE, padded);
        let o = self.wmin;
        self.wmibuf[o..o + padded].fill(0);
        self.wmibuf[o..o + kl].copy_from_slice(&k.key[..kl]);
        self.wmin += padded;
        self.wmi_send()
    }

    // ------------------------------------------------------------ 켜기 (한 번에, 몇 초)
    /// 칩을 켠다: 성공하면 `state()` 가 `Ready`, 실패하면 `Failed(단계 번호)` 이고 칩은 꺼진다(깨우기 해제). 몇 초 걸린다(리셋 대기·펌웨어 올리기 — C 와 같음).
    pub fn start(&mut self) -> DevState {
        self.t_start = self.bus.ms();
        self.state = DevState::Starting;
        self.aps.clear();
        let r = self.start_inner();
        match r {
            Ok(()) => {
                self.state = DevState::Ready;
                self.blocking = false;
                self.stage("done", true);
            }
            Err(Fail::At(c)) => {
                self.stage("stop", false);
                dnote!(self.bus, "ATH.stop at={}", c);
                // 칩 끄기: 깨우기 해제(실패해도 emu 는 계속)
                self.w(A_SOC_WAKE, 0);
                self.state = DevState::Failed(c);
            }
        }
        self.state
    }

    /// 켜기가 끝났음을 버스에 알린다(`Bus::detach`)
    pub fn bus_detach(&mut self) {
        self.bus.detach();
    }

    /// 칩을 끈다: 콜드 리셋 비트를 켜 두어 DMA 를 멈추고 깨우기를 푼다. 몇 번 불러도 된다.
    pub fn power_off(&mut self) {
        let v = self.r(A_GLOBAL_RESET);
        self.w(A_GLOBAL_RESET, v | 1);
        self.w(A_SOC_WAKE, 0);
        self.state = DevState::Off;
    }

    /// 버스를 되돌려 받는다(칩을 다 쓴 뒤 DMA 영역 등을 풀 때)
    pub fn into_bus(self) -> B {
        self.bus
    }

    fn fail(&mut self, code: i32, what: &str) -> Fail {
        let ms = self.bus.ms().wrapping_sub(self.t_start);
        dnote!(self.bus, "ATH.{} res=fail ms={}", what, ms);
        let _ = (what, ms);
        Fail::At(code)
    }

    fn start_inner(&mut self) -> Result<(), Fail> {
        // PCI 찾기는 부른 쪽이 했다(그 장치의 설정 공간이 `Bus` 의 cfg_*)
        let id = self.bus.cfg_read(0);
        let sub = self.bus.cfg_read(0x2C);
        let rev = self.bus.cfg_read(8) & 0xFF;
        dnote!(self.bus, "ATH.find id={:#010x} sub={:#010x} rev={}", id, sub, rev);
        let _ = rev;
        if sub == 0x0901_17AA {
            // 이 Lenovo 모듈일 때만 EC 무선 스위치를 켠다 — 기종 블록이 먼저 (했으면 같은 EC 를 또 기다리지 않음), 없으면 내장 방법
            match self.bus.board_wifi_on() {
                Some(_) => {}
                None => self.ec_wifi_on(),
            }
        }
        // PCI: D0, MEM+BM 켜기 (ASPM 은 BIOS 상태 그대로)
        let cmd = self.bus.cfg_read(4) & 0xFFFF;
        let pm = if self.bus.cfg_read(4) & 0x0010_0000 != 0 { self.cap_find(1) } else { 0 };
        if pm != 0 {
            let pc = self.bus.cfg_read(pm + 4);
            if pc & 3 != 0 {
                self.bus.cfg_write(pm + 4, pc & !0x8003);
                self.delay_ms(10);
            }
        }
        self.bus.cfg_write(4, cmd | 0x0006);
        self.delay_ms(10);
        if !self.wake() {
            return Err(self.fail(3, "wake"));
        }
        let (rtc, chip, fwi) = (self.r(A_RTC_STATE), self.r(A_RTC_SOC + 0xF0), self.r(A_FW_IND));
        dnote!(self.bus, "ATH.wake res=ok ms={} rtc={:#x} chip={:#010x} fwind={:#x}", self.bus.ms().wrapping_sub(self.t_start), rtc, chip, fwi);
        let _ = (rtc, chip, fwi);
        // QCA6174 집안(003E·0041)은 칩 판을 확인한다 — hw1.x/hw2.x 는 hw3.0 펌웨어로 켜지지 않는다. QCA9377 은 이 검사를 건너뛴다(옛 길 그대로).
        if is_qca6174(id >> 16) {
            if qca6174_hw_ok(chip) {
                dnote!(self.bus, "ATH.hw rev={} (QCA6174 hw3.x)", (chip >> 8) & 0xF);
            } else {
                dnote!(self.bus, "ATH.hw res=fail rev={} why=not_hw3 (QCA6174 hw1.x/hw2.x needs the hw2.1 firmware)", (chip >> 8) & 0xF);
                return Err(self.fail(21, "chip_rev"));
            }
        }
        // 리셋: ce_deinit → irq_disable → MSI → chip_reset (리눅스 순서)
        self.ce_deinit_all();
        self.irq_disable();
        self.msi_enable();
        let rr = self.chip_reset();
        if rr == -2 || rr == -3 {
            return Err(self.fail(4, "reset"));
        }
        if rr != 0 {
            dnote!(self.bus, "ATH.reset res=fail (no boot ROM ready signal; still trying BMI)");
        } else {
            self.stage("reset", true);
        }
        // BMI 준비
        self.bmitx = self.dalloc(2064, 16).ok_or(Fail::At(5))?;
        self.bmirx = self.dalloc(2064, 16).ok_or(Fail::At(5))?;
        self.txbuf = self.dalloc(2056, 16).ok_or(Fail::At(5))?;
        self.diag = self.dalloc(272, 64).ok_or(Fail::At(5))?;
        self.mgmt_bufs = self.dalloc(8 * 512, 16).ok_or(Fail::At(5))?;
        self.tx_slots = self.dalloc(TXSLOTS * TXSLOT_BYTES, 16).ok_or(Fail::At(5))?;
        // pci_init_config: 타깃 CE 설정·서비스 표·early alloc·EARLY_CFG_DONE 을 진단 CE 로, 타깃 CPU 를 깨우기 전에 쓴다.
        // 타깃은 이 EARLY_CFG_DONE 을 받아야 초기화를 진행해 BMI 를 시작한다.
        self.init_config()?;
        self.stage("init_config", true);
        self.ce_post_all(1);
        let v = self.r(A_CORE_CTRL);
        self.w(A_CORE_CTRL, v | 0x2000); // wake_target_cpu
        let (tv, tt) = match self.bmi_get_target_info() {
            Ok(x) => x,
            Err(e) => {
                let (fi, s0, s1, d1, d2) = (self.r(A_FW_IND), self.ce_rd(0, CE_SRRI), self.ce_rd(0, CE_SR_WR), self.ce_rd(1, CE_DRRI), self.ce_rd(1, CE_DST_WR));
                dnote!(self.bus, "ATH.bmi_target_info res=fail rc={} fwind={:#x} ce0_srri={:#x} ce0_swr={:#x} ce1_drri={:#x} ce1_dwr={:#x}", -e, fi, s0, s1, d1, d2);
                let _ = (fi, s0, s1, d1, d2);
                return Err(Fail::At(6));
            }
        };
        dnote!(self.bus, "ATH.bmi_target_info res=ok ms={} version={:#010x} type={}", self.bus.ms().wrapping_sub(self.t_start), tv, tt);
        let _ = (tv, tt);
        // 클럭 (실패해도 계속 — 리눅스도 상태만 기록)
        let pr = self.enable_pll();
        dnote!(self.bus, "ATH.pll_result ret={}", -pr);
        let _ = pr;
        // configure_target
        let mut r = self.bmi_write32(hi(HI_APP_HOST_INTEREST), HTC_PROTOCOL_VERSION);
        let mut of = 0;
        match self.bmi_read32(hi(HI_OPTION_FLAG)) {
            Ok(v) => of = v,
            Err(_) => r |= 1,
        }
        of |= (1 << 9) | (2 << 12) | (1 << 3); // num_dev=1, FW_MODE_AP(리눅스와 같음), MAC_ADDR_METHOD=1
        r |= self.bmi_write32(hi(HI_OPTION_FLAG), of);
        r |= self.bmi_write32(hi(HI_BE), 0);
        r |= self.bmi_write32(hi(HI_FW_SWAP), 0);
        r |= self.bmi_write32(hi(HI_HCI_PWR_EXT), id >> 16);
        if r != 0 {
            return Err(self.fail(8, "configure_target"));
        }
        self.stage("configure_target", true);
        // 보드 데이터
        let files = self.files;
        let img = fw_parse(files.fw).map_err(|_| self.fail(9, "fw_parse"))?;
        dnote!(self.bus, "ATH.fw_parse res=ok fw={} otp={}", img.fw.len(), img.otp.len());
        let mut nm = [0u8; 96];
        let nl = board_name(id, sub, &mut nm);
        let bd = match board_find(files.board2, &nm[..nl]) {
            Ok(bd) => bd,
            // QCA6174 집안만: 이 PC 의 subsystem 항목이 없으면 같은 장치의 기준 항목으로 (QCA9377 은 옛 길 그대로 실패)
            Err(-3) if is_qca6174(id >> 16) => match board_fallback(files.board2, id) {
                Some((fnm, bd)) => {
                    dnote!(self.bus, "ATH.hw board=fallback want={} use={}", core::str::from_utf8(&nm[..nl]).unwrap_or("?"), core::str::from_utf8(fnm).unwrap_or("?"));
                    let _ = fnm;
                    bd
                }
                None => return Err(self.fail(10, "board_find")),
            },
            Err(_) => return Err(self.fail(10, "board_find")),
        };
        dnote!(self.bus, "ATH.board res=ok bytes={}", bd.len());
        let ext = self.bmi_read32(hi(HI_BOARD_EXT_DATA)).map_err(|_| self.fail(10, "board_ext"))?;
        if ext != 0 {
            dnote!(self.bus, "ATH.board_ext addr={:#x} (extended board data needed - not used)", ext);
        }
        let baddr = self.bmi_read32(hi(HI_BOARD_DATA)).map_err(|_| self.fail(10, "hi_board_data"))?;
        if baddr == 0 {
            return Err(self.fail(10, "hi_board_data"));
        }
        if self.bmi_write_mem(baddr, bd) != 0 {
            return Err(self.fail(10, "board_write"));
        }
        if self.bmi_write32(hi(HI_BOARD_DATA_INIT), 1) != 0 {
            return Err(self.fail(10, "board_init_flag"));
        }
        self.stage("board_write", true);
        // OTP
        if !img.otp.is_empty() {
            if self.bmi_fast_download(LOAD_ADDR, img.otp) != 0 {
                return Err(self.fail(11, "otp_download"));
            }
            let r = self.bmi_execute(LOAD_ADDR, 0);
            dnote!(self.bus, "ATH.otp exec res={} result={:#x} (continue on failure: ignore-otp)", if r.is_ok() { "ok" } else { "fail" }, r.unwrap_or(0));
        }
        // 펌웨어
        if self.bmi_fast_download(LOAD_ADDR, img.fw) != 0 {
            return Err(self.fail(12, "fw_download"));
        }
        dnote!(self.bus, "ATH.fw_download res=ok bytes={} ms={}", img.fw.len(), self.bus.ms().wrapping_sub(self.t_start));
        if self.bmi_done() != 0 {
            return Err(self.fail(13, "bmi_done"));
        }
        let fi = self.r(A_FW_IND);
        dnote!(self.bus, "ATH.bmi_done res=ok ms={} fwind={:#x}", self.bus.ms().wrapping_sub(self.t_start), fi);
        let _ = fi;
        // HTC READY
        self.ce_post_all(2);
        if !self.htc_wait_ctrl_msg(3000, HTC_MSG_READY) {
            let fi = self.r(A_FW_IND);
            dnote!(self.bus, "ATH.htc_ready res=fail why=timeout fwind={:#x}", fi);
            let _ = fi;
            return Err(Fail::At(14));
        }
        self.credits = u32::from(u16::from_le_bytes([self.ctrl[2], self.ctrl[3]]));
        self.credit_size = u32::from(u16::from_le_bytes([self.ctrl[4], self.ctrl[5]]));
        dnote!(self.bus, "ATH.htc_ready res=ok ms={} credits={} credit_size={} max_ep={}", self.bus.ms().wrapping_sub(self.t_start), self.credits, self.credit_size, self.ctrl[6]);
        if self.credits == 0 || self.credit_size == 0 {
            return Err(self.fail(14, "htc_ready_zero"));
        }
        // 서비스 연결 (HTT 먼저 — 리눅스와 같은 순서)
        self.ep_htt = self.htc_connect(SVC_HTT_DATA, 0x0008).map_err(|_| self.fail(15, "connect_htt"))?;
        let wf = ((self.credits & 0xFF) << 8) as u16;
        self.ep_wmi = self.htc_connect(SVC_WMI_CONTROL, wf).map_err(|_| self.fail(15, "connect_wmi"))?;
        self.wmi_credits = self.credits as i32;
        let mut m = [0u8; 14];
        m[0] = HTC_MSG_SETUP_COMPLETE_EX; // message_id(2) + setup_complete_ext(12), PCIe 라서 번들 플래그 없음
        if self.htc_send(0, HTC_EP0, &m, false) != 0 {
            return Err(self.fail(16, "setup_complete"));
        }
        self.stage("setup_complete", true);
        // 서비스 준비
        if !self.wait_event(3000, |s| s.svc_ready) {
            return Err(self.fail(17, "service_ready"));
        }
        // WMI 초기화
        if self.wmi_init() != 0 {
            return Err(self.fail(18, "wmi_init"));
        }
        if !self.wait_event(3000, |s| s.wmi_ready) {
            return Err(self.fail(19, "ready"));
        }
        self.stage("wmi_ready", true);
        // 리눅스 ath10k_core_reset_rx_filter: 시험용 vdev 를 만들었다 지워야 수신 필터 레지스터가 펌웨어에서 제대로 설정된다. 이어서 echo 로 처리 완료를 확인
        let r1 = self.wmi_vdev_create(0);
        self.delay_ms(50);
        self.wmi_poll();
        let r2 = self.wmi_vdev_delete(0);
        self.delay_ms(50);
        self.wmi_poll();
        let r3 = self.wmi_echo(0xABCD_1234);
        self.delay_ms(100);
        self.wmi_poll();
        dnote!(self.bus, "ATH.dummy_vdev create={} delete={} echo={}", r1, r2, r3);
        let hr = self.htt_setup(); // 리눅스는 시험 vdev 뒤, PDEV 매개변수 앞에서 HTT 설정
        dnote!(self.bus, "ATH.htt_setup res={} rc={} ms={}", if hr == 0 { "ok" } else { "fail" }, hr, self.bus.ms().wrapping_sub(self.t_start));
        for (p, v) in [(WMI_PDEV_PARAM_PMF_QOS, 1), (WMI_PDEV_PARAM_DYNAMIC_BW, 1), (WMI_PDEV_PARAM_ARP_AC_OVERRIDE, 0), (WMI_PDEV_PARAM_ANI_ENABLE, 1)] {
            let _ = self.wmi_pdev_set_param(p, v);
            self.delay_ms(20);
            self.wmi_poll();
        }
        // 채널 목록 → 규제 도메인 (리눅스: EEPROM 규제 도메인 0x6C). 세계 공용이라 CTL 은 없음(0xFF)
        let rc = self.wmi_scan_chan_list();
        dnote!(self.bus, "ATH.scan_chan_list res={} len={}", if rc == 0 { "ok" } else { "fail" }, self.wmin);
        self.delay_ms(100);
        self.wmi_poll();
        let rr = self.wmi_set_regdomain(0x6C, 0x6C, 0x6C, 0xFF, 0xFF);
        dnote!(self.bus, "ATH.regdomain res={}", if rr == 0 { "ok" } else { "fail" });
        self.delay_ms(100);
        self.wmi_poll();
        // 스캔·접속에 쓸 vdev
        if self.wmi_vdev_create(0) != 0 {
            return Err(self.fail(20, "vdev_create"));
        }
        self.delay_ms(100);
        self.wmi_poll();
        Ok(())
    }

    /// 진단 CE 로 타깃 설정 (C 의 init_config 블록)
    fn init_config(&mut self) -> Result<(), Fail> {
        let pcie_state = match self.diag_read32(hi(HI_INTERCONNECT)) {
            Ok(v) if v != 0 => v,
            Ok(_) => return Err(self.fail(7, "hi_interconnect")),
            Err(e) => {
                let (a, b) = (self.ce_rd(7, CE_SRRI), self.ce_rd(7, CE_DRRI));
                dnote!(self.bus, "ATH.diag res=fail at=hi_interconnect rc={} ce7_srri={:#x} ce7_drri={:#x}", -e, a, b);
                let _ = (a, b);
                return Err(Fail::At(7));
            }
        };
        let pipe_cfg = self.diag_read32(pcie_state).ok().filter(|&v| v != 0).ok_or_else(|| self.fail(7, "pipe_cfg_addr"))?;
        let svc_map = self.diag_read32(pcie_state + 4).ok().filter(|&v| v != 0).ok_or_else(|| self.fail(7, "svc_to_pipe"))?;
        dnote!(self.bus, "ATH.init_config pcie_state={:#x} pipe_cfg={:#x} svc_map={:#x}", pcie_state, pipe_cfg, svc_map);
        // 타깃 CE 설정 (pipenum, pipedir, nentries, nbytes_max, flags, reserved) × 10 — CE5 는 QCA6174/9377 용으로 덮어씀
        const TCFG: [[u32; 6]; 10] = [
            [0, 2, 32, 256, 0, 0],
            [1, 1, 32, 2048, 0, 0],
            [2, 1, 64, 2048, 0, 0],
            [3, 2, 32, 2048, 0, 0],
            [4, 2, 256, 256, 0, 0],
            [5, 2, 32, 2048, 0, 0],
            [6, 3, 32, 4096, 0, 0],
            [7, 3, 0, 0, 0, 0],
            [8, 1, 64, 2048, 8, 0],
            [9, 3, 32, 2048, 8, 0],
        ];
        let mut buf = [0u8; 240];
        for i in 0..60 {
            put32(&mut buf[i * 4..], TCFG[i / 6][i % 6]);
        }
        if self.diag_write_mem(pipe_cfg, &buf) != 0 {
            return Err(self.fail(7, "write_pipe_cfg"));
        }
        // 서비스 표 (service_id, pipedir, pipenum) 16쌍 + 끝 표시
        const SVC: [[u32; 3]; 17] = [
            [0x0104, 2, 3],
            [0x0104, 1, 2],
            [0x0102, 2, 3],
            [0x0102, 1, 2],
            [0x0101, 2, 3],
            [0x0101, 1, 2],
            [0x0103, 2, 3],
            [0x0103, 1, 2],
            [0x0100, 2, 3],
            [0x0100, 1, 2],
            [0x0001, 2, 0],
            [0x0001, 1, 1],
            [0xFE00, 2, 0],
            [0xFE00, 1, 1],
            [0x0300, 2, 4],
            [0x0300, 1, 1],
            [0, 0, 0],
        ];
        let mut sb = [0u8; 204];
        for i in 0..51 {
            put32(&mut sb[i * 4..], SVC[i / 3][i % 3]);
        }
        if self.diag_write_mem(svc_map, &sb) != 0 {
            return Err(self.fail(7, "write_svc_map"));
        }
        let flags = self.diag_read32(pcie_state + 0x20).map_err(|_| self.fail(7, "config_flags"))?;
        if self.diag_write32(pcie_state + 0x20, flags & !1) != 0 {
            return Err(self.fail(7, "config_flags_w")); // L1 허용 비트 끄기
        }
        let mut ealloc = self.diag_read32(hi(HI_EARLY_ALLOC)).map_err(|_| self.fail(7, "early_alloc"))?;
        ealloc |= 0x6d8a_u32 << 16;
        ealloc |= 9; // 매직 | IRAM 뱅크 수 (QCA9377 = 9, 리눅스 pci_get_num_banks)
        if self.diag_write32(hi(HI_EARLY_ALLOC), ealloc) != 0 {
            return Err(self.fail(7, "early_alloc_w"));
        }
        let flag2 = self.diag_read32(hi(HI_OPTION_FLAG2)).map_err(|_| self.fail(7, "option_flag2"))?;
        if self.diag_write32(hi(HI_OPTION_FLAG2), flag2 | 0x10) != 0 {
            return Err(self.fail(7, "option_flag2_w")); // EARLY_CFG_DONE
        }
        dnote!(self.bus, "ATH.init_config res=ok flags={:#x} ealloc={:#x} flag2={:#x}", flags, ealloc, flag2);
        Ok(())
    }

    // ------------------------------------------------------------ 스캔 (비동기)
    /// 스캔 요청 변형(C 8.7.60): A = 모든 채널·수동 필터 0x30, B = 0x1F, E = 2.4GHz 3 채널. 앞의 것으로 하나도 못 찾으면 다음 것을 시도한다.
    fn scan_try(&mut self, var: u8) -> bool {
        const ALL: [u16; 22] = [2412, 2417, 2422, 2427, 2432, 2437, 2442, 2447, 2452, 2457, 2462, 2467, 2472, 5180, 5200, 5220, 5240, 5745, 5765, 5785, 5805, 5825];
        const G24: [u16; 3] = [2412, 2437, 2462];
        let (flags, fr, da, dp): (u32, &[u16], u32, u32) = match var {
            0 => (0x30, &ALL, 50, 150),
            1 => (0x1F, &ALL, 50, 150),
            _ => (0x1F, &G24, 100, 200),
        };
        self.scan_done = false;
        self.scan_started = false;
        self.scan_sid += 1;
        let sid = self.scan_sid;
        dnote!(self.bus, "ATH.scan_try var={} flags={:#x} nch={}", var, flags, fr.len());
        self.scan_t0 = self.bus.ms();
        self.wmi_start_scan(0, flags, fr, 1, da, dp, sid) == 0
    }

    // ------------------------------------------------------------ 접속 (비동기)
    fn assoc_poll(&mut self, now: u32) {
        let st = self.asx;
        match st {
            As::VdevWait(t0) => {
                if self.vdev_resp {
                    let bssid = self.tgt.bssid;
                    if self.wmi_peer_create(0, &bssid) != 0 {
                        dnote!(self.bus, "ATH.connect res=fail why=peer_create");
                        self.asx = As::Failed(5);
                        return;
                    }
                    self.asx = As::PeerWait(now);
                } else if now.wrapping_sub(t0) > 2000 {
                    dnote!(self.bus, "ATH.connect res=fail why=vdev_start_resp_timeout");
                    self.asx = As::Failed(4);
                }
            }
            As::PeerWait(t0) => {
                if now.wrapping_sub(t0) >= 100 {
                    self.send_auth(now, 0);
                }
            }
            As::AuthWait(t0, k) => {
                if self.cx_got {
                    if self.cx_buf[0] != 0xB0 {
                        dnote!(self.bus, "ATH.connect res=fail why=deauth_during_auth");
                        self.asx = As::Failed(7);
                        return;
                    }
                    let b = self.cx_buf;
                    let stc = u32::from(b[28]) | u32::from(b[29]) << 8;
                    dnote!(self.bus, "ATH.auth_resp algo={} seq={} status={}", u32::from(b[24]) | u32::from(b[25]) << 8, u32::from(b[26]) | u32::from(b[27]) << 8, stc);
                    if stc != 0 {
                        self.asx = As::Failed(8);
                        return;
                    }
                    self.send_assoc(now, 0);
                } else if now.wrapping_sub(t0) > 1200 {
                    if k + 1 >= 3 {
                        dnote!(self.bus, "ATH.connect res=fail why=no_auth_response");
                        self.asx = As::Failed(6);
                    } else {
                        dnote!(self.bus, "ATH.conn_retry fc0=0xb0 try={}", k + 1);
                        self.send_auth(now, k + 1);
                    }
                }
            }
            As::AssocWait(t0, k) => {
                if self.cx_got {
                    if self.cx_buf[0] != 0x10 {
                        dnote!(self.bus, "ATH.connect res=fail why=deauth_during_assoc");
                        self.asx = As::Failed(10);
                        return;
                    }
                    let b = self.cx_buf;
                    let stc = u32::from(b[26]) | u32::from(b[27]) << 8;
                    let aid = (u32::from(b[28]) | u32::from(b[29]) << 8) & 0x3FFF;
                    dnote!(self.bus, "ATH.assoc_resp status={} aid={}", stc, aid);
                    if stc != 0 {
                        self.asx = As::Failed(11);
                        return;
                    }
                    self.aid = aid;
                    // 새로 쓴 부분: 결합 정보 → vdev up
                    let (bssid, cap, is24) = (self.tgt.bssid, self.tgt.cap, self.tgt.freq_or_chan() < 3000);
                    let r1 = self.wmi_peer_assoc(0, &bssid, aid, cap, is24);
                    let r2 = self.wmi_vdev_up(0, aid, &bssid);
                    dnote!(self.bus, "ATH.peer_assoc rc={} vdev_up rc={}", r1, r2);
                    self.up = r2 == 0;
                    self.asx = As::UpWait(now);
                } else if now.wrapping_sub(t0) > 1200 {
                    if k + 1 >= 3 {
                        dnote!(self.bus, "ATH.connect res=fail why=no_assoc_response");
                        self.asx = As::Failed(9);
                    } else {
                        dnote!(self.bus, "ATH.conn_retry fc0=0x00 try={}", k + 1);
                        self.send_assoc(now, k + 1);
                    }
                }
            }
            As::UpWait(t0) => {
                if now.wrapping_sub(t0) >= 200 {
                    dnote!(self.bus, "ATH.connect res=assoc_ok");
                    self.conn_active = false;
                    self.asx = As::Done;
                }
            }
            As::Idle | As::Done | As::Failed(_) => {}
        }
    }

    fn send_auth(&mut self, now: u32, k: u8) {
        let mut fr = [0u8; 64];
        let n = dot11::build_auth(&mut fr, &self.tgt.bssid, &self.mac);
        self.cx_got = false;
        self.cx_want = 0xB0;
        if !self.mgmt_send(&fr[..n]) {
            self.asx = As::Failed(6);
            return;
        }
        self.asx = As::AuthWait(now, k);
    }

    fn send_assoc(&mut self, now: u32, k: u8) {
        let mut fr = [0u8; 256];
        let rsn = self.tgt.rsn;
        let rl = usize::from(self.tgt.rsn_len);
        let ssid = self.tgt_ssid;
        let n = dot11::build_assoc(&mut fr, &self.tgt.bssid, &self.mac, &ssid[..self.tgt_ssid_len], self.tgt.cap, self.tgt.freq > 3000 || self.tgt.chan > 14, &rsn[..rl]);
        dnote!(self.bus, "ATH.assoc_req len={}", n);
        self.cx_got = false;
        self.cx_want = 0x10;
        if !self.mgmt_send(&fr[..n]) {
            self.asx = As::Failed(9);
            return;
        }
        self.asx = As::AssocWait(now, k);
    }
}

/// 이 칩에서 `Ap` 의 주파수를 구하는 보조 (채널 번호가 있으면 채널에서, 없으면 받은 주파수)
trait ApFreq {
    fn freq_or_chan(&self) -> u32;
}

impl ApFreq for Ap {
    fn freq_or_chan(&self) -> u32 {
        if self.chan != 0 { dot11::chan_freq(self.chan) } else { self.freq }
    }
}

impl<B: Bus> WifiDev for Ath10k<'_, B> {
    fn name(&self) -> &'static str {
        "Qualcomm QCA9377"
    }

    fn mac(&self) -> [u8; 6] {
        self.mac
    }

    fn poll(&mut self, _now: u32) {
        if self.state != DevState::Ready {
            return;
        }
        let now = self.bus.ms(); // 칩 드라이버 안의 시간은 항상 `Bus::ms`
        self.wmi_poll();
        if self.scan_active && self.scan_done {
            self.scan_active = false;
            // 하나도 못 찾았으면 다음 변형으로 (C 의 8.7.60 시도 순서)
            if self.aps.is_empty() && self.scan_var < 2 {
                self.scan_var += 1;
                let v = self.scan_var;
                self.scan_active = self.scan_try(v);
            }
        } else if self.scan_active && self.bus.ms().wrapping_sub(self.scan_t0) > 8000 {
            self.scan_active = false; // 완료 이벤트가 안 옴
        }
        self.assoc_poll(now);
    }

    fn state(&self) -> DevState {
        self.state
    }

    fn scan_start(&mut self) -> bool {
        if self.state != DevState::Ready || self.scan_active {
            return false;
        }
        self.aps.clear();
        self.scan_var = 0;
        self.scan_active = self.scan_try(0);
        self.scan_active
    }

    fn scanning(&self) -> bool {
        self.scan_active
    }

    fn aps(&self) -> &ApList {
        &self.aps
    }

    fn assoc_start(&mut self, ap: &Ap, ssid: &[u8]) -> bool {
        if self.state != DevState::Ready || ssid.len() > 32 {
            return false;
        }
        self.tgt = *ap;
        self.tgt_ssid[..ssid.len()].copy_from_slice(ssid);
        self.tgt_ssid_len = ssid.len();
        let freq = ap.freq_or_chan();
        dnote!(self.bus, "ATH.target freq={} ch={} bssid={:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x} cap={:#06x}", freq, ap.chan, ap.bssid[0], ap.bssid[1], ap.bssid[2], ap.bssid[3], ap.bssid[4], ap.bssid[5], ap.cap);
        self.conn_active = true;
        self.vdev_resp = false;
        self.cx_got = false;
        self.htt_ev_logged = 0;
        self.rx_logged = 0;
        self.tx_pending = 0;
        if self.wmi_vdev_start(0, freq) != 0 {
            dnote!(self.bus, "ATH.connect res=fail why=vdev_start_send");
            self.conn_active = false;
            return false;
        }
        let now = self.bus.ms();
        self.asx = As::VdevWait(now);
        true
    }

    fn link_note(&mut self, st: crate::dev::LinkState, ap: &Ap) {
        dnote!(self.bus, "ATH.link {:?} sec={} ch={} found={}", st, ap.sec, ap.chan, self.aps.len());
        let _ = (st, ap);
    }

    fn assoc_state(&self) -> AssocState {
        match self.asx {
            As::Idle => AssocState::Idle,
            As::Done => AssocState::Done,
            As::Failed(c) => AssocState::Failed(c),
            _ => AssocState::Working,
        }
    }

    fn install_key(&mut self, k: &KeyInfo) -> bool {
        // 4-way 의 마지막 답장이 칩에 쌓인 채 키가 먼저 들어가면 답장이 안 나가고 공유기가 같은 요청을 되풀이한다 (2026-12-08 실기)
        if k.pairwise && self.tx_pending != 0 {
            let t0 = self.bus.ms();
            while self.tx_pending != 0 && self.since(t0) < TX_DRAIN_MS {
                self.wmi_poll();
                self.bus.delay_us(100);
            }
            let ms = self.since(t0);
            dnote!(self.bus, "ATH.tx_drain left={} ms={}", self.tx_pending, ms);
            let _ = ms;
        }
        let r = self.wmi_install_key(0, k);
        dnote!(self.bus, "ATH.install_key pairwise={} idx={} len={} rc={}", k.pairwise, k.idx, k.len, r);
        r == 0
    }

    fn port_open(&mut self, open: bool) {
        // 4-way 가 끝나면 공유기 peer 를 "인증됨"으로 — 안 하면 펌웨어가 데이터를 버린다 (2026-12-08 실기: 보내기 완료가 전부 버림, IP 못 받음)
        if open && !self.port_open && self.state == DevState::Ready {
            let bssid = self.tgt.bssid;
            let r = self.wmi_peer_set_param(0, &bssid, WMI_PEER_AUTHORIZE, 1);
            dnote!(self.bus, "ATH.peer_authorize rc={}", r);
            let _ = r;
        }
        self.port_open = open;
    }

    fn disassoc(&mut self) {
        if self.state == DevState::Ready && self.asx != As::Idle {
            let bssid = self.tgt.bssid;
            let _ = self.wmi_vdev_down(0);
            let _ = self.wmi_peer_delete(0, &bssid);
        }
        self.asx = As::Idle;
        self.conn_active = false;
        self.up = false;
        self.rxq_head = 0;
        self.rxq_tail = 0;
    }

    fn tx_eth(&mut self, eth: &[u8]) -> bool {
        if self.state != DevState::Ready {
            return false;
        }
        self.htt_tx(eth)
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
}

