// made in Kim.T.W. 수정일 : 2026-12-13
//! SC-8850 의 두 XP 칩을 두 코어에 나눠 돌리는 길 ([`ParRun`]). 이 크레이트는 코어도 스레드도 모른다 —
//! 껍데기가 일꾼 코어 풀로 구현해 [`super::synth::Sc8850Synth::set_par`] 에 끼운다. 안 끼우면 [`SerialRun`] 처럼 늘 혼자(차례로) 한다.
//!
//! 왜 표본마다인가 (프레임 통째로 나눌 수 없는 까닭):
//! * SH-2 펌웨어는 XP 레지스터(0x391a 인터럽트 원인, 목소리 위치·앰프 따위)를 표본 사이사이에 읽고, XP 의 IRQ 선은 XP 가 한 표본을
//!   돌린 직후 CPU 핀에 닿는다. 그래서 CPU(n+1) 은 XP(n) 의 결과를 봐야 한다. 쓰기 기록을 모아 두었다가 나중에 되풀이하는 방식은 비트가 달라진다.
//! * 두 XP 는 직렬 낱말을 한 표본씩 늦춰 주고받는다. XP0(n) 은 XP1(n-1)·LSP(n-1) 을, XP1(n) 은 XP0(n-1) 을 받는다.
//!   그래서 같은 표본의 XP0(n) 과 XP1(n) 은 서로 만지는 값이 하나도 없다 — 이 둘만 나란히 돌릴 수 있다 (파형 롬은 읽기 전용).
//!
//! 나눌 수 있는 일이 셋 이상이면 [`ParRun::helpers`] 만큼 [`ParRun::try_par`] 로 나눈다 (껍데기는 남는 일꾼을 모두 도우미로 붙인다).
//!
//! 쓰는 법 (껍데기): `Fork::join(칸, job, main)` 을 그대로 `par2` 에 이어 준다. 일꾼이 없거나 코어가 모자라면 `job` 다음에 `main` 을 차례로 하면 된다 (결과는 같다).

/// 두 일을 동시에 한 뒤 둘 다 끝나면 돌아온다. 두 일은 서로 다른 값만 만진다 (그래서 어느 순서로 해도, 동시에 해도 결과가 같다).
pub trait ParRun {
    /// `job` 은 다른 코어(일꾼) 하나에서, `main` 은 이 코어에서 동시에 한다. 일꾼이 없으면 차례로 한다.
    /// 불릴 때마다 표본 하나(1/32000 초)어치라서 재빨라야 한다 — 코어를 깨우는 길보다 붙어 기다리는 길이 맞다.
    fn par2(&self, job: &mut (dyn FnMut() + Send), main: &mut dyn FnMut());
    /// 렌더 묶음(한 프레임)을 시작한다 — 일꾼에 맡긴 쪽이 부른다 (도우미를 붙어 기다리게 하는 구현이 씀). 기본은 아무것도 안 함
    fn begin(&self) {}
    /// 렌더 묶음이 끝났다 — 도우미를 놓아 준다. 기본은 아무것도 안 함
    fn end(&self) {}
    /// 지금 붙어 기다리는 도우미 일꾼 수 (`begin` 과 `end` 사이에서 줄지 않는다). 음원은 이 수만큼 일을 나눈다 — 기본 0 (혼자)
    fn helpers(&self) -> usize {
        0
    }
    /// `jobs[i]` 를 도우미 i 에서, `main` 을 이 코어에서 **모두 동시에** 돌리고 다 끝나면 `true`.
    /// 도우미가 `jobs.len()` 개 없으면 아무것도 하지 않고 `false` (부른 쪽이 혼자 하는 길로 간다).
    /// 서로의 진행을 붙어 기다리는 일(이은 두 XP 의 DSP, [`crate::sc88::xp::Dsp::linked_half`])은 이것으로만 나눈다 — 차례로 하면 멈추므로.
    fn try_par(&self, _jobs: &mut [&mut (dyn FnMut() + Send)], _main: &mut dyn FnMut()) -> bool {
        false
    }
}

/// 늘 혼자 하는 기본 길: `job` 다음에 `main`. 예전 순서(XP0 다음 XP1) 그대로다.
#[derive(Clone, Copy, Debug, Default)]
pub struct SerialRun;

impl ParRun for SerialRun {
    fn par2(&self, job: &mut (dyn FnMut() + Send), main: &mut dyn FnMut()) {
        job();
        main();
    }
}
