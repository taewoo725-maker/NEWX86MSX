// made in Kim.T.W. 수정일 : 2026-12-13
//! XP — Roland SC-88 계열의 PCM 파형·목소리·효과 DSP 칩 (목소리 64 개, 표본율 32000 Hz).
//!
//! 원본: gearmulator `source/ronaldo/custom_chips/xp/` (GPL-3.0). 이 칩의 연구는 NukeYKT 가 GP 칩을 밝혀 낸 것에서 시작했고,
//! 보간표는 InfoSecDJ·NukeYKT 의 조사다. 이 파일들은 그 C++ 를 Rust 로 옮긴 것이다 (SC-88 보드 `88lib/boards/sc88.cpp` 가 쓰는 길 위주).
//!
//! 원본과 다른 점 (동작 값은 같고 틀만 다름):
//! - `no_std`·힙 없음. 큰 배열은 구조체 안에 두고 `const fn new()` 로 만든다.
//! - 파형 롬을 들고 있지 않다. 롬을 읽는 호출(`host_read`·`host_read8`·`step`)이 [`WaveRoms`] 를 인자로 받는다.
//!   롬의 폭·뱅크 밀기 같은 설명은 [`Xp::map_wave_rom`] 으로 한 번 알려 준다 (원본 `mapWaveRom` 에서 데이터 포인터만 뺀 것).
//! - 인터럽트 콜백이 없다. [`Xp::irq_level`] 로 지금 선의 높낮이를 읽고, 선이 바뀐 순간을 놓치지 않으려면
//!   `host_read`·`host_write`·`step` 마다 [`Xp::take_irq_change`] 를 불러 `Some(level)` 이 나오면 CPU 핀에 전하면 된다.
//! - DSP 의 JIT 길(미리 번역) 은 옮기지 않았다. 풀이 길(naive) 이 기준이고, `Dsp::step` 은 낱말을 쓸 때 한 번 풀어 두는 빠른 길이다
//!   (결과는 비트까지 같다. 프로그램이 안 건드리는 IRAM 칸으로 가는 믹서 보내기를 프레임 앞에 한꺼번에 더하는 최적화도 같은 조건으로 넣었다).
//!
//! 큰 값이라 스택에 두지 말고 `static` 이나 보드 구조체 안에 둘 것. 크기는 [`Xp`] 약 270 KB (DSP 의 ERAM 256 KB 가 대부분).

mod chip;
mod common;
mod dsp;
mod host;
mod interp;
mod voice;

pub use dsp::{
    encode_bcd_packet, iram3_partition_count, Dsp, LinkBoard, LinkedHalf, DspRegs, DspState, MixerFrame, MixerSend, PendingEramRead, SerialBus,
    StepRequest, ALTERNATE_BCD_PACKING_3932, EXECUTION_SLOTS, ERAM_WORDS, IRAM_SLOTS, PROGRAM_SLOTS, SERIAL_BUSES,
    SERIAL_WORDS,
};

/// 목소리 수 (최대)
pub const MAX_VOICES: usize = 64;
/// 파형 롬 칩 선택선 수
pub const WAVE_CHIP_SELECTS: usize = 8;
/// 출력 가득 스케일 (24비트 부호 한쪽)
pub const OUTPUT_FULL_SCALE: i32 = 1 << 23;
/// 표본율 (SC-88 보드가 정한 값)
pub const SAMPLE_RATE: u32 = 32000;

/// 0x0000 파형 제어 레지스터의 비트
pub mod wave_control {
    /// 롬 뱅크 (아래 4비트)
    pub const BANK_MASK: u32 = 0x0000f;
    /// 롬 칩 선택 (3비트)
    pub const CHIP_SELECT_MASK: u32 = 0x00070;
    /// 시작 때: FCE-DPCM 지수 0 형식. 미리 채우기가 끝난 뒤에는 칩이 얹는 "생산자 살아 있음" 표지.
    pub const FCE_DPCM_EXPONENT0_OR_PRODUCER_LIVE: u32 = 0x00080;
    /// LDPCM 생산자 수정 (아직 따로 흉내 내지 않음)
    pub const LDPCM_PRODUCER_MODIFIER: u32 = 0x00100;
    /// 시작 때: LP 와 호환되는 비선형 DPCM 형식
    pub const LDPCM_FORMAT: u32 = 0x00200;
    /// 파형 엔진 정지
    pub const WAVE_ENGINE_HALT: u32 = 0x00400;
    /// 거꾸로 재생
    pub const REVERSE: u32 = 0x00800;
    /// 왕복 루프
    pub const ALTERNATE_LOOP: u32 = 0x01000;
    /// 왕복 중 지금 방향
    pub const DIRECTION_STATE: u32 = 0x02000;
    /// 루프 사건 이유 6 선택
    pub const LOOP_REASON6: u32 = 0x04000;
    /// 이 목소리의 IRQ 허용
    pub const IRQ_ENABLE: u32 = 0x08000;
    /// 루프 사건 막기 (두 번째 표지 단계)
    pub const LOOP_EVENT_INHIBIT: u32 = 0x10000;
    /// 루프 표지 첫 단계
    pub const LOOP_MARKER_FIRST_STAGE: u32 = 0x20000;
    /// 루프 표지 두 비트
    pub const LOOP_STATUS: u32 = 0x30000;
    /// 뮤트 상태
    pub const MUTE_STATUS: u32 = 0x40000;
    /// 뮤트 요청
    pub const MUTE_REQUEST: u32 = 0x80000;
    /// 생산자 막힘 표시 (두 비트)
    pub const PRODUCER_BLOCKED: u32 = 0xc0000;
}

