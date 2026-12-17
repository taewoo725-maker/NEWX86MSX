// made in Kim.T.W. 수정일 : 2026-12-07
//! CPU·타이머 계산 (순수 함수 — 호스트에서 시험 가능). 근거: `docs\베어메탈_PCI_ACPI_타이머_저장_랜_심층_20261127.md` §3·§8·§11.
//!
//! - **TSC 주파수**: CPUID 15h(결정 클럭 × 비율; ECX=0 이면 SDM 표 19-91 의 모델별 결정 클럭), `MSR_PLATFORM_INFO[15:8]` × 버스 클럭 — 교정 시계(PM 타이머·HPET)가 없을 때의 대체.
//!   CPUID 16h 는 SDM 이 "실제 값 아님"이라 했으므로 계산에 쓰지 않는다(표시만).
//! - **교정 계산**: 여러 번 잰 값의 가운데/최소, 두 값의 일치 판정, HPET 주기 → Hz.
//! - **MTRR**: 가변 MTRR 쌍에서 주소의 메모리 형식 읽기(화면 메모리가 WC 인지 진단 — 읽기 전용).
//! - **열**: Intel `IA32_THERM_STATUS` 해석·**읽어도 되는 CPU 인지 문(gate)**, APERF/MPERF 비율. 소비처는 아직 없다.
//!
//! MSR 읽기는 `#GP` 위험이 있어(예외 처리기가 없음) 모두 CPUID·모델 문을 통과한 뒤에만 한다.

/// CPUID.1 EAX → (family, model) (표시용 확장 포함: family 6·15 는 확장 모델을 이어 붙인다).
pub const fn family_model(eax1: u32) -> (u32, u32) {
    let fam_base = (eax1 >> 8) & 0xF;
    let fam = if fam_base == 0xF { fam_base + ((eax1 >> 20) & 0xFF) } else { fam_base };
    let m = (eax1 >> 4) & 0xF;
    let model = if fam_base == 6 || fam_base == 0xF { m | (((eax1 >> 16) & 0xF) << 4) } else { m };
    (fam, model)
}

/// SDM 표 19-91: CPUID 15h 의 ECX(결정 클럭)가 0 일 때의 공칭 결정 클럭(Hz). Intel family 6 만.
/// 6·7·8·9 세대 Core(Skylake·Kaby Lake·Coffee Lake) 24 MHz, Xeon Scalable(06_55) 25 MHz, Atom Goldmont(06_5C) 19.2 MHz
/// (Goldmont-D 06_5F 는 25 MHz — Linux `tsc.c` 표. 교정 시계와 항상 대조하므로 틀려도 최종 값은 교정 시계가 정한다).
pub const fn crystal_hz(family: u32, model: u32) -> Option<u32> {
    if family != 6 {
        return None;
    }
    match model {
        0x4E | 0x5E | 0x8E | 0x9E => Some(24_000_000),
        0x55 | 0x5F => Some(25_000_000),
        0x5C | 0x7A => Some(19_200_000),
        _ => None,
    }
}

/// CPUID 로 얻은 TSC 주파수의 출처.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpuidSrc {
    /// 15h: ECX(결정 클럭) × EBX / EAX
    Crystal,
    /// 15h 인데 ECX=0 → 표 19-91 의 모델별 결정 클럭
    CrystalTable,
}

/// CPUID 15h 로 TSC 주파수(Hz) 계산. `l15` = (EAX, EBX, ECX). EAX(분모)·EBX(분자)가 0 이면 못 씀. Intel 만(AMD 는 15h 없음).
/// **16h(기본 주파수)는 계산에 쓰지 않는다** — SDM Vol 2A(사양 3-233)가 "실제 값이 아니며 다른 용도로 쓰지 말라"고 했다(표시·로그용만).
pub fn cpuid_tsc_hz(max_leaf: u32, l15: (u32, u32, u32), family: u32, model: u32, intel: bool) -> Option<(u64, CpuidSrc)> {
    if intel && max_leaf >= 0x15 && l15.0 != 0 && l15.1 != 0 {
        let (crystal, src) = if l15.2 != 0 { (Some(l15.2), CpuidSrc::Crystal) } else { (crystal_hz(family, model), CpuidSrc::CrystalTable) };
        if let Some(c) = crystal {
            return Some((u64::from(c) * u64::from(l15.1) / u64::from(l15.0), src));
        }
    }
    None
}

