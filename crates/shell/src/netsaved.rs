// made in Kim.T.W. 수정일 : 2026-12-08
//! 저장한 무선 네트워크 목록 (9.0.23 `fe_net.inc` `net_sv_ssid`·`net_sv_pass`): 여덟 칸, **새로 접속한 것이 맨 앞**.
//! 설정 파일 키는 9.0.23 과 같은 `NetSv0S`·`NetSv0P` … `NetSv7S`·`NetSv7P`.

/// 칸 수
pub const SAVED_MAX: usize = 8;

/// 한 칸: 공유기 이름(1~32 바이트)과 암호(8~63 바이트). 이름이나 암호가 비면 빈 칸
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SavedNet {
    ssid: [u8; 32],
    ssid_len: u8,
    pass: [u8; 63],
    pass_len: u8,
}

impl SavedNet {
    const EMPTY: SavedNet = SavedNet {
        ssid: [0; 32],
        ssid_len: 0,
        pass: [0; 63],
        pass_len: 0,
    };
    pub fn ssid(&self) -> &str {
        core::str::from_utf8(&self.ssid[..usize::from(self.ssid_len)]).unwrap_or("")
    }
    pub fn pass(&self) -> &str {
        core::str::from_utf8(&self.pass[..usize::from(self.pass_len)]).unwrap_or("")
    }
    fn used(&self) -> bool {
        self.ssid_len > 0 && self.pass_len > 0
    }
    fn set_ssid(&mut self, s: &str) -> bool {
        if s.is_empty() || s.len() > 32 {
            return false;
        }
        self.ssid[..s.len()].copy_from_slice(s.as_bytes());
        self.ssid_len = s.len() as u8;
        true
    }
    fn set_pass(&mut self, s: &str) -> bool {
        if s.len() < 8 || s.len() > 63 {
            return false;
        }
        self.pass[..s.len()].copy_from_slice(s.as_bytes());
        self.pass_len = s.len() as u8;
        true
    }
}

/// 목록
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SavedNets {
    e: [SavedNet; SAVED_MAX],
}

impl Default for SavedNets {
    fn default() -> Self {
        Self::new()
    }
}

impl SavedNets {
    pub const fn new() -> Self {
        Self {
            e: [SavedNet::EMPTY; SAVED_MAX],
        }
    }

    /// 설정 파일의 한 줄 (`i` 칸의 이름 또는 암호)
    pub fn set_field(&mut self, i: usize, pass: bool, v: &str) {
        let v = v.trim_end_matches(['\r', '\n']);
        if let Some(e) = self.e.get_mut(i) {
            if pass {
                e.set_pass(v);
            } else {
                e.set_ssid(v);
            }
        }
    }

    /// 쓰는 칸만 차례로
    pub fn iter(&self) -> impl Iterator<Item = &SavedNet> {
        self.e.iter().filter(|e| e.used())
    }

    pub fn len(&self) -> usize {
        self.iter().count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn get(&self, i: usize) -> Option<&SavedNet> {
        self.iter().nth(i)
    }

    /// 그 이름의 저장한 암호
    pub fn pass_of(&self, ssid: &str) -> Option<&str> {
        self.iter().find(|e| e.ssid() == ssid).map(SavedNet::pass)
    }

    /// 맨 앞에 넣는다 (같은 이름은 갱신, 가득이면 가장 오래된 것을 버림). 이름·암호 길이가 틀리면 `false`
    pub fn add(&mut self, ssid: &str, pass: &str) -> bool {
        let mut n = SavedNet::EMPTY;
        if !n.set_ssid(ssid) || !n.set_pass(pass) {
            return false;
        }
        let old = *self;
        *self = Self::new();
        self.e[0] = n;
        for (d, s) in self.e[1..]
            .iter_mut()
            .zip(old.iter().filter(|e| e.ssid() != ssid))
        {
            *d = *s;
        }
        true
    }

    /// `i` 번째(쓰는 칸 기준)를 지운다
    pub fn remove(&mut self, i: usize) {
        let old = *self;
        *self = Self::new();
        let rest = old.iter().enumerate().filter(|(k, _)| *k != i);
        for (d, (_, s)) in self.e.iter_mut().zip(rest) {
            *d = *s;
        }
    }
}

