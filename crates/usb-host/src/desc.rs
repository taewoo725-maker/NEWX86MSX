// made in Kim.T.W. 수정일 : 2026-12-19
//! USB 표준 요청(제어 전송 준비 8바이트)과 서술자 해석 — 대용량 저장 장치를 찾는 데 필요한 범위.

/// 제어 요청 8바이트.
pub type Setup = [u8; 8];

fn setup(req_type: u8, req: u8, value: u16, index: u16, len: u16) -> Setup {
    let (v, i, l) = (value.to_le_bytes(), index.to_le_bytes(), len.to_le_bytes());
    [req_type, req, v[0], v[1], i[0], i[1], l[0], l[1]]
}

/// GET_DESCRIPTOR: 종류 `ty`(1 장치, 2 설정, 3 문자열), 번호 `index`, `len`바이트.
pub fn get_descriptor(ty: u8, index: u8, len: u16) -> Setup {
    setup(0x80, 6, (u16::from(ty) << 8) | u16::from(index), 0, len)
}

/// SET_CONFIGURATION.
pub fn set_configuration(value: u8) -> Setup {
    setup(0x00, 9, u16::from(value), 0, 0)
}

/// SET_INTERFACE (대체 설정 고르기 — UAS/BOT 선택).
pub fn set_interface(iface: u8, alt: u8) -> Setup {
    setup(0x01, 11, u16::from(alt), u16::from(iface), 0)
}

/// CLEAR_FEATURE(ENDPOINT_HALT) — 멈춘(stall) 끝점 풀기.
pub fn clear_halt(ep_addr: u8) -> Setup {
    setup(0x02, 1, 0, u16::from(ep_addr), 0)
}

/// BOT: 대용량 저장 리셋(클래스 요청).
pub fn bot_reset(iface: u8) -> Setup {
    setup(0x21, 0xFF, 0, u16::from(iface), 0)
}

/// BOT: 최대 LUN 묻기(응답 1바이트).
pub fn bot_get_max_lun(iface: u8) -> Setup {
    setup(0xA1, 0xFE, 0, u16::from(iface), 1)
}

/// 장치 서술자(18바이트)에서 필요한 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceDesc {
    pub usb_version: u16,
    pub max_packet0: u8,
    pub vendor: u16,
    pub product: u16,
    /// 제품 이름 문자열 번호 (iProduct, 0 = 없음)
    pub i_product: u8,
    pub configs: u8,
}

pub fn parse_device(b: &[u8]) -> Option<DeviceDesc> {
    if b.len() < 18 || b[1] != 1 {
        return None;
    }
    Some(DeviceDesc {
        usb_version: u16::from_le_bytes([b[2], b[3]]),
        max_packet0: b[7],
        vendor: u16::from_le_bytes([b[8], b[9]]),
        product: u16::from_le_bytes([b[10], b[11]]),
        i_product: b[15],
        configs: b[17],
    })
}

/// 문자열 서술자(길이·종류 3 + UTF-16LE)를 화면에 쓸 글자(ASCII)로: 보이지 않는 글자·ASCII 밖은 `?`, 앞뒤 빈칸은 뺀다. 쓴 바이트 수(0 = 못 읽음·빈 이름).
pub fn string_ascii(b: &[u8], out: &mut [u8]) -> usize {
    if b.len() < 4 || b[1] != 3 {
        return 0;
    }
    let n = usize::from(b[0]).min(b.len());
    let mut k = 0;
    let (pairs, _) = b[2..n.max(2)].as_chunks::<2>();
    for c in pairs {
        if k >= out.len() {
            break;
        }
        let u = u16::from_le_bytes(*c);
        if u == 0 {
            break;
        }
        out[k] = if (0x20..0x7F).contains(&u) { u as u8 } else { b'?' };
        k += 1;
    }
    let s = out[..k].iter().position(|&c| c != b' ').unwrap_or(k);
    let e = out[..k].iter().rposition(|&c| c != b' ').map_or(s, |e| e + 1);
    out.copy_within(s..e, 0);
    e - s
}

/// bulk 끝점 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BulkEp {
    /// 끝점 주소(비트 7 = IN)
    pub addr: u8,
    pub max_packet: u16,
    /// USB3 끝점 동반 서술자의 최대 묶음(없으면 0)
    pub max_burst: u8,
}

