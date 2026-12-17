// made in Kim.T.W. 수정일 : 2026-12-03
//! `AutoCtrl` (9.0.23 `auto_ctrl_check`): 켠 지 얼마 안 된 게임이 제자리 점프에서 멈추고 화면에 "CTRL" 글자가 있으면
//! CTRL 을 누른 채 한 번 다시 시작한다. 여기는 때를 가리는 일만 하고, 다시 시작·알림은 부르는 쪽.

/// 켜거나 리셋한 뒤 이 프레임 안에서만 (약 45 초 — 게임 중에는 절대 다시 시작하지 않음)
const LIMIT: u32 = 60 * 45;
/// 같은 자리에서 이만큼 멈춘 뒤에야 화면 글자를 본다
const STUCK: u32 = 150;

#[derive(Default)]
pub struct AutoCtrl {
    /// 이번 켜기는 이 기능이 다시 시작한 것 (다시 하지 않음)
    tried: bool,
    /// 방금 다시 시작을 시켰다 — 다음 [`AutoCtrl::power_on`] 이 `tried` 로 옮김
    busy: bool,
    stuck: u32,
    age: u32,
}

impl AutoCtrl {
    /// 기계가 켜졌다 (어느 길이든)
    pub fn power_on(&mut self) {
        self.tried = self.busy;
        (self.busy, self.stuck, self.age) = (false, 0, 0);
    }

    /// 이번 프레임에는 보지 않음 (멈춤·메뉴·CTRL 을 누르는 중·`BootCtrl`·끔)
    pub fn skip(&mut self) {
        self.stuck = 0;
    }

    /// 한 프레임: `pc` 와 거기의 3 바이트, 비디오 메모리. 다시 시작해야 하면 참
    pub fn frame(&mut self, pc: u16, code: [u8; 3], vram: &[u8]) -> bool {
        if self.tried {
            self.stuck = 0;
            return false;
        }
        self.age = self.age.saturating_add(1);
        if self.age > LIMIT {
            self.stuck = 0;
            return false;
        }
        // `JP $` 또는 `JR $`
        let own = (code[0] == 0xC3 && u16::from_le_bytes([code[1], code[2]]) == pc)
            || (code[0] == 0x18 && code[1] == 0xFE);
        if !own || !(0x0100..0xF000).contains(&pc) {
            self.stuck = self.stuck.saturating_sub(1);
            return false;
        }
        if self.stuck < STUCK {
            self.stuck += 1;
            return false;
        }
        // 화면 글자가 있는 앞쪽 16 KiB 에 "CTRL" 이 있을 때만 (보통의 대기 화면은 다시 시작하지 않음)
        let hit = self.age.is_multiple_of(30)
            && vram[..vram.len().min(0x4000)]
                .windows(4)
                .any(|w| w.eq_ignore_ascii_case(b"ctrl"));
        self.busy |= hit;
        hit
    }
}