/// 사건(인터럽트) 이유 번호
pub mod irq_reason {
    /// TVF-Q 끝
    pub const TVF_Q_TERMINAL: u8 = 0;
    /// TVF-F 끝
    pub const TVF_F_TERMINAL: u8 = 1;
    /// 음높이 끝
    pub const PITCH_TERMINAL: u8 = 2;
    /// 앰프 변조 끝
    pub const AMP_MOD_TERMINAL: u8 = 3;
    /// 앰프 끝
    pub const AMP_TERMINAL: u8 = 4;
    /// 재생 표지(루프)
    pub const PLAYBACK_MARKER: u8 = 5;
    /// 다른 재생 표지
    pub const ALTERNATE_PLAYBACK_MARKER: u8 = 6;
    /// 전체 파형 가져오기 압박
    pub const GLOBAL_WAVE_FETCH_PRESSURE: u8 = 7;
    /// 뮤트 전환
    pub const MUTE_TRANSITION: u8 = 8;
}

/// 0x2000 필터 설정의 비트 칸
pub mod filter_config {
    /// 짝의 주인 역할
    pub const PAIR_ROLE: u32 = 0x00010;
    /// 부스터
    pub const BOOSTER_MASK: u32 = 0x000c0;
    /// 짝의 두 번째 필터 모드
    pub const PAIRED_SECOND_MODE_MASK: u32 = 0x00300;
    /// 필터 모드
    pub const MODE_MASK: u32 = 0x00c00;
    /// 짝 구조
    pub const STRUCTURE_MASK: u32 = 0x0f000;
}