/// 설정 서술자 안에서 찾은 대용량 저장(BOT) 인터페이스.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MscBot {
    pub config_value: u8,
    pub iface: u8,
    pub alt: u8,
    pub bulk_in: BulkEp,
    pub bulk_out: BulkEp,
    /// 같은 인터페이스에 UAS 대체 설정도 있는지(나중에 UAS 로 갈 수 있음)
    pub has_uas: bool,
}

/// 설정 서술자 전체(`wTotalLength`만큼)에서 BOT 대용량 저장 인터페이스(분류 8, 하위 6 SCSI, 방식 0x50 BOT)를 찾는다.
pub fn find_msc_bot(cfg: &[u8]) -> Option<MscBot> {
    if cfg.len() < 9 || cfg[1] != 2 {
        return None;
    }
    let config_value = cfg[5];
    let mut found: Option<MscBot> = None;
    let mut in_bot = false;
    let mut has_uas = false;
    let mut last_ep: Option<bool> = None; // 마지막으로 본 bulk 끝점이 IN 인지(동반 서술자를 붙이려고)
    let mut i = 0usize;
    while i + 2 <= cfg.len() {
        let len = usize::from(cfg[i]);
        if len < 2 || i + len > cfg.len() {
            break;
        }
        let d = &cfg[i..i + len];
        match d[1] {
            4 if len >= 9 => {
                // 인터페이스: 번호 d[2], 대체 d[3], 분류 d[5..8]
                let (class, sub, proto) = (d[5], d[6], d[7]);
                in_bot = class == 8 && sub == 6 && proto == 0x50 && found.is_none();
                if class == 8 && proto == 0x62 {
                    has_uas = true;
                }
                if in_bot {
                    found = Some(MscBot {
                        config_value,
                        iface: d[2],
                        alt: d[3],
                        bulk_in: BulkEp::default(),
                        bulk_out: BulkEp::default(),
                        has_uas: false,
                    });
                }
                last_ep = None;
            }
            5 if len >= 7 && in_bot => {
                // 끝점: 주소 d[2], 속성 d[3] (2 = bulk), 최대 패킷 d[4..6]
                if d[3] & 3 == 2
                    && let Some(f) = found.as_mut()
                {
                    let ep = BulkEp { addr: d[2], max_packet: u16::from_le_bytes([d[4], d[5]]) & 0x7ff, max_burst: 0 };
                    let is_in = d[2] & 0x80 != 0;
                    if is_in && f.bulk_in.addr == 0 {
                        f.bulk_in = ep;
                    } else if !is_in && f.bulk_out.addr == 0 {
                        f.bulk_out = ep;
                    }
                    last_ep = Some(is_in);
                }
            }
            0x30 if len >= 6 && in_bot => {
                // USB3 끝점 동반: 최대 묶음 d[2]
                if let (Some(f), Some(is_in)) = (found.as_mut(), last_ep) {
                    if is_in {
                        f.bulk_in.max_burst = d[2];
                    } else {
                        f.bulk_out.max_burst = d[2];
                    }
                }
            }
            _ => {}
        }
        i += len;
    }
    let mut f = found?;
    f.has_uas = has_uas;
    (f.bulk_in.addr != 0 && f.bulk_out.addr != 0).then_some(f)
}

/// 설정 서술자 안에서 찾은 HID 부트 키보드 인터페이스와 그 인터럽트 IN 끝점.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HidKbd {
    pub config_value: u8,
    pub iface: u8,
    pub ep_addr: u8,
    pub max_packet: u16,
    /// 끝점 서술자의 폴링 간격 값(bInterval)
    pub interval: u8,
}

/// 설정 서술자에서 HID 부트 키보드(클래스 3, 하위 1, 방식 1)를 찾는다. 첫 번째 것만.
pub fn find_hid_keyboard(cfg: &[u8]) -> Option<HidKbd> {
    find_hid_boot(cfg, crate::hid::PROTO_KEYBOARD)
}

/// 설정 서술자에서 HID 부트 마우스(클래스 3, 하위 1, 방식 2)를 찾는다. 첫 번째 것만. (같은 구조체 `HidKbd` — 끝점 정보뿐)
pub fn find_hid_mouse(cfg: &[u8]) -> Option<HidKbd> {
    find_hid_boot(cfg, crate::hid::PROTO_MOUSE)
}

