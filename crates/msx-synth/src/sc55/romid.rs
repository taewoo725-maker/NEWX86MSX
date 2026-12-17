// made in Kim.T.W. 수정일 : 2026-12-10
//! SC-55 롬 파일을 내용(SHA-256)으로 알아보기 — Nuked-SC55-P256 `standard_romsets.cpp` 의 SC-55mkII(ST·CTF 패치 포함)·SC-55 표를 우리 `SC55_FILES` 칸 번호에 맞춘 것.
//!
//! 쓰임: 파일 이름이 맞아도 **다른 칸의 롬**(예: rom2 자리에 rom1 내용)이 들어 있으면 거부하고, 표에 없는 내용(다른 덤프·고친 롬)은
//! 거부하지 않고 알려 주기만 한다 (예전에도 크기만 맞으면 썼음).

use crate::sha256::digest_is;

/// 한 파일의 판정
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RomId {
    /// 이 칸의 알려진 롬 (이름)
    Known(&'static str),
    /// 알려진 롬이지만 **다른 칸**의 것 (그 이름)
    Misplaced(&'static str),
    /// 표에 없음
    Unknown,
}

/// (기종 0 = mkII · 1 = SC-55, `SC55_FILES` 칸 번호, SHA-256, 이름)
const TABLE: [(u8, u8, &str, &str); 25] = [
    (0, 0, "8a1eb33c7599b746c0c50283e4349a1bb1773b5c0ec0e9661219bf6c067d2042", "SC-55mkII v1.01 / SC-55ST v1.01"),
    (0, 1, "03517ac0a3b1ad8b69a1a4ee045e0c21da0170027bd1ba1bd3cf72cd017bbe6a", "SC-55ST v1.01"),
    (0, 1, "10b3f09485a74bb014f1a940d5c67f380c7979b62891d540d788154c83f17430", "SC-55mkII CTF patch"),
    (0, 1, "14d14778caf46ffa9e3d608aa8e9c1a60c32bd4a536c26af3b2e1d81784c60f9", "SC-55mkII CTF patch"),
    (0, 1, "16cec615da10089beffe6de5129ba8ba33fa1bf017a5e6b78ad1d6d15cf4708e", "SC-55mkII CTF patch"),
    (0, 1, "64f8c9daf1021cf86ea4ddf03a29b81b5ea0c18e74f462833023436388bb9dc4", "SC-55mkII CTF patch"),
    (0, 1, "a2c720be1ab9115930d27f821a413c0366b7bf0c4ddfe0dadc5086136a1a4345", "SC-55mkII CTF patch"),
    (0, 1, "a4c9fd821059054c7e7681d61f49ce6f42ed2fe407a7ec1ba0dfdc9722582ce0", "SC-55mkII v1.01"),
    (0, 1, "c22bf7d34a3406530924d750b007bbdb470f3216c65086edb6e53023383ee907", "SC-55mkII CTF patch"),
    (0, 2, "c6429e21b9b3a02fbd68ef0b2053668433bee0bccd537a71841bc70b8874243b", "SC-55mkII v1.01 / SC-55ST v1.01"),
    (0, 3, "5b753f6cef4cfc7fcafe1430fecbb94a739b874e55356246a46abe24097ee491", "SC-55mkII v1.01 / SC-55ST v1.01"),
    (0, 4, "b0b5f865a403f7308b4be8d0ed3ba2ed1c22db881b8a8326769dea222f6431d8", "SC-55mkII v1.01 / SC-55ST v1.01"),
    (1, 0, "24a65c97cdbaa847d6f59193523ce63c73394b4b693a6517ee79441f2fb8a3ee", "SC-55 v2.00 / SC-155 rev1"),
    (1, 0, "2fe88ec39f3ef4b1de8cdf74527419467975c47f7aacfcd07605e01d54bd89b5", "SC-55 v1.10"),
    (1, 0, "7e1bacd1d7c62ed66e465ba05597dcd60dfc13fc23de0287fdbce6cf906c6544", "SC-55 v1.20 / SC-55 v1.21"),
    (1, 0, "b4ecf44bc0520322b0d114d397951d3bf92ca6fa51d0d27b2407df58a6be2efe", "SC-55 v1.00"),
    (1, 1, "014e2e21ea30de7a1e4f1cdea14dd9a719960535e257a9e40e98dbb1a5870226", "SC-55 v1.00"),
    (1, 1, "22ce6ca59e6332143b335525e81fab501ea6fccce4b7e2f3bfc2cc8bf6612ff6", "SC-55 v1.20"),
    (1, 1, "ceb7b9d3d9d264efe5dc3ba992b94f3be35eb6d0451abc574b6f6b5dc3db237b", "SC-155 rev1"),
    (1, 1, "ec064d6c4fc70ec990911089d966043cb819fba0e26e6f6afdd0a05e5301b91b", "SC-55 v1.10"),
    (1, 1, "effc6132d68f7e300aaef915ccdd08aba93606c22d23e580daf9ea6617913af1", "SC-55 v1.21"),
    (1, 1, "f5dac35d450ab986570a209dff3816eec75cee669e161f54b51224b467dd0bcc", "SC-55 v2.00"),
    (1, 2, "5655509a531804f97ea2d7ef05b8fec20ebf46216b389a84c44169257a4d2007", "SC-55 v1.00 / SC-55 v1.10 / SC-55 v1.20 / SC-55 v1.21 / SC-55 v2.00 / SC-155 rev1"),
    (1, 3, "c655b159792d999b90df9e4fa782cf56411ba1eaa0bb3ac2bdaf09e1391006b1", "SC-55 v1.00 / SC-55 v1.10 / SC-55 v1.20 / SC-55 v1.21 / SC-55 v2.00 / SC-155 rev1"),
    (1, 4, "334b2d16be3c2362210fdbec1c866ad58badeb0f84fd9bf5d0ac599baf077cc2", "SC-55 v1.00 / SC-55 v1.10 / SC-55 v1.20 / SC-55 v1.21 / SC-55 v2.00 / SC-155 rev1"),
];

/// `model`(`Sc55Model as u8`) 의 `idx` 번째 파일 내용의 SHA-256 이 `digest` 일 때의 판정
pub fn rom_id(model: u8, idx: usize, digest: &[u8; 32]) -> RomId {
    let mut other = None;
    for &(m, i, hex, name) in &TABLE {
        if !digest_is(digest, hex) {
            continue;
        }
        if m == model && usize::from(i) == idx {
            return RomId::Known(name);
        }
        other = Some(name);
    }
    match other {
        Some(n) => RomId::Misplaced(n),
        None => RomId::Unknown,
    }
}