/// 호스트 주소 (0x0000~0x3fff 창)
pub mod host_address {
    /// 파형 제어
    pub const WAVE_CONTROL_0000: u16 = 0x0000;
    /// 현재 표본 주소
    pub const SAMPLE_CURRENT_0100: u16 = 0x0100;
    /// 루프 주소
    pub const SAMPLE_LOOP_0200: u16 = 0x0200;
    /// 끝 주소
    pub const SAMPLE_END_0300: u16 = 0x0300;
    /// 파형 가져오기 상태
    pub const WAVE_FETCH_STATE_0400: u16 = 0x0400;
    /// 파형 원형 버퍼 (여덟 칸)
    pub const WAVE_BUFFER_0800: u16 = 0x0800;
    /// DPCM 누산
    pub const DPCM_ACCUMULATOR_0C00: u16 = 0x0c00;
    /// 음높이 걸음
    pub const PITCH_INCREMENT_0D00: u16 = 0x0d00;
    /// 주소 소수부
    pub const ADDRESS_FRACTION_0E00: u16 = 0x0e00;
    /// 재생 상태·설정
    pub const PLAYBACK_STATE_CONFIG_1000: u16 = 0x1000;
    /// TVF-Q 목적지
    pub const TVF_Q_DESTINATION_1100: u16 = 0x1100;
    /// 음높이 목적지
    pub const PITCH_DESTINATION_1200: u16 = 0x1200;
    /// TVF-F 목적지
    pub const TVF_F_DESTINATION_1300: u16 = 0x1300;
    /// 앰프 변조 목적지
    pub const AMP_MOD_DESTINATION_1400: u16 = 0x1400;
    /// 앰프 목적지
    pub const AMP_DESTINATION_1500: u16 = 0x1500;
    /// TVF-Q 램프
    pub const TVF_Q_RAMP_1600: u16 = 0x1600;
    /// 음높이 램프
    pub const PITCH_RAMP_1700: u16 = 0x1700;
    /// TVF-F 램프
    pub const TVF_F_RAMP_1800: u16 = 0x1800;
    /// 앰프 변조 램프
    pub const AMP_MOD_RAMP_1900: u16 = 0x1900;
    /// 앰프 램프
    pub const AMP_RAMP_1A00: u16 = 0x1a00;
    /// 음높이 현재값
    pub const PITCH_CURRENT_1B00: u16 = 0x1b00;
    /// TVF-F 현재값
    pub const TVF_F_CURRENT_1C00: u16 = 0x1c00;
    /// 앰프 변조 현재값
    pub const AMP_MOD_CURRENT_1D00: u16 = 0x1d00;
    /// 앰프 현재값
    pub const AMP_CURRENT_1E00: u16 = 0x1e00;
    /// 필터 설정
    pub const FILTER_CONFIG_2000: u16 = 0x2000;
    /// TVF-Q 현재값
    pub const TVF_Q_CURRENT_2100: u16 = 0x2100;
    /// TVF-F 계수
    pub const TVF_F_COEFFICIENT_2200: u16 = 0x2200;
    /// 합친 앰프
    pub const COMBINED_AMP_2300: u16 = 0x2300;
    /// 음높이 걸음(선형)
    pub const PITCH_STEP_2400: u16 = 0x2400;
    /// TVF-F 걸음
    pub const TVF_F_STEP_2500: u16 = 0x2500;
    /// 앰프 걸음
    pub const AMP_STEP_2600: u16 = 0x2600;
    /// TVA 이득
    pub const TVA_GAIN_2700: u16 = 0x2700;
    /// 필터 밴드패스 상태
    pub const FILTER_BP_2800: u16 = 0x2800;
    /// 필터 로우패스 상태
    pub const FILTER_LP_2900: u16 = 0x2900;
    /// 필터 출력
    pub const FILTER_OUTPUT_2A00: u16 = 0x2a00;
    /// CRAM (DSP 계수)
    pub const CRAM_2C00: u16 = 0x2c00;
    /// IRAM1
    pub const IRAM1_3000: u16 = 0x3000;
    /// IRAM2
    pub const IRAM2_3100: u16 = 0x3100;
    /// IRAM3
    pub const IRAM3_3200: u16 = 0x3200;
    /// IRAM3 목표
    pub const IRAM3_TARGETS_3300: u16 = 0x3300;
    /// PRAM (DSP 프로그램)
    pub const PRAM_3400: u16 = 0x3400;
    /// 목소리 리셋 (놓기) 마스크
    pub const VOICE_RESET_3900: u16 = 0x3900;
    /// 파형 롬 설명자
    pub const WAVE_ROM_CONFIG_3908: u16 = 0x3908;
    /// 읽기 래치 아래 16비트
    pub const READBACK_LOW_3910: u16 = 0x3910;
    /// 읽기 래치 위 16비트
    pub const READBACK_HIGH_3912: u16 = 0x3912;
    /// 가장 높은 목소리 번호
    pub const HIGHEST_VOICE_3914: u16 = 0x3914;
    /// DSP 제어
    pub const DSP_CONTROL_3916: u16 = 0x3916;
    /// 인터럽트 상태 (읽기) · 허용 마스크 (쓰기)
    pub const IRQ_STATUS_CONFIG_3918: u16 = 0x3918;
    /// 인터럽트 확인 (읽으면 선이 내려감)
    pub const IRQ_ACKNOWLEDGE_391A: u16 = 0x391a;
    /// 읽기 상태
    pub const READBACK_STATUS_391C: u16 = 0x391c;
    /// 파형 롬 쪽(page)
    pub const WAVE_ROM_PAGE_3920: u16 = 0x3920;
    /// 파형 롬 뱅크
    pub const WAVE_ROM_BANK_3922: u16 = 0x3922;
    /// 직렬 오디오 설정 0
    pub const SERIAL_AUDIO0_3924: u16 = 0x3924;
    /// 직렬 오디오 설정 1
    pub const SERIAL_AUDIO1_3926: u16 = 0x3926;
    /// IRAM3 램프 비율 (네 개)
    pub const IRAM3_RAMP_RATES_3928: u16 = 0x3928;
    /// 진단 선택
    pub const DIAGNOSTIC_SELECT_3930: u16 = 0x3930;
    /// 직렬 형식
    pub const SERIAL_FORMAT_3932: u16 = 0x3932;
    /// 목소리 창 선택
    pub const VOICE_WINDOW_SELECT_3934: u16 = 0x3934;
    /// 목소리 창 (한 목소리의 레지스터를 줄지어 보임)
    pub const VOICE_WINDOW_3940: u16 = 0x3940;
    /// 목소리 창 끝
    pub const VOICE_WINDOW_END_39F0: u16 = 0x39f0;
    /// 믹서 창
    pub const VOICE_MIXER_WINDOW_39F8: u16 = 0x39f8;
    /// 믹서 창 끝
    pub const VOICE_MIXER_WINDOW_END_3A00: u16 = 0x3a00;
    /// 믹서 (목소리마다 보내기 네 개)
    pub const MIXER_A_3A00: u16 = 0x3a00;
    /// 파형 롬 들창
    pub const WAVE_ROM_APERTURE_3C00: u16 = 0x3c00;
}