fn find_hid_boot(cfg: &[u8], proto: u8) -> Option<HidKbd> {
    if cfg.len() < 9 || cfg[1] != 2 {
        return None;
    }
    let config_value = cfg[5];
    let (mut in_kbd, mut iface) = (false, 0u8);
    let mut i = 0usize;
    while i + 2 <= cfg.len() {
        let len = usize::from(cfg[i]);
        if len < 2 || i + len > cfg.len() {
            break;
        }
        let d = &cfg[i..i + len];
        match d[1] {
            4 if len >= 9 => {
                in_kbd = d[5] == crate::hid::CLASS_HID && d[6] == crate::hid::SUBCLASS_BOOT && d[7] == proto;
                iface = d[2];
            }
            5 if len >= 7 && in_kbd && d[2] & 0x80 != 0 && d[3] & 3 == 3 => {
                return Some(HidKbd {
                    config_value,
                    iface,
                    ep_addr: d[2],
                    max_packet: u16::from_le_bytes([d[4], d[5]]) & 0x7ff,
                    interval: d[6],
                });
            }
            _ => {}
        }
        i += len;
    }
    None
}

/// 부트 키보드·마우스가 아닌 HID 인터페이스(게임패드·조이스틱·태블릿 …)와 그 인터럽트 IN 끝점.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HidGeneric {
    pub config_value: u8,
    pub iface: u8,
    pub ep_addr: u8,
    pub max_packet: u16,
    pub interval: u8,
    /// HID 서술자가 알려 주는 보고 서술자 길이(GET_DESCRIPTOR 0x22 로 받아 와야 함)
    pub report_desc_len: u16,
}

/// 설정 서술자에서 부트 키보드(3/1/1)·부트 마우스(3/1/2)가 **아닌** 첫 HID 인터페이스를 찾는다.
pub fn find_hid_generic(cfg: &[u8]) -> Option<HidGeneric> {
    if cfg.len() < 9 || cfg[1] != 2 {
        return None;
    }
    let config_value = cfg[5];
    let (mut in_hid, mut iface, mut rlen) = (false, 0u8, 0u16);
    let mut i = 0usize;
    while i + 2 <= cfg.len() {
        let len = usize::from(cfg[i]);
        if len < 2 || i + len > cfg.len() {
            break;
        }
        let d = &cfg[i..i + len];
        match d[1] {
            4 if len >= 9 => {
                in_hid = d[5] == crate::hid::CLASS_HID && !(d[6] == crate::hid::SUBCLASS_BOOT && (d[7] == crate::hid::PROTO_KEYBOARD || d[7] == crate::hid::PROTO_MOUSE));
                iface = d[2];
                rlen = 0;
            }
            0x21 if len >= 9 && in_hid && d[6] == 0x22 => rlen = u16::from_le_bytes([d[7], d[8]]),
            5 if len >= 7 && in_hid && d[2] & 0x80 != 0 && d[3] & 3 == 3 && rlen > 0 => {
                return Some(HidGeneric { config_value, iface, ep_addr: d[2], max_packet: u16::from_le_bytes([d[4], d[5]]) & 0x7ff, interval: d[6], report_desc_len: rlen });
            }
            _ => {}
        }
        i += len;
    }
    None
}

/// Xbox 360 유선 패드(클래스 FF / 하위 5D / 방식 01)의 입력·출력 인터럽트 끝점.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Xbox360 {
    pub config_value: u8,
    pub iface: u8,
    pub in_ep: u8,
    pub in_max_packet: u16,
    pub interval: u8,
    pub out_ep: u8,
}

pub fn find_xbox360(cfg: &[u8]) -> Option<Xbox360> {
    if cfg.len() < 9 || cfg[1] != 2 {
        return None;
    }
    let config_value = cfg[5];
    let (mut in_x, mut iface) = (false, 0u8);
    let (mut in_ep, mut in_mps, mut interval, mut out_ep) = (0u8, 0u16, 0u8, 0u8);
    let mut i = 0usize;
    while i + 2 <= cfg.len() {
        let len = usize::from(cfg[i]);
        if len < 2 || i + len > cfg.len() {
            break;
        }
        let d = &cfg[i..i + len];
        match d[1] {
            4 if len >= 9 => {
                if in_x && in_ep != 0 {
                    break;
                }
                in_x = d[5] == 0xFF && d[6] == 0x5D && d[7] == 0x01;
                iface = d[2];
            }
            5 if len >= 7 && in_x && d[3] & 3 == 3 => {
                if d[2] & 0x80 != 0 && in_ep == 0 {
                    (in_ep, in_mps, interval) = (d[2], u16::from_le_bytes([d[4], d[5]]) & 0x7ff, d[6]);
                } else if d[2] & 0x80 == 0 && out_ep == 0 {
                    out_ep = d[2];
                }
            }
            _ => {}
        }
        i += len;
    }
    (in_x && in_ep != 0).then_some(Xbox360 { config_value, iface, in_ep, in_max_packet: in_mps, interval, out_ep })
}