/// `MSR_PLATFORM_INFO`(0xCE, SDM Vol4 확인) 비트 15:8 = 최대 비터보 비율. TSC = 비율 × 버스 클럭(Sandy Bridge 이후 100 MHz, Nehalem 계열 133.33 MHz).
/// Atom 계열은 버스 클럭이 달라 쓰지 않는다. 비율 0 이면 `None`.
pub fn platform_info_tsc_hz(platform_info: u64, family: u32, model: u32) -> Option<u64> {
    let ratio = (platform_info >> 8) & 0xFF;
    if family != 6 || ratio == 0 || !platform_info_documented(model) {
        return None;
    }
    if matches!(model, 0x1A | 0x1E | 0x1F | 0x25 | 0x2C | 0x2E) { Some(ratio * 133_333_333) } else { Some(ratio * 100_000_000) }
}

/// `MSR_PLATFORM_INFO`(0xCE)가 SDM Vol4 에 **문서화된** 모델(family 6): Nehalem·Westmere(1A·1E·1F·25·2C·2E), Sandy Bridge(2A·2D), Ivy Bridge(3A·3E),
/// Haswell(3C·3F·45·46), Broadwell(3D·47·4F·56). Skylake 이후는 목록 표에 없어 읽지 않는다(그쪽은 CPUID 15h 가 있다).
pub const fn platform_info_documented(model: u32) -> bool {
    matches!(model, 0x1A | 0x1E | 0x1F | 0x25 | 0x2C | 0x2E | 0x2A | 0x2D | 0x3A | 0x3E | 0x3C | 0x3F | 0x45 | 0x46 | 0x3D | 0x47 | 0x4F | 0x56)
}

/// `MSR_PLATFORM_INFO` 를 읽어도 되는 조건: GenuineIntel · 가상 머신 아님 · family 6 · 문서화된 모델([`platform_info_documented`]).
pub fn platform_info_allowed(intel: bool, hypervisor: bool, family: u32, model: u32) -> bool {
    intel && !hypervisor && family == 6 && platform_info_documented(model)
}

/// `MSR_TEMPERATURE_TARGET`(0x1A2)가 SDM Vol4 에 **문서화된** 모델(family 6; 표 2-6·2-15·2-20·2-26·2-36·2-50·2-53·2-61):
/// Nehalem·Westmere(1A·1E·1F·25·2C·2E), Sandy Bridge(2A·2D), Ivy Bridge(3A·3E), Broadwell-D/E5v4(4F·56), Skylake-SP(55), Meteor Lake(AA),
/// Xeon Phi(57·85), Atom Silvermont 이후(37·4A·4C·4D·5A·5D·5C·5F·7A·86·96·9C).
/// **Haswell~Tiger Lake 클라이언트(3C·45·46·4E·5E·8E·9E·8C·8D 등)는 표에 없다** → 읽으면 `#GP` 위험이므로 읽지 않는다.
pub const fn temp_target_documented(model: u32) -> bool {
    matches!(
        model,
        0x1A | 0x1E | 0x1F | 0x25 | 0x2C | 0x2E | 0x2A | 0x2D | 0x3A | 0x3E | 0x4F | 0x56 | 0x55 | 0xAA | 0x57 | 0x85 | 0x37 | 0x4A | 0x4C | 0x4D | 0x5A | 0x5D | 0x5C | 0x5F | 0x7A | 0x86 | 0x96 | 0x9C
    )
}

/// TjMax(섭씨): 문서화된 모델이면 `read_target()`(MSR 0x1A2 읽기)의 비트 23:16, 아니면 **읽지 않고 100** 으로 가정.
pub fn tj_max_for(model: u32, read_target: impl FnOnce() -> u64) -> u32 {
    if temp_target_documented(model) { intel_tj_max(read_target()) } else { 100 }
}