/// 목소리가 시작해 도는 단계
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoicePhase {
    /// 놓이지 않음
    Parked,
    /// 미리 채우기 차례
    Preload,
    /// 초기화 차례
    Initialize,
    /// 시작하는 중
    Starting,
    /// 돌고 있음
    Running,
}

/// 파형 표본 형식 (시작 때 정해져 목소리가 도는 내내 고정)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleFormat {
    /// 기본: 부호 있는 가수 + 롬의 지수 니블
    FceDpcm,
    /// 비트 7 시작: 지수 0 으로 치는 FCE-DPCM
    FceDpcmExponent0,
    /// 비트 9 시작: LP 와 같은 비선형 부호 있는 바이트 DPCM
    Ldpcm,
}

/// 목소리 하나의 상태. 이름 끝의 숫자가 그 레지스터가 보이는 호스트 주소 뱅크다.
#[derive(Clone, Copy, Debug)]
pub struct VoiceState {
    /// 0x0000 파형 제어 (20비트)
    pub wave_control_0000: u32,
    /// 0x0100 현재 주소
    pub sample_current_0100: u32,
    /// 0x0200 루프 주소
    pub sample_loop_0200: u32,
    /// 0x0300 끝 주소
    pub sample_end_0300: u32,
    /// 0x0400 가져오기 상태 (아래 16비트 지수 니블 네 개, 위 4비트 FIFO 포인터)
    pub wave_fetch_state_0400: u32,
    /// 0x0800 파형 원형 버퍼 (12비트 칸 8 개)
    pub wave_circular_buffer_0800: [u16; 8],
    /// 0x0c00 DPCM 누산 (18비트)
    pub dpcm_accumulator_0c00: u32,
    /// 0x0d00 음높이 걸음
    pub pitch_increment_0d00: u32,
    /// 0x0e00 주소 소수부 (쪼개 담은 위상)
    pub address_fraction_0e00: u32,
    /// 0x1000 재생 상태·설정
    pub playback_state_config_1000: u32,
    /// 0x1100 TVF-Q 목적지
    pub tvf_q_destination_1100: u32,
    /// 0x1200 음높이 목적지
    pub pitch_destination_1200: u32,
    /// 0x1300 TVF-F 목적지
    pub tvf_f_destination_1300: u32,
    /// 0x1400 앰프 변조 목적지
    pub amp_mod_destination_1400: u32,
    /// 0x1500 앰프 목적지
    pub amp_destination_1500: u32,
    /// 0x1600 TVF-Q 램프 제어
    pub tvf_q_ramp_1600: u32,
    /// 0x1700 음높이 램프 제어
    pub pitch_ramp_1700: u32,
    /// 0x1800 TVF-F 램프 제어
    pub tvf_f_ramp_1800: u32,
    /// 0x1900 앰프 변조 램프 제어
    pub amp_mod_ramp_1900: u32,
    /// 0x1a00 앰프 램프 제어
    pub amp_ramp_1a00: u32,
    /// 0x1b00 음높이 현재값
    pub pitch_current_1b00: u32,
    /// 0x1c00 TVF-F 현재값
    pub tvf_f_current_1c00: u32,
    /// 0x1d00 앰프 변조 현재값
    pub amp_mod_current_1d00: u32,
    /// 0x1e00 앰프 현재값
    pub amp_current_1e00: u32,
    /// 0x2000 필터 설정
    pub filter_config_2000: u32,
    /// 0x2100 TVF-Q 현재값
    pub tvf_q_current_2100: u32,
    /// 0x2200 TVF-F 계수
    pub tvf_f_coefficient_2200: u32,
    /// 0x2300 합친 앰프
    pub combined_amp_2300: u32,
    /// 0x2400 음높이 선형 걸음
    pub pitch_step_2400: u32,
    /// 0x2500 TVF-F 선형 걸음
    pub tvf_f_step_2500: u32,
    /// 0x2600 앰프 선형 걸음 (줄기에서는 누산)
    pub amp_step_2600: u32,
    /// 0x2700 TVA 이득 (16비트)
    pub tva_gain_2700: u16,
    /// 0x2800 필터 밴드패스 상태 (24비트)
    pub filter_bp_2800: u32,
    /// 0x2900 필터 로우패스 상태
    pub filter_lp_2900: u32,
    /// 0x2a00 필터 출력
    pub filter_output_2a00: u32,
    /// 0x3a00 믹서 보내기 네 개 (아래 6비트 목적지, 위 10비트 레벨)
    pub mixer_3a00: [u16; 4],
    /// 0x3900 마스크로 쓴 마지막 비트에서 "놓음" 이 커밋되었나
    pub reset_released: bool,
    /// 0x3900 마스크로 마지막에 쓴 비트
    pub reset_shadow: bool,
    /// 잡히지 않은 곡선 2 쓰기가 앰프 서비스를 기다리나
    pub amp_curve2_entry_pending: bool,
    /// 시작 단계 (0x1000 의 16~17 비트 둘레의 하위 상태)
    pub phase: VoicePhase,
    /// 시작 때 정해진 표본 형식
    pub format: SampleFormat,
}

