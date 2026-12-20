// made in Kim.T.W. 수정일 : 2026-12-19
//! USB 무선랜 동글 알아보기 (계산만) — 지금은 MediaTek MT76x0U 집안(MT7610U·MT7630U·MT7650U) 하나.
//!
//! 할 일은 셋뿐이다: ① 장치 번호 표로 "USB 무선 동글"인지 보기, ② 제조사 전용 인터페이스의 벌크 끝점을 **서술자 순서대로** 모두 모으기,
//! ③ 칩을 켜지 않고 칩 번호 레지스터를 읽는 제어 요청 모양 (부팅 기록 한 줄용).
//! 칩을 켜는 일(펌웨어·MAC·BBP·RF)은 드라이버 블록(`drivers/mt7610u_v1`)이 맡는다 — 설계: `docs/드라이버 설계방안/USB무선_MT7610U.md`.
//!
//! 장치 번호는 리눅스 mt76x0u (`mt76x0/usb.c` 장치 표)에 실린 것이다 (MediaTek 원본 `rtusb_dev_id.c` 의 8개는 모두 이 안에 있다 — 번호는 사실 자료).
//! 끝점 역할(받기 2 · 보내기 6, 서술자 순서)은 리눅스 `mt76u_set_endpoints` 와 원본의 `CommandBulkOutAddr = 0x8` 에 맞춘다.

use crate::desc::Setup;

/// 동글 칩 집안
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// MediaTek MT76x0U (802.11ac 1x1, 리눅스 mt76x0u)
    Mt76x0u,
}

/// 표 한 줄
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsbWifiId {
    pub vid: u16,
    pub pid: u16,
    /// 짧은 칩 이름 (카드 목록·기록용)
    pub chip: &'static str,
    pub family: Family,
}

const fn mt(vid: u16, pid: u16) -> UsbWifiId {
    UsbWifiId { vid, pid, chip: "MT7610U", family: Family::Mt76x0u }
}

/// 아는 USB 무선 동글 (MT76x0U). 0E8D:7610 = 시험 PC 1번에 꽂힌 동글
pub const IDS: [UsbWifiId; 25] = [
    mt(0x0E8D, 0x7610),
    mt(0x148F, 0x7610),
    mt(0x13B1, 0x003E),
    mt(0x7392, 0xA711),
    mt(0x7392, 0xB711),
    mt(0x7392, 0xC711),
    mt(0x148F, 0x761A),
    mt(0x148F, 0x760A),
    mt(0x0B05, 0x17D1),
    mt(0x0B05, 0x17DB),
    mt(0x0DF6, 0x0075),
    mt(0x0DF6, 0x0079),
    mt(0x2019, 0xAB31),
    mt(0x2001, 0x3D02),
    mt(0x0586, 0x3425),
    mt(0x07B8, 0x7610),
    mt(0x04BB, 0x0951),
    mt(0x057C, 0x8502),
    mt(0x293C, 0x5702),
    mt(0x20F4, 0x806B),
    mt(0x2357, 0x0123),
    mt(0x2357, 0x010B),
    mt(0x2357, 0x0105),
    UsbWifiId { vid: 0x0E8D, pid: 0x7630, chip: "MT7630U", family: Family::Mt76x0u },
    UsbWifiId { vid: 0x0E8D, pid: 0x7650, chip: "MT7650U", family: Family::Mt76x0u },
];

/// 장치 번호로 찾기
pub fn lookup(vid: u16, pid: u16) -> Option<&'static UsbWifiId> {
    IDS.iter().find(|i| i.vid == vid && i.pid == pid)
}

/// 끝점 최대 수 (받기·보내기 각각)
pub const MAX_IN: usize = 4;
pub const MAX_OUT: usize = 8;

/// 제조사 전용 인터페이스 하나의 벌크 끝점 전부 (서술자 순서 그대로)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VendorEps {
    pub config_value: u8,
    pub iface: u8,
    pub ins: [u8; MAX_IN],
    pub n_in: u8,
    pub outs: [u8; MAX_OUT],
    pub n_out: u8,
    /// 첫 받기·보내기 끝점의 최대 패킷 (고속 512)
    pub in_max_packet: u16,
    pub out_max_packet: u16,
}

impl VendorEps {
    pub fn ins(&self) -> &[u8] {
        &self.ins[..usize::from(self.n_in)]
    }
    pub fn outs(&self) -> &[u8] {
        &self.outs[..usize::from(self.n_out)]
    }
}