/// AMD Zen(Family 17h·19h·1Ah)의 `SMN 0x59800`(Reported Temperature Control, 근거 Linux `k10temp.c`) → Tctl 밀리도(m°C).
/// 비트 31:21 × 0.125 °C, 비트 19(범위 선택) 이거나 비트 17:16 = 3 이면 −49 °C. 값이 0xFFFF_FFFF(PCI 오류 응답)이면 `None`.
pub fn amd_zen_tctl_mc(regval: u32) -> Option<i32> {
    if regval == 0xFFFF_FFFF {
        return None;
    }
    let mut t = (regval >> 21) as i32 * 125;
    if regval & (1 << 19) != 0 || (regval >> 16) & 3 == 3 {
        t -= 49_000;
    }
    Some(t)
}

/// AMD SMN 열 센서를 읽어도 되는 모델과 그 모델의 루트 컴플렉스(00:00.0) 장치 ID (`docs\AMD_열센서_SMN_모델별_20261128.md` 게이트 표).
/// 허용: Family 17h Model 60h(Renoir), 19h Model 50h~5Fh(Cezanne) → 1630, 19h Model 70h~7Fh(Phoenix) → 14E8.
/// 보류(`None`): 19h Model 40h·60h, 1Ah, 그 외 전부.
/// **근거 수준**: Phoenix 는 PPR 57019 가 SMN·비트 배치(TJ_SEL 포함)를 명시(확인됨). Cezanne 56569·Renoir 55922 는 PPR 이 0x59800 을 GPU 레지스터 공간 별칭으로만 적고
/// SMN 이라 쓰지 않으며 TJ_SEL 도 없음 → "SMN 으로 읽어도 된다"는 근거는 Linux `k10temp.c`·FreeBSD `amdsmn` 표(2차 자료)뿐. 인덱스/데이터 0x60/0x64 도 PPR 에서 못 찾음(Linux·FreeBSD·OpenBSD 소스).
pub const fn amd_smn_root_id(family: u32, model: u32) -> Option<u16> {
    match (family, model) {
        (0x17, 0x60) | (0x19, 0x50..=0x5F) => Some(0x1630),
        (0x19, 0x70..=0x7F) => Some(0x14E8),
        _ => None,
    }
}

/// 열 값의 근거 수준.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    /// PPR(또는 PPR + 실측)로 확인된 모델 — 00:00.0 장치 ID 일치까지 검사
    Confirmed,
    /// **대입(추정)**: PPR 이 없는 다른 Zen 모델에 비슷한 모델 값을 대입. 근거는 Linux `k10temp.c` 가 `ZEN_REPORTED_TEMP_CTRL_BASE 0x00059800` 을
    /// "Common for Zen CPU families (Family 17h, 19h and 1Ah)" 로 쓴다는 점뿐 — 루트 ID 검사 없음, 값 범위 검사로 대신한다.
    Analogous,
}

/// AMD 열 센서 읽기 계획: 확인된 모델이면 `(Confirmed, Some(루트 ID))`, 그 밖의 Zen(17h·19h·1Ah)이면 `(Analogous, None)`, Zen 이 아니면 `None`.
pub const fn amd_smn_plan(family: u32, model: u32) -> Option<(Evidence, Option<u16>)> {
    if let Some(id) = amd_smn_root_id(family, model) {
        return Some((Evidence::Confirmed, Some(id)));
    }
    // 19h/60h~6Fh: PPR 56713 Table 13 이 루트 컴플렉스 장치 ID 14D8h 를 명시(확인됨)하지만 0x59800 레지스터 자체는 PPR 에 없다(원문 검색 0건) → 대입 유지, ID 검사만 추가.
    if family == 0x19 && matches!(model, 0x60..=0x6F) {
        return Some((Evidence::Analogous, Some(0x14D8)));
    }
    // 19h/40h~4Fh(Rembrandt): 공개 PPR 없음 → 가장 가까운 공개 맵 56569(Cezanne, 19h/51h)를 대입. ID 검사 없음(FreeBSD 표 14B5 는 2차 자료라 쓰지 않음).
    match family {
        0x17 | 0x19 | 0x1A => Some((Evidence::Analogous, None)),
        _ => None,
    }
}