impl VoiceState {
    /// 전부 0 인 처음 상태
    pub const fn new() -> Self {
        VoiceState {
            wave_control_0000: 0,
            sample_current_0100: 0,
            sample_loop_0200: 0,
            sample_end_0300: 0,
            wave_fetch_state_0400: 0,
            wave_circular_buffer_0800: [0; 8],
            dpcm_accumulator_0c00: 0,
            pitch_increment_0d00: 0,
            address_fraction_0e00: 0,
            playback_state_config_1000: 0,
            tvf_q_destination_1100: 0,
            pitch_destination_1200: 0,
            tvf_f_destination_1300: 0,
            amp_mod_destination_1400: 0,
            amp_destination_1500: 0,
            tvf_q_ramp_1600: 0,
            pitch_ramp_1700: 0,
            tvf_f_ramp_1800: 0,
            amp_mod_ramp_1900: 0,
            amp_ramp_1a00: 0,
            pitch_current_1b00: 0,
            tvf_f_current_1c00: 0,
            amp_mod_current_1d00: 0,
            amp_current_1e00: 0,
            filter_config_2000: 0,
            tvf_q_current_2100: 0,
            tvf_f_coefficient_2200: 0,
            combined_amp_2300: 0,
            pitch_step_2400: 0,
            tvf_f_step_2500: 0,
            amp_step_2600: 0,
            tva_gain_2700: 0,
            filter_bp_2800: 0,
            filter_lp_2900: 0,
            filter_output_2a00: 0,
            mixer_3a00: [0; 4],
            reset_released: false,
            reset_shadow: false,
            amp_curve2_entry_pending: false,
            phase: VoicePhase::Parked,
            format: SampleFormat::FceDpcm,
        }
    }
}

impl Default for VoiceState {
    fn default() -> Self {
        Self::new()
    }
}

/// 파형 롬 폭
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhysicalWaveRomWidth {
    /// 8비트 롬
    Bits8,
    /// 16비트 롬
    Bits16,
}

/// 칩 선택선 하나의 롬 설명 (데이터는 빼고, 데이터는 호출마다 [`WaveRoms`] 로 받는다)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RomConfig {
    /// 16비트 롬인가
    pub wide: bool,
    /// 호스트 들창(0x3922) 뱅크 밀기. SC-8850 은 0/4/8/C 라서 2, 나머지는 0.
    pub aperture_bank_shift: u8,
    /// 목소리 설명자(0x0000) 뱅크 밀기. SC-8850 은 0/1/2/3 이라 0.
    pub voice_bank_shift: u8,
}

impl RomConfig {
    const fn new() -> Self {
        RomConfig { wide: false, aperture_bank_shift: 0, voice_bank_shift: 0 }
    }
}

/// 파형 롬 데이터: 칩 선택선마다 한 조각 (비어 있으면 안 꽂힘, 읽으면 0). 값은 빌려 쓰는 조각이라 가볍게 복사된다.
#[derive(Clone, Copy)]
pub struct WaveRoms<'a> {
    /// 칩 선택선 0~7 의 롬 조각
    pub cs: [&'a [u8]; WAVE_CHIP_SELECTS],
}

impl<'a> WaveRoms<'a> {
    /// 롬이 하나도 없는 상태
    pub const EMPTY: WaveRoms<'static> = WaveRoms { cs: [&[]; WAVE_CHIP_SELECTS] };