/// USB MIDI 스트리밍 인터페이스(클래스 1 / 하위 3)의 벌크 끝점.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidiIf {
    pub config_value: u8,
    pub iface: u8,
    /// 끝점이 들어 있는 대체 설정 번호(0 이 아니면 SET_INTERFACE 가 필요)
    pub alt: u8,
    pub in_ep: u8,
    pub in_max_packet: u16,
    pub out_ep: u8,
    pub out_max_packet: u16,
}

pub fn find_midi(cfg: &[u8]) -> Option<MidiIf> {
    if cfg.len() < 9 || cfg[1] != 2 {
        return None;
    }
    let config_value = cfg[5];
    let (mut in_m, mut iface, mut alt) = (false, 0u8, 0u8);
    let (mut in_ep, mut in_mps, mut out_ep, mut out_mps) = (0u8, 0u16, 0u8, 0u16);
    let mut i = 0usize;
    while i + 2 <= cfg.len() {
        let len = usize::from(cfg[i]);
        if len < 2 || i + len > cfg.len() {
            break;
        }
        let d = &cfg[i..i + len];
        match d[1] {
            4 if len >= 9 => {
                if in_m && (in_ep != 0 || out_ep != 0) {
                    break;
                }
                in_m = d[5] == 1 && d[6] == 3;
                if in_m {
                    iface = d[2];
                    alt = d[3];
                }
            }
            5 if len >= 7 && in_m && d[3] & 3 == 2 => {
                let mps = u16::from_le_bytes([d[4], d[5]]) & 0x7ff;
                if d[2] & 0x80 != 0 && in_ep == 0 {
                    (in_ep, in_mps) = (d[2], mps);
                } else if d[2] & 0x80 == 0 && out_ep == 0 {
                    (out_ep, out_mps) = (d[2], mps);
                }
            }
            _ => {}
        }
        i += len;
    }
    (in_ep != 0 || out_ep != 0).then_some(MidiIf { config_value, iface, alt, in_ep, in_max_packet: in_mps, out_ep, out_max_packet: out_mps })
}

/// 제조사 전용 인터페이스(클래스 FF)의 벌크 IN/OUT 끝점 — Realtek RTL815x USB 랜 등.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VendorBulk {
    pub config_value: u8,
    pub iface: u8,
    pub in_ep: u8,
    pub in_max_packet: u16,
    pub out_ep: u8,
    pub out_max_packet: u16,
}

/// 설정 서술자에서 제조사 전용(클래스 FF) 인터페이스 중 벌크 IN·OUT 이 모두 있는 첫 것을 찾는다. (인터럽트 끝점은 무시)
pub fn find_vendor_bulk(cfg: &[u8]) -> Option<VendorBulk> {
    if cfg.len() < 9 || cfg[1] != 2 {
        return None;
    }
    let config_value = cfg[5];
    let (mut in_v, mut iface) = (false, 0u8);
    let (mut in_ep, mut in_mps, mut out_ep, mut out_mps) = (0u8, 0u16, 0u8, 0u16);
    let mut i = 0usize;
    while i + 2 <= cfg.len() {
        let len = usize::from(cfg[i]);
        if len < 2 || i + len > cfg.len() {
            break;
        }
        let d = &cfg[i..i + len];
        match d[1] {
            4 if len >= 9 => {
                if in_v && in_ep != 0 && out_ep != 0 {
                    break;
                }
                in_v = d[5] == 0xFF;
                iface = d[2];
                (in_ep, in_mps, out_ep, out_mps) = (0, 0, 0, 0);
            }
            5 if len >= 7 && in_v && d[3] & 3 == 2 => {
                let mps = u16::from_le_bytes([d[4], d[5]]) & 0x7ff;
                if d[2] & 0x80 != 0 && in_ep == 0 {
                    (in_ep, in_mps) = (d[2], mps);
                } else if d[2] & 0x80 == 0 && out_ep == 0 {
                    (out_ep, out_mps) = (d[2], mps);
                }
            }
            _ => {}
        }
        i += len;
    }
    (in_v && in_ep != 0 && out_ep != 0).then_some(VendorBulk { config_value, iface, in_ep, in_max_packet: in_mps, out_ep, out_max_packet: out_mps })
}