/// AMD SMN 열 센서를 읽어도 되는 조건: AuthenticAMD · 가상 머신 아님 · Zen family 17h/19h/1Ah([`amd_smn_plan`]). (Family 15h 는 0xB8/0xBC 와 다른 레지스터 — 여기서는 안 함.)
pub fn amd_smn_thermal_allowed(amd: bool, hypervisor: bool, family: u32, model: u32) -> bool {
    amd && !hypervisor && amd_smn_plan(family, model).is_some()
}

/// `SMN 0x59800` 읽은 값을 **이상값 검사** 후 Tctl(m°C)로: 0·0xFFFF_FFFF 는 값 없음, 결과가 −40~150 ℃ 밖이면 값 없음.
pub fn amd_tctl_checked(regval: u32) -> Option<i32> {
    if regval == 0 {
        return None;
    }
    let t = amd_zen_tctl_mc(regval)?;
    (-40_000..=150_000).contains(&t).then_some(t)
}

/// 읽은 AMD 온도와 근거 수준.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AmdTemp {
    pub tctl_mc: i32,
    pub evidence: Evidence,
}

/// 세 값의 가운데(중앙값). SMI 한 번이 끼어든 측정 하나를 버린다.
pub fn median3(mut v: [u64; 3]) -> u64 {
    v.sort_unstable();
    v[1]
}

/// 틱 수 `dtsc` 가 기준 시계 `dref` 틱(주파수 `ref_hz`) 동안 흘렀을 때의 TSC Hz. `dref == 0` 이면 `None`.
pub fn hz_from_pair(dtsc: u64, dref: u64, ref_hz: u64) -> Option<u64> {
    if dref == 0 {
        return None;
    }
    Some((u128::from(dtsc) * u128::from(ref_hz) / u128::from(dref)) as u64)
}

/// 두 값이 `permille`‰(천분율) 안에서 같은지.
pub fn agree(a: u64, b: u64, permille: u64) -> bool {
    a.abs_diff(b).saturating_mul(1000) <= a.max(b).saturating_mul(permille)
}

/// Stall(펌웨어 대기)은 "**최소** 그 시간"만 보장하므로 한 번 잰 값은 시간이 길게 잡혀 Hz 가 **크게** 나오는 쪽으로 틀린다
/// → 여러 번 중 TSC 가 **가장 적게** 흐른 것이 참값에 가장 가깝다. `stall_us` 마이크로초 동안 `min_dtsc` 틱 → Hz.
pub fn stall_hz_from_min(min_dtsc: u64, stall_us: u64) -> u64 {
    if stall_us == 0 {
        return 0;
    }
    (u128::from(min_dtsc) * 1_000_000 / u128::from(stall_us)) as u64
}

/// HPET `GCAP_ID` 상위 32비트(주기, 펨토초) → Hz. 규격: 0 이 아니고 0x05F5E100(100 ns) 이하여야 한다.
pub fn hpet_hz(period_fs: u32) -> Option<u64> {
    if period_fs == 0 || period_fs > 0x05F5_E100 {
        return None;
    }
    Some(1_000_000_000_000_000u64 / u64::from(period_fs))
}

/// 코어 간 TSC 편차 추정: 메인이 호출 전·후(`t0`,`t1`)에 읽고 그 사이 다른 코어가 읽은 값 `ap`.
/// 돌려주는 값 = (편차 추정, 불확실 폭) — 편차가 불확실 폭보다 크면 실제로 어긋난 것이고, 아니면 "측정 한계 안".
pub fn tsc_skew(t0: u64, t1: u64, ap: u64) -> (i64, u64) {
    let mid = t0 / 2 + t1 / 2;
    (ap.wrapping_sub(mid) as i64, t1.saturating_sub(t0) / 2)
}

// ------------------------------------------------------------------ MTRR