    /// 한 덩어리 롬을 `chunk` 바이트씩 칩 선택선 0, 1, 2... 에 나눠 건다.
    /// SC-88 은 8 MiB 를 2 MiB(0x200000) 씩 4 조각, SC-88Pro 는 4 MiB(0x400000) 씩, SC-8850 은 4 MiB 씩 8 조각이다.
    /// 끝 조각이 모자라면 남은 만큼만 건다.
    pub fn from_chunks(rom: &'a [u8], chunk: usize) -> Self {
        let mut cs: [&'a [u8]; WAVE_CHIP_SELECTS] = [&[]; WAVE_CHIP_SELECTS];
        if chunk == 0 {
            return WaveRoms { cs };
        }
        let mut i = 0;
        while i < WAVE_CHIP_SELECTS {
            let start = i * chunk;
            if start >= rom.len() {
                break;
            }
            let end = if start + chunk < rom.len() { start + chunk } else { rom.len() };
            cs[i] = &rom[start..end];
            i += 1;
        }
        WaveRoms { cs }
    }
}

/// 칩 전체 레지스터와 인터럽트 상태 (목소리·DSP 는 따로)
#[derive(Clone)]
pub struct Regs {
    /// 읽기 래치 (0x3910·0x3912 로 읽음)
    pub readback_latch: u32,
    /// 넓은 레지스터 쓰기의 앞 16비트 래치
    pub wide_write_latch: u16,
    /// 가장 높은 목소리 번호 (처음 63)
    pub highest_voice: u16,
    /// 사건 상태: 위 바이트 목소리 번호, 아래 바이트 이유
    pub irq_status: u16,
    /// 사건 허용 마스크 (이유 번호마다 한 비트)
    pub irq_config_mask: u16,
    /// 0x391a 로 읽혀 나가는 값
    pub irq_acknowledge: u16,
    /// 이번 프레임 걸음에 막힌 사건이 있었나 (진단용)
    pub irq_blocked_event: bool,
    /// 칩 선택선마다 롬 설명자 (비트 0: 16비트 가져오기, 비트 1: 표본 해석 변경)
    pub wave_rom_config: [u8; WAVE_CHIP_SELECTS],
    /// 롬 들창의 쪽(page)
    pub wave_rom_page: u16,
    /// 롬 들창의 뱅크·칩 선택
    pub wave_rom_bank: u16,
    /// 직렬 오디오 설정 (0x3924, 0x3926)
    pub serial_audio_config: [u16; 2],
    /// 0x3930
    pub diagnostic_select_3930: u16,
    /// 0x3932: 비트 5 가 XP3 에서 B/C/D 물리 묶음을 고른다
    pub serial_format_3932: u16,
    /// 목소리 창 선택 (쓰기 전용)
    pub voice_window_select_3934: u8,
    /// DSP 제어 (비트 2 프로그램 돎, 비트 1 직렬 입력, 비트 0 직렬 출력)
    pub dsp_control: u16,
    /// IRAM3 램프 비율 네 개
    pub iram3_ramp_rates: [u16; 4],
    /// 자유롭게 도는 제어/램프 위상 (목소리 리셋이 멈추지 않음)
    pub sample_clock: u64,
    /// 인터럽트 선 (레벨). 0x391a 를 읽으면 내려간다.
    pub interrupt: bool,
    /// 칩 선택선마다 롬 설명 (리셋해도 그대로 — 보드 배선)
    pub rom_cfg: [RomConfig; WAVE_CHIP_SELECTS],
    irq_event_accepted_this_step: bool,
}

impl Regs {
    /// 처음 상태 (`rom_cfg` 는 8비트 폭·밀기 0)
    pub const fn new() -> Self {
        Regs {
            readback_latch: 0,
            wide_write_latch: 0,
            highest_voice: (MAX_VOICES - 1) as u16,
            irq_status: 0,
            irq_config_mask: 0,
            irq_acknowledge: 0,
            irq_blocked_event: false,
            wave_rom_config: [0; WAVE_CHIP_SELECTS],
            wave_rom_page: 0,
            wave_rom_bank: 0,
            serial_audio_config: [0; 2],
            diagnostic_select_3930: 0,
            serial_format_3932: 0,
            voice_window_select_3934: 0,
            dsp_control: 0,
            iram3_ramp_rates: [0; 4],
            sample_clock: 0,
            interrupt: false,
            rom_cfg: [RomConfig::new(); WAVE_CHIP_SELECTS],
            irq_event_accepted_this_step: false,
        }
    }