/// 설정 서술자에서 첫 제조사 전용(클래스 FF) 인터페이스(대체 설정 0)의 벌크 끝점을 모두 모은다. 받기·보내기가 하나씩도 없으면 `None`.
pub fn find_vendor_eps(cfg: &[u8]) -> Option<VendorEps> {
    if cfg.len() < 9 || cfg[1] != 2 {
        return None;
    }
    let mut e = VendorEps { config_value: cfg[5], ..VendorEps::default() };
    let (mut cur, mut found) = (false, false);
    let mut i = 0usize;
    while i + 2 <= cfg.len() {
        let len = usize::from(cfg[i]);
        if len < 2 || i + len > cfg.len() {
            break;
        }
        let d = &cfg[i..i + len];
        match d[1] {
            4 if len >= 9 => {
                if found {
                    break; // 첫 제조사 인터페이스만
                }
                cur = d[5] == 0xFF && d[3] == 0;
                if cur {
                    found = true;
                    e.iface = d[2];
                }
            }
            5 if len >= 7 && cur && d[3] & 3 == 2 => {
                let mps = u16::from_le_bytes([d[4], d[5]]) & 0x7ff;
                if d[2] & 0x80 != 0 {
                    if usize::from(e.n_in) < MAX_IN {
                        if e.n_in == 0 {
                            e.in_max_packet = mps;
                        }
                        e.ins[usize::from(e.n_in)] = d[2];
                        e.n_in += 1;
                    }
                } else if usize::from(e.n_out) < MAX_OUT {
                    if e.n_out == 0 {
                        e.out_max_packet = mps;
                    }
                    e.outs[usize::from(e.n_out)] = d[2];
                    e.n_out += 1;
                }
            }
            _ => {}
        }
        i += len;
    }
    (found && e.n_in > 0 && e.n_out > 0).then_some(e)
}

/// MT76x0U 끝점 역할 (리눅스 `mt76u_in_ep`·`mt76u_out_ep` 순서)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mt76Eps {
    /// 받은 프레임 (첫 받기 끝점)
    pub rx: u8,
    /// MCU 명령 응답 (둘째 받기 끝점)
    pub cmd_resp: u8,
    /// MCU 명령·펌웨어 올리기 (첫 보내기 끝점, 보통 0x08)
    pub cmd: u8,
    /// 보내기 큐 BE·BK·VI·VO
    pub ac: [u8; 4],
    pub hcca: u8,
}

/// 받기 2 · 보내기 6 이 모자라면 `None` (리눅스도 같은 경우 장치를 거절한다)
pub fn mt76_roles(e: &VendorEps) -> Option<Mt76Eps> {
    let (i, o) = (e.ins(), e.outs());
    (i.len() >= 2 && o.len() >= 6).then(|| Mt76Eps { rx: i[0], cmd_resp: i[1], cmd: o[0], ac: [o[1], o[2], o[3], o[4]], hcca: o[5] })
}

/// MT76x0U 레지스터 읽기 요청 (제조사 IN, 요청 7 = MULTI_READ, 값 = 주소 위 16 비트, 색인 = 아래 16 비트, 4 바이트)
pub fn mt76_read32(addr: u32) -> Setup {
    let (v, i) = (((addr >> 16) as u16).to_le_bytes(), (addr as u16).to_le_bytes());
    [0xC0, 0x07, v[0], v[1], i[0], i[1], 4, 0]
}

/// 칩 번호 레지스터 (ASIC_VERSION, 위 16 비트 = 0x7610·0x7630·0x7650)
pub const MT76_ASIC_VERSION: u32 = 0x0000;
/// MAC 판 레지스터 (MAC_CSR0)
pub const MT76_MAC_CSR0: u32 = 0x1000;

/// 읽은 칩 번호가 MT76x0 인가
pub fn mt76x0_rev_ok(rev: u32) -> bool {
    matches!(rev >> 16, 0x7610 | 0x7630 | 0x7650)
}

/// 벌크 끝점 최대 패킷이 이 속도에서 USB 규격에 맞나. 안 맞는 값을 Configure Endpoint 에 넣으면 컨트롤러가 Parameter Error(17)로 거절한다.
/// 진짜 시험에서 MT7610U 가 고속(512) 대신 전속(Full)으로 올라오면 서술자는 512 를 적는데 전속 벌크는 64 가 한계였다.
pub fn bulk_mps_valid(speed: crate::ctx::Speed, mps: u16) -> bool {
    use crate::ctx::Speed;
    match speed {
        Speed::Low => false,
        Speed::Full => matches!(mps, 8 | 16 | 32 | 64),
        Speed::High => mps == 512,
        _ => mps == 1024,
    }
}

/// 전속으로 올라온 고속 동글이면 포트를 다시 리셋해 볼까 (최대 `SPEED_RETRIES` 번).
/// 조건: 전속 · USB 2.00 이상 · 알려진 USB 무선 동글 · 서술자의 벌크 최대 패킷이 512 이상(= 고속용) · 아직 횟수가 남음. 허브·그 밖의 장치는 건드리지 않는다.
pub fn full_speed_retry(speed: crate::ctx::Speed, usb_version: u16, vid: u16, pid: u16, cfg: &[u8], done: u8) -> bool {
    speed == crate::ctx::Speed::Full
        && done < SPEED_RETRIES
        && usb_version >= 0x0200
        && lookup(vid, pid).is_some()
        && find_vendor_eps(cfg).is_some_and(|e| e.in_max_packet >= 512 || e.out_max_packet >= 512)
}

/// 전속으로 올라온 고속 동글 다시 리셋 횟수 (한 번에 포트 리셋 + 주소 주기 한 번, 몇백 ms)
pub const SPEED_RETRIES: u8 = 2;