/// 가변 MTRR 쌍들(`(IA32_MTRR_PHYSBASEn, IA32_MTRR_PHYSMASKn)`)과 기본 형식(`IA32_MTRR_DEF_TYPE`)으로 물리 주소 `addr` 의 메모리 형식.
/// 0 UC · 1 WC · 4 WT · 5 WP · 6 WB. 겹침 규칙(SDM §11.11.4.1): UC 가 이기고, WT+WB 는 WT. 고정 범위(1 MiB 아래)는 안 봄.
/// MTRR 가 꺼져 있으면(DEF_TYPE 비트 11 = 0) 전부 UC.
pub fn mtrr_type_at(addr: u64, def_type: u64, pairs: &[(u64, u64)]) -> u8 {
    if def_type & (1 << 11) == 0 {
        return 0;
    }
    let (mut have, mut ty, mut wt, mut wb) = (false, 0xFFu8, false, false);
    for &(base, mask) in pairs {
        if mask & (1 << 11) == 0 {
            continue;
        }
        let m = mask & 0x000F_FFFF_FFFF_F000;
        if addr & m == base & m {
            let t = (base & 0xFF) as u8;
            if t == 0 {
                return 0;
            }
            have = true;
            wt |= t == 4;
            wb |= t == 6;
            if ty == 0xFF {
                ty = t;
            }
        }
    }
    if !have {
        return (def_type & 0xFF) as u8;
    }
    if wt && wb { 4 } else { ty }
}

/// 메모리 형식 이름(로그용).
pub const fn mem_type_name(t: u8) -> &'static str {
    match t {
        0 => "UC",
        1 => "WC",
        4 => "WT",
        5 => "WP",
        6 => "WB",
        _ => "?",
    }
}

// ------------------------------------------------------------------ 열 (읽기 전용 · 소비처 없음)

/// `IA32_THERM_STATUS`(0x19C): 비트 31 = 읽은 값 유효, 비트 22:16 = TjMax 아래로 몇 도(디지털 눈금). 유효하면 섭씨.
pub fn intel_core_temp_c(therm_status: u64, tj_max: u32) -> Option<i32> {
    if therm_status & (1 << 31) == 0 {
        return None;
    }
    let below = ((therm_status >> 16) & 0x7F) as i32;
    Some(tj_max as i32 - below)
}

/// `MSR_TEMPERATURE_TARGET`(0x1A2) 비트 23:16 = TjMax(섭씨). 0 이면 값이 없는 것으로 보고 100.
pub fn intel_tj_max(temperature_target: u64) -> u32 {
    let v = ((temperature_target >> 16) & 0xFF) as u32;
    if v == 0 { 100 } else { v }
}

/// Intel 열 센서 MSR(0x19C·0x1A2)을 **읽어도 되는** 조건: GenuineIntel · 가상 머신 아님(CPUID.1:ECX[31]=0) · CPUID.6:EAX[0](디지털 열 센서)
/// · family 6 이고 Nehalem 이후 모델(0x1A·0x1E·0x1F·0x25·0x2C·0x2E, 또는 0x2A 이상). 하나라도 어긋나면 읽지 않는다(`#GP` 방지).
pub fn intel_thermal_msr_allowed(intel: bool, hypervisor: bool, cpuid6_eax: u32, family: u32, model: u32) -> bool {
    intel && !hypervisor && cpuid6_eax & 1 != 0 && family == 6 && (matches!(model, 0x1A | 0x1E | 0x1F | 0x25 | 0x2C | 0x2E) || model >= 0x2A)
}

/// APERF/MPERF 를 읽어도 되는 조건: CPUID.6:ECX[0] 이고 가상 머신이 아님.
pub fn aperf_mperf_allowed(hypervisor: bool, cpuid6_ecx: u32) -> bool {
    !hypervisor && cpuid6_ecx & 1 != 0
}