    /// 보드 배선(`rom_cfg`)만 남기고 처음 상태로
    fn reset_keeping_wiring(&mut self) {
        let cfg = self.rom_cfg;
        *self = Regs::new();
        self.rom_cfg = cfg;
    }
}

impl Default for Regs {
    fn default() -> Self {
        Self::new()
    }
}

/// XP 칩 본체
#[derive(Clone)]
pub struct Xp {
    /// 목소리 64 개
    pub voices: [VoiceState; MAX_VOICES],
    /// 효과 DSP
    pub dsp: Dsp,
    /// 칩 전체 레지스터·인터럽트
    pub regs: Regs,
    frame: MixerFrame,
    frame_voices: usize,
    host_write_bytes: [u8; 0x4000],
    host_read_word: u16,
    host_read_address: u16,
    irq_line: bool,
    irq_reported: bool,
}

impl Default for Xp {
    fn default() -> Self {
        Self::new()
    }
}

impl Xp {
    /// 지금 소리를 내고 있는 목소리 수 (앞면 VOICES 표시용 읽기 전용 값). 돌고 있고(`Running`) 뮤트·정지가 아니며
    /// 앰프가 0 이 아닌 목소리를 센다. 놓은 뒤 꼬리(릴리스)도 앰프가 0 이 되기 전까지는 센다. 소리 계산은 건드리지 않고 64 칸을 훑기만 한다.
    pub fn active_voices(&self) -> u8 {
        let busy = wave_control::MUTE_STATUS | wave_control::WAVE_ENGINE_HALT;
        let n = self.voices.iter().filter(|v| v.phase == VoicePhase::Running && v.wave_control_0000 & busy == 0 && v.amp_current_1e00 >> 1 != 0).count();
        n as u8
    }

    /// 처음 상태 (원본 `XP()`). 약 270 KB 라서 `static` 이나 보드 구조체 안에서 만들 것.
    pub const fn new() -> Self {
        Xp {
            voices: [VoiceState::new(); MAX_VOICES],
            dsp: Dsp::new(),
            regs: Regs::new(),
            frame: [[MixerSend { destination: 0, contribution: 0 }; 4]; 64],
            frame_voices: 0,
            host_write_bytes: [0; 0x4000],
            host_read_word: 0,
            host_read_address: 0xffff,
            irq_line: false,
            irq_reported: false,
        }
    }

    /// 전원 리셋. 롬 설명(`map_wave_rom`)은 보드 배선이라 그대로 남고, 나머지는 처음으로 돌아간다 (DSP 프로그램·ERAM 포함).
    /// 인터럽트 선이 서 있었으면 [`Xp::take_irq_change`] 가 `Some(false)` 를 한 번 돌려준다. 제자리에서 하므로 스택을 쓰지 않는다.
    pub fn reset(&mut self) {
        for v in self.voices.iter_mut() {
            *v = VoiceState::new();
        }
        self.dsp.clear();
        self.regs.reset_keeping_wiring();
        self.host_write_bytes.fill(0);
        self.host_read_word = 0;
        self.host_read_address = 0xffff;
        self.irq_line = false;
        self.frame_voices = 0;
    }

    /// 칩 선택선 하나의 롬 설명을 정한다 (원본 `mapWaveRom` 의 데이터를 뺀 것). 뱅크 밀기는 3 이하로 줄여 쓴다.
    pub fn map_wave_rom(&mut self, chip_select: usize, width: PhysicalWaveRomWidth, aperture_bank_shift: u8, voice_bank_shift: u8) {
        if chip_select >= WAVE_CHIP_SELECTS {
            return;
        }
        self.regs.rom_cfg[chip_select] = RomConfig {
            wide: width == PhysicalWaveRomWidth::Bits16,
            aperture_bank_shift: aperture_bank_shift.min(3),
            voice_bank_shift: voice_bank_shift.min(3),
        };
    }

    /// 인터럽트 선의 지금 높낮이 (`0x391a` 를 읽으면 내려간다). 보드가 포트 비트로 되읽는 값(활성 낮음)이 이것이다.
    pub fn interrupt_state(&self) -> bool {
        self.regs.interrupt
    }

    /// CPU 핀에 이미 전한 값과 달라졌으면 새 높낮이를 `Some` 으로 돌려주고 "전했음" 으로 기록한다.
    /// `host_read`·`host_write`·`step`·`reset` 뒤에 부르면 원본 콜백이 불리던 때마다 정확히 한 번씩 변화가 나온다.
    pub fn take_irq_change(&mut self) -> Option<bool> {
        if self.irq_line != self.irq_reported {
            self.irq_reported = self.irq_line;
            Some(self.irq_line)
        } else {
            None
        }
    }

    /// CPU 핀에 마지막으로 전해진(전할) 선 높낮이
    pub fn irq_level(&self) -> bool {
        self.irq_line
    }

    fn update_interrupt_line(&mut self) {
        self.irq_line = self.regs.interrupt;
    }

    /// 표본 하나(1/32000 초)를 만든다: 목소리 → 믹서 → DSP. 결과는 [`Xp::output_frame`] 으로 읽는다.
    pub fn step(&mut self, roms: &WaveRoms) {
        self.step_voices(roms);
        self.step_dsp();
    }

