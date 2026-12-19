// made in Kim.T.W. 수정일 : 2026-12-19
//! 이 블록만의 것: 이름·판. (나머지 소스는 AMD·인텔 두 블록이 같은 글이다)

/// 이 블록의 판 (`I2CHID_INTEL_v1`)
pub const DRV_VERSION: u32 = 1;
/// 블록 이름 (`BLOCK.INI` 의 `Name=` 과 같은 글 + 설명)
pub const NAME: &str = "I2CHID_INTEL (Intel LPSS DesignWare I2C + HID-over-I2C touchpad)";
/// 패닉 글 앞머리
pub const TAG: &str = "I2CHID_INTEL_v1";