/// 두 시점의 (APERF, MPERF) → 실제 동작 주파수 ÷ 기준(TSC) 주파수, 천분율(1000 = 기준과 같음). 열 제한(throttling)이 걸리면 1000 아래로 내려간다.
/// 단 Turbo 로 1000 을 넘는 것도 정상이므로 "내려갔다"는 것은 직전 값과의 비교로만 의미가 있다. MPERF 가 안 움직였으면 `None`.
pub fn perf_ratio_permille(a0: u64, m0: u64, a1: u64, m1: u64) -> Option<u32> {
    let dm = m1.wrapping_sub(m0);
    if dm == 0 {
        return None;
    }
    let da = a1.wrapping_sub(a0);
    Some((u128::from(da) * 1000 / u128::from(dm)).min(u128::from(u32::MAX)) as u32)
}

/// CPU 이름 글 ("12th Gen Intel(R) Core(TM) i7-12700H" 꼴, CPUID 0x80000002~4)을 `out` 에 쓰고 길이를 돌려준다 (없으면 0). 시스템 보기 성능 쪽 머리글.
#[cfg(all(target_arch = "x86_64", target_os = "uefi"))]
pub fn brand_string(out: &mut [u8; 48]) -> usize {
    use core::arch::x86_64::__cpuid;
    // SAFETY: CPUID 는 부작용이 없다.
    #[allow(unused_unsafe)]
    let max = unsafe { __cpuid(0x8000_0000).eax };
    if max < 0x8000_0004 {
        return 0;
    }
    for i in 0..3u32 {
        // SAFETY: 위에서 이 잎이 있음을 확인했다.
        #[allow(unused_unsafe)]
        let r = unsafe { __cpuid(0x8000_0002 + i) };
        for (j, w) in [r.eax, r.ebx, r.ecx, r.edx].into_iter().enumerate() {
            let o = (i as usize) * 16 + j * 4;
            out[o..o + 4].copy_from_slice(&w.to_le_bytes());
        }
    }
    let mut n = out.iter().position(|&b| b == 0).unwrap_or(48);
    while n > 0 && out[n - 1] == b' ' {
        n -= 1;
    }
    let lead = out[..n].iter().take_while(|&&b| b == b' ').count();
    out.copy_within(lead..n, 0);
    n - lead
}

/// 지금 코어의 `IA32_TSC_ADJUST`(0x3B — SDM Vol4 확인). CPUID.7.0:EBX[1] 이 있고 가상 머신이 아닐 때만 읽는다(없으면 `None`).
/// 코어별로 0 이 아닌 값/서로 다른 값이면 펌웨어가 코어 TSC 를 어긋나게 맞춘 것. 일꾼 코어에서도 불러도 된다(펌웨어를 안 부름).
#[cfg(all(target_arch = "x86_64", target_os = "uefi"))]
pub fn read_tsc_adjust() -> Option<i64> {
    use core::arch::x86_64::{__cpuid, __cpuid_count};
    // SAFETY: CPUID 는 부작용이 없다.
    #[allow(unused_unsafe)]
    let ok = unsafe { __cpuid(0).eax >= 7 && __cpuid_count(7, 0).ebx & 2 != 0 && __cpuid(1).ecx & (1 << 31) == 0 };
    if !ok {
        return None;
    }
    let (lo, hi): (u32, u32);
    // SAFETY: 위 CPUID 문을 통과한 뒤의 MSR 읽기(읽기 전용).
    unsafe { core::arch::asm!("rdmsr", in("ecx") 0x3Bu32, out("eax") lo, out("edx") hi, options(nomem, nostack, preserves_flags)) };
    Some(((u64::from(hi) << 32) | u64::from(lo)) as i64)
}

/// 입출력 전담으로 떼어 둘 코어: 메인과 **다른 물리 코어** 를 먼저 (같은 코어의 둘째 스레드는 메인과 힘을 나눠 씀).
/// `cands` = (처리기 번호, 물리 코어 (패키지, 코어) — 모르면 `None`) 을 번호 차례로, 메인과 못 쓰는 코어는 뺀 것
pub fn spare_core(main: Option<(u32, u32)>, cands: impl Iterator<Item = (usize, Option<(u32, u32)>)>) -> Option<usize> {
    let mut first = None;
    for (n, pc) in cands {
        if main.is_none() || pc != main {
            return Some(n);
        }
        first = first.or(Some(n));
    }
    first
}