    /// [`Xp::step`] 의 앞 절반: 목소리와 믹서 준비. DSP 의 직렬 입력은 보지 않으므로, 그 입력을 만드는 일(SC-8820 의 LSP)과 동시에 해도 된다.
    /// 직렬 입력은 이 뒤, [`Xp::step_dsp`] 앞에 넣어도 `step` 앞에 넣은 것과 같다.
    pub fn step_voices(&mut self, roms: &WaveRoms) {
        self.prepare_sample(roms);
    }

    /// [`Xp::step`] 의 뒤 절반: DSP 한 표본과 마무리 (`step_voices` 다음에)
    pub fn step_dsp(&mut self) {
        let request = self.dsp_step_request();
        self.dsp.step(&request, Some(&self.frame));
        self.finish_sample();
    }

    /// 직렬 링크로 이어진 XP 두 개를 한 프레임 진행 (SC-8850 용). 두 칩의 목소리·믹서를 먼저 준비한 뒤
    /// DSP 를 한 칸씩 나란히 돌려 같은 프레임의 직렬 낱말이 상대에게 보이게 한다.
    pub fn step_linked(a: &mut Xp, b: &mut Xp, a_roms: &WaveRoms, b_roms: &WaveRoms) {
        a.prepare_sample(a_roms);
        b.prepare_sample(b_roms);
        Self::step_linked_dsp(a, b);
    }

    /// [`Xp::step_linked`] 의 뒤 절반: 두 칩이 모두 [`Xp::step_voices`] 를 마친 다음에 부른다 (XV-3080).
    /// 앞 절반(목소리·믹서 준비)은 칩마다 자기 것만 만지므로 두 칩을 다른 코어에서 나란히 해도 결과가 비트까지 같다.
    /// 이 뒤 절반은 DSP 를 칸마다 엇갈려 돌리므로 나눌 수 없다.
    pub fn step_linked_dsp(a: &mut Xp, b: &mut Xp) {
        let a_request = a.dsp_step_request();
        let b_request = b.dsp_step_request();
        Dsp::step_linked(&mut a.dsp, &a_request, Some(&a.frame), &mut b.dsp, &b_request, Some(&b.frame));
        a.finish_sample();
        b.finish_sample();
    }

    /// [`Xp::step_linked`] 를 두 코어로: XP0 의 목소리 준비와 DSP 는 도우미 하나에서, XP1 의 것은 이 코어에서 동시에 돌린다 (비트까지 같다).
    /// 표본마다 일을 한 번만 건넨다 (목소리와 DSP 를 따로 건네면 코어 사이 오가는 값이 두 배). 목소리 준비는 칩마다 자기 것만 만지고,
    /// 두 칩의 DSP 는 칸마다 A 줄 낱말을 주고받으므로 상대가 낼 낱말을 읽을 칸에서만 상대 진행을 붙어 기다린다 (`board` 로).
    /// 도우미가 없으면 아무것도 하지 않고 `false` — 그때는 [`Xp::step_linked`] 를 부른다.
    pub fn step_linked_par(a: &mut Xp, b: &mut Xp, a_roms: &WaveRoms, b_roms: &WaveRoms, board: &LinkBoard, par: &dyn crate::sc8850::par::ParRun) -> bool {
        if par.helpers() == 0 {
            return false;
        }
        board.clear();
        let (mut ha, mut hb) = (None, None);
        let ok = {
            let mut job = || {
                a.prepare_sample(a_roms);
                let request = a.dsp_step_request();
                ha = Some(a.dsp.linked_half(&request, Some(&a.frame), board, 0));
            };
            let mut main = || {
                b.prepare_sample(b_roms);
                let request = b.dsp_step_request();
                hb = Some(b.dsp.linked_half(&request, Some(&b.frame), board, 1));
            };
            par.try_par(&mut [&mut job], &mut main)
        };
        let (Some(ha), Some(hb)) = (ha, hb) else {
            debug_assert!(!ok);
            return false;
        };
        Dsp::linked_half_finish(&mut a.dsp, &ha, &mut b.dsp, &hb, board);
        a.finish_sample();
        b.finish_sample();
        true
    }

    /// SC-88 보드가 읽는 출력: C 줄에 낱말이 둘 이상 실렸으면 (왼쪽, 오른쪽) 24비트 부호 값, 아니면 (0, 0).
    pub fn output_frame(&self) -> (i32, i32) {
        if self.dsp.serial_output_count(SerialBus::C) >= 2 {
            let bus = self.dsp.serial_output(SerialBus::C);
            (bus[0], bus[1])
        } else {
            (0, 0)
        }
    }
}