/// 설정 서술자의 인터페이스 (class, subclass, protocol) 를 차례로
pub fn interfaces(cfg: &[u8]) -> impl Iterator<Item = (u8, u8, u8)> + '_ {
    let mut i = 0usize;
    core::iter::from_fn(move || {
        while i + 2 <= cfg.len() {
            let len = usize::from(cfg[i]);
            if len < 2 || i + len > cfg.len() {
                break;
            }
            let d = &cfg[i..i + len];
            i += len;
            if d[1] == 4 && len >= 9 {
                return Some((d[5], d[6], d[7]));
            }
        }
        None
    })
}

/// 지문 인식기를 만드는 제조사 (표준 클래스가 없어 제조사 번호 + 인터페이스가 모두 제조사 고유(FF)인 것으로만 판별):
/// Goodix 27C6 · Validity 138A · Synaptics 06CB · LighTuning(EgisTec) 1C7A · Elan 04F3 · FPC 10A5 · AuthenTec 08FF · Upek 147E
const FINGERPRINT_VENDORS: [u16; 8] = [0x27C6, 0x138A, 0x06CB, 0x1C7A, 0x04F3, 0x10A5, 0x08FF, 0x147E];

/// MSX 가 쓰지 않으며 펌웨어에서 끊겨도 해가 없는 장치인가 (노트북 내장 웹캠·블루투스·지문 인식기·스마트카드) —
/// 부팅 USB 컨트롤러를 넘겨받을 때 "모르는 장치"로 세지 않는다. 그 장치는 설정(SET_CONFIGURATION)도 하지 않고 건드리지 않는다.
/// 모든 인터페이스가 해당해야 한다 (저장장치·HID·랜이 섞인 복합 장치는 해당 안 됨).
pub fn ignorable(vendor: u16, cfg: &[u8]) -> bool {
    let all = |f: &dyn Fn((u8, u8, u8)) -> bool| interfaces(cfg).next().is_some() && interfaces(cfg).all(f);
    // 웹캠: 영상(0Eh) + 내장 마이크(01h)
    let webcam = interfaces(cfg).any(|i| i.0 == 0x0E) && all(&|i| i.0 == 0x0E || i.0 == 0x01);
    // 블루투스: E0/01/01(·04 AMP) + 펌웨어 갱신(FE/01). E0/01/03(RNDIS 테더링)은 아님
    let bluetooth = interfaces(cfg).any(|i| i == (0xE0, 1, 1)) && all(&|i| matches!(i, (0xE0, 1, 1 | 4) | (0xFE, 1, _)));
    let smartcard = all(&|i| i.0 == 0x0B);
    let fingerprint = FINGERPRINT_VENDORS.contains(&vendor) && all(&|i| i.0 == 0xFF);
    webcam || bluetooth || smartcard || fingerprint
}

/// 설정 서술자에 허브 인터페이스(클래스 9)가 있는지, 있으면 그 설정 번호와 상태 변화 끝점(인터럽트 IN)을 돌려준다.
pub fn find_hub(cfg: &[u8]) -> Option<(u8, u8, u16, u8)> {
    if cfg.len() < 9 || cfg[1] != 2 {
        return None;
    }
    let config_value = cfg[5];
    let mut in_hub = false;
    let mut i = 0usize;
    while i + 2 <= cfg.len() {
        let len = usize::from(cfg[i]);
        if len < 2 || i + len > cfg.len() {
            break;
        }
        let d = &cfg[i..i + len];
        match d[1] {
            4 if len >= 9 => in_hub = d[5] == crate::hub::CLASS_HUB,
            5 if len >= 7 && in_hub && d[2] & 0x80 != 0 && d[3] & 3 == 3 => {
                return Some((config_value, d[2], u16::from_le_bytes([d[4], d[5]]) & 0x7ff, d[6]));
            }
            _ => {}
        }
        i += len;
    }
    None
}

