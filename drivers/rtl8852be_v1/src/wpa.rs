// made in Kim.T.W. 수정일 : 2026-12-19
//! WPA2-PSK(CCMP)에 필요한 암호 부품 — 9.0.23 `uefi/wpa.c` 를 그대로 옮긴 것(표준 문서의 알고리즘을 직접 구현, 외부 크레이트 없음).
//!
//! SHA-1, HMAC-SHA1, PBKDF2(PMK, 4096 회), PRF(PTK), EAPOL MIC, AES-128, AES 키 풀기(RFC 3394), CCM(RFC 3610), CCMP(IEEE 802.11), TKIP 수신 복호.
//! 하드웨어와 무관해서 호스트에서 C 기준 도구(`tests/wpatest.c`)와 같은 값인지 시험한다.

/// SHA-1 한 블록 처리
fn sha1_block(h: &mut [u32; 5], p: &[u8]) {
    let mut w = [0u32; 80];
    for i in 0..16 {
        w[i] = u32::from_be_bytes([p[4 * i], p[4 * i + 1], p[4 * i + 2], p[4 * i + 3]]);
    }
    for i in 16..80 {
        w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
    }
    let [mut a, mut b, mut c, mut d, mut e] = *h;
    for (i, &wi) in w.iter().enumerate() {
        let (f, k) = if i < 20 {
            ((b & c) | (!b & d), 0x5A82_7999)
        } else if i < 40 {
            (b ^ c ^ d, 0x6ED9_EBA1)
        } else if i < 60 {
            ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC)
        } else {
            (b ^ c ^ d, 0xCA62_C1D6)
        };
        let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(wi);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = t;
    }
    h[0] = h[0].wrapping_add(a);
    h[1] = h[1].wrapping_add(b);
    h[2] = h[2].wrapping_add(c);
    h[3] = h[3].wrapping_add(d);
    h[4] = h[4].wrapping_add(e);
}

/// SHA-1 (`wpa_sha1`)
pub fn sha1(d: &[u8]) -> [u8; 20] {
    let mut h = [0x6745_2301u32, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let n = d.len();
    let mut i = 0;
    while i + 64 <= n {
        sha1_block(&mut h, &d[i..i + 64]);
        i += 64;
    }
    let mut t = [0u8; 128];
    let r = n - i;
    t[..r].copy_from_slice(&d[i..]);
    t[r] = 0x80;
    let nn = if r + 9 <= 64 { 64 } else { 128 };
    let bits = (n as u64) * 8;
    for k in 0..8 {
        t[nn - 1 - k] = (bits >> (8 * k)) as u8;
    }
    sha1_block(&mut h, &t[..64]);
    if nn == 128 {
        sha1_block(&mut h, &t[64..]);
    }
    let mut out = [0u8; 20];
    for k in 0..20 {
        out[k] = (h[k / 4] >> (24 - 8 * (k % 4))) as u8;
    }
    out
}

/// HMAC-SHA1 (`wpa_hmac_sha1`): 메시지는 최대 400 바이트(EAPOL 포함)까지
pub fn hmac_sha1(key: &[u8], d: &[u8]) -> [u8; 20] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..20].copy_from_slice(&sha1(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let n = d.len().min(400);
    let mut buf = [0u8; 64 + 400];
    for i in 0..64 {
        buf[i] = k[i] ^ 0x36;
    }
    buf[64..64 + n].copy_from_slice(&d[..n]);
    let inner = sha1(&buf[..64 + n]);
    for i in 0..64 {
        buf[i] = k[i] ^ 0x5C;
    }
    buf[64..84].copy_from_slice(&inner);
    sha1(&buf[..84])
}

fn pbkdf2_block(pass: &[u8], salt: &[u8], blk: u32) -> [u8; 20] {
    let mut s = [0u8; 40 + 4];
    s[..salt.len()].copy_from_slice(salt);
    s[salt.len()..salt.len() + 4].copy_from_slice(&blk.to_be_bytes());
    let mut u = hmac_sha1(pass, &s[..salt.len() + 4]);
    let mut t = u;
    for _ in 1..4096 {
        u = hmac_sha1(pass, &u);
        for i in 0..20 {
            t[i] ^= u[i];
        }
    }
    t
}

/// PMK = PBKDF2-HMAC-SHA1(암호, SSID, 4096 회, 32 바이트) (`wpa_pmk`). SSID 는 최대 32 바이트.
pub fn pmk(pass: &[u8], ssid: &[u8]) -> [u8; 32] {
    let ssid = &ssid[..ssid.len().min(32)];
    let b1 = pbkdf2_block(pass, ssid, 1);
    let b2 = pbkdf2_block(pass, ssid, 2);
    let mut out = [0u8; 32];
    out[..20].copy_from_slice(&b1);
    out[20..].copy_from_slice(&b2[..12]);
    out
}

/// PTK 48 바이트 = KCK(16) | KEK(16) | TK(16) (`wpa_ptk`, PRF-384 "Pairwise key expansion")
pub fn ptk(pmk: &[u8; 32], aa: &[u8; 6], spa: &[u8; 6], an: &[u8; 32], sn: &[u8; 32]) -> [u8; 48] {
    const LAB: &[u8; 22] = b"Pairwise key expansion";
    let mut d = [0u8; 22 + 1 + 6 + 6 + 32 + 32 + 1];
    let mut n = 0;
    d[..22].copy_from_slice(LAB);
    n += 22;
    d[n] = 0;
    n += 1;
    let (lo, hi) = if aa[..] < spa[..] { (aa, spa) } else { (spa, aa) };
    d[n..n + 6].copy_from_slice(lo);
    n += 6;
    d[n..n + 6].copy_from_slice(hi);
    n += 6;
    let (nlo, nhi) = if an[..] < sn[..] { (an, sn) } else { (sn, an) };
    d[n..n + 32].copy_from_slice(nlo);
    n += 32;
    d[n..n + 32].copy_from_slice(nhi);
    n += 32;
    let mut ptk = [0u8; 48];
    for c in 0..3usize {
        d[n] = c as u8;
        let r = hmac_sha1(pmk, &d[..n + 1]);
        for i in 0..20 {
            if c * 20 + i < 48 {
                ptk[c * 20 + i] = r[i];
            }
        }
    }
    ptk
}

/// EAPOL-Key 의 MIC (HMAC-SHA1 의 앞 16 바이트, `wpa_mic`). `eapol` 의 MIC 칸은 0 이어야 한다.
pub fn mic(kck: &[u8], eapol: &[u8]) -> [u8; 16] {
    let r = hmac_sha1(&kck[..16], eapol);
    let mut m = [0u8; 16];
    m.copy_from_slice(&r[..16]);
    m
}

// ---------------------------------------------------------------- AES-128

const fn xt(x: u8) -> u8 {
    (x << 1) ^ if x & 0x80 != 0 { 0x1B } else { 0 }
}

const fn gm(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    while b != 0 {
        if b & 1 != 0 {
            p ^= a;
        }
        a = xt(a);
        b >>= 1;
    }
    p
}

/// S 상자를 C 와 같은 식(곱셈 역원 순환)으로 만든다.
const fn make_sbox() -> [u8; 256] {
    let mut sb = [0u8; 256];
    let (mut p, mut q) = (1u8, 1u8);
    loop {
        p = p ^ (p << 1) ^ if p & 0x80 != 0 { 0x1B } else { 0 };
        q ^= q << 1;
        q ^= q << 2;
        q ^= q << 4;
        if q & 0x80 != 0 {
            q ^= 0x09;
        }
        let x = q ^ q.rotate_left(1) ^ q.rotate_left(2) ^ q.rotate_left(3) ^ q.rotate_left(4);
        sb[p as usize] = x ^ 0x63;
        if p == 1 {
            break;
        }
    }
    sb[0] = 0x63;
    sb
}

const fn make_isbox(sb: &[u8; 256]) -> [u8; 256] {
    let mut isb = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        isb[sb[i] as usize] = i as u8;
        i += 1;
    }
    isb
}

static SB: [u8; 256] = make_sbox();
static ISB: [u8; 256] = make_isbox(&SB);

/// AES-128 라운드 키 (`Aes128`)
#[derive(Clone)]
pub struct Aes128 {
    rk: [u32; 44],
}

impl Aes128 {
    pub fn new(key: &[u8; 16]) -> Self {
        let mut rk = [0u32; 44];
        for i in 0..4 {
            rk[i] = u32::from_be_bytes([key[4 * i], key[4 * i + 1], key[4 * i + 2], key[4 * i + 3]]);
        }
        let mut rc = 1u8;
        for i in 4..44 {
            let mut t = rk[i - 1];
            if i % 4 == 0 {
                t = t.rotate_left(8);
                t = (u32::from(SB[(t >> 24) as usize]) << 24) | (u32::from(SB[((t >> 16) & 255) as usize]) << 16) | (u32::from(SB[((t >> 8) & 255) as usize]) << 8) | u32::from(SB[(t & 255) as usize]);
                t ^= u32::from(rc) << 24;
                rc = xt(rc);
            }
            rk[i] = rk[i - 4] ^ t;
        }
        Self { rk }
    }

    fn addrk(s: &mut [u8; 16], rk: &[u32]) {
        for i in 0..4 {
            let b = rk[i].to_be_bytes();
            for j in 0..4 {
                s[4 * i + j] ^= b[j];
            }
        }
    }

    pub fn enc(&self, inp: &[u8; 16]) -> [u8; 16] {
        let mut s = *inp;
        Self::addrk(&mut s, &self.rk);
        for r in 1..=10usize {
            let mut t = [0u8; 16];
            for i in 0..16 {
                t[i] = SB[s[i] as usize];
            }
            let mut u = [0u8; 16];
            for c in 0..4 {
                for rr in 0..4 {
                    u[4 * c + rr] = t[4 * ((c + rr) & 3) + rr];
                }
            }
            if r < 10 {
                for c in 0..4 {
                    let (a0, a1, a2, a3) = (u[4 * c], u[4 * c + 1], u[4 * c + 2], u[4 * c + 3]);
                    s[4 * c] = xt(a0) ^ (xt(a1) ^ a1) ^ a2 ^ a3;
                    s[4 * c + 1] = a0 ^ xt(a1) ^ (xt(a2) ^ a2) ^ a3;
                    s[4 * c + 2] = a0 ^ a1 ^ xt(a2) ^ (xt(a3) ^ a3);
                    s[4 * c + 3] = (xt(a0) ^ a0) ^ a1 ^ a2 ^ xt(a3);
                }
            } else {
                s = u;
            }
            Self::addrk(&mut s, &self.rk[4 * r..]);
        }
        s
    }

    pub fn dec(&self, inp: &[u8; 16]) -> [u8; 16] {
        let mut s = *inp;
        Self::addrk(&mut s, &self.rk[40..]);
        for r in (0..=9usize).rev() {
            let mut u = [0u8; 16];
            for c in 0..4 {
                for rr in 0..4 {
                    u[4 * ((c + rr) & 3) + rr] = s[4 * c + rr];
                }
            }
            for i in 0..16 {
                s[i] = ISB[u[i] as usize];
            }
            Self::addrk(&mut s, &self.rk[4 * r..]);
            if r > 0 {
                for c in 0..4 {
                    let (a0, a1, a2, a3) = (s[4 * c], s[4 * c + 1], s[4 * c + 2], s[4 * c + 3]);
                    s[4 * c] = gm(a0, 14) ^ gm(a1, 11) ^ gm(a2, 13) ^ gm(a3, 9);
                    s[4 * c + 1] = gm(a0, 9) ^ gm(a1, 14) ^ gm(a2, 11) ^ gm(a3, 13);
                    s[4 * c + 2] = gm(a0, 13) ^ gm(a1, 9) ^ gm(a2, 14) ^ gm(a3, 11);
                    s[4 * c + 3] = gm(a0, 11) ^ gm(a1, 13) ^ gm(a2, 9) ^ gm(a3, 14);
                }
            }
        }
        s
    }
}

/// RFC 3394 키 풀기 (`wpa_unwrap`): 성공하면 출력 바이트 수(`inp.len() - 8`), 틀리면 `None`. `out` 은 `inp.len() - 8` 바이트 이상.
pub fn unwrap(kek: &[u8; 16], inp: &[u8], out: &mut [u8]) -> Option<usize> {
    let inlen = inp.len();
    if inlen < 24 || (inlen & 7) != 0 || inlen > 8 * 40 {
        return None;
    }
    let a = Aes128::new(kek);
    let n = inlen / 8 - 1;
    let mut aa = [0u8; 8];
    let mut r = [[0u8; 8]; 40];
    aa.copy_from_slice(&inp[..8]);
    for i in 0..n {
        r[i].copy_from_slice(&inp[8 + 8 * i..16 + 8 * i]);
    }
    for j in (0..=5usize).rev() {
        for i in (1..=n).rev() {
            let t = (n * j + i) as u32;
            let mut b = [0u8; 16];
            b[..8].copy_from_slice(&aa);
            b[7] ^= t as u8;
            b[6] ^= (t >> 8) as u8;
            b[5] ^= (t >> 16) as u8;
            b[4] ^= (t >> 24) as u8;
            b[8..].copy_from_slice(&r[i - 1]);
            let d = a.dec(&b);
            aa.copy_from_slice(&d[..8]);
            r[i - 1].copy_from_slice(&d[8..]);
        }
    }
    if aa.iter().any(|&x| x != 0xA6) {
        return None;
    }
    for i in 0..n {
        out[8 * i..8 * i + 8].copy_from_slice(&r[i]);
    }
    Some(8 * n)
}

// ---------------------------------------------------------------- CCM (RFC 3610)

fn ccm_mac(a: &Aes128, m: usize, l: usize, nonce: &[u8], aad: &[u8], pt: &[u8]) -> [u8; 16] {
    let nl = 15 - l;
    let len = pt.len();
    let mut blk = [0u8; 16];
    blk[0] = (if aad.is_empty() { 0 } else { 0x40 }) | ((((m - 2) / 2) as u8) << 3) | (l as u8 - 1);
    blk[1..1 + nl].copy_from_slice(&nonce[..nl]);
    for i in 0..l {
        blk[15 - i] = ((len as u32) >> (8 * i)) as u8;
    }
    let mut x = a.enc(&blk);
    if !aad.is_empty() {
        let mut pos = 0;
        let mut first = true;
        let mut left = aad.len();
        while left > 0 || first {
            let mut buf = [0u8; 16];
            let mut k = 0;
            if first {
                buf[0] = (aad.len() >> 8) as u8;
                buf[1] = aad.len() as u8;
                k = 2;
                first = false;
            }
            while k < 16 && left > 0 {
                buf[k] = aad[pos];
                k += 1;
                pos += 1;
                left -= 1;
            }
            for i in 0..16 {
                x[i] ^= buf[i];
            }
            x = a.enc(&x);
        }
    }
    let mut p = 0;
    while p < len {
        for i in 0..16 {
            x[i] ^= if p + i < len { pt[p + i] } else { 0 };
        }
        x = a.enc(&x);
        p += 16;
    }
    x
}

fn ccm_ctr(a: &Aes128, l: usize, nonce: &[u8], ctr: u32) -> [u8; 16] {
    let nl = 15 - l;
    let mut blk = [0u8; 16];
    blk[0] = l as u8 - 1;
    blk[1..1 + nl].copy_from_slice(&nonce[..nl]);
    for i in 0..l {
        blk[15 - i] = (ctr >> (8 * i)) as u8;
    }
    a.enc(&blk)
}

/// CCM 암호화 (`ccm_encrypt`): `out` 은 `pt.len() + m` 바이트
pub fn ccm_encrypt(a: &Aes128, m: usize, l: usize, nonce: &[u8], aad: &[u8], pt: &[u8], out: &mut [u8]) {
    let len = pt.len();
    let t = ccm_mac(a, m, l, nonce, aad, pt);
    let mut p = 0;
    while p < len {
        let s = ccm_ctr(a, l, nonce, (p / 16 + 1) as u32);
        for i in 0..16 {
            if p + i < len {
                out[p + i] = pt[p + i] ^ s[i];
            }
        }
        p += 16;
    }
    let s = ccm_ctr(a, l, nonce, 0);
    for i in 0..m {
        out[len + i] = t[i] ^ s[i];
    }
}

/// CCM 복호 (`ccm_decrypt`): `ct` 는 평문 + MIC `m` 바이트. MIC 가 맞으면 `true`.
pub fn ccm_decrypt(a: &Aes128, m: usize, l: usize, nonce: &[u8], aad: &[u8], ct: &[u8], out: &mut [u8]) -> bool {
    if ct.len() < m {
        return false;
    }
    let len = ct.len() - m;
    let mut p = 0;
    while p < len {
        let s = ccm_ctr(a, l, nonce, (p / 16 + 1) as u32);
        for i in 0..16 {
            if p + i < len {
                out[p + i] = ct[p + i] ^ s[i];
            }
        }
        p += 16;
    }
    let t = ccm_mac(a, m, l, nonce, aad, &out[..len]);
    let s = ccm_ctr(a, l, nonce, 0);
    let mut bad = 0u8;
    for i in 0..m {
        bad |= (t[i] ^ s[i]) ^ ct[len + i];
    }
    bad == 0
}

// ---------------------------------------------------------------- CCMP (802.11)

fn ccmp_aad_nonce(h: &[u8], pn: &[u8; 6], aad: &mut [u8; 32], nonce: &mut [u8; 13]) -> usize {
    let qos = (h[0] & 0x88) == 0x88;
    let mut n = 0;
    aad[n] = if qos { h[0] & !0x70 } else { h[0] };
    n += 1;
    aad[n] = h[1] & !0x38 & if qos { !0x80 } else { 0xFF }; // 재전송·전력 관리·추가 자료 비트 등을 0 으로 (C 와 같음)
    n += 1;
    aad[n..n + 18].copy_from_slice(&h[4..22]); // A1 A2 A3
    n += 18;
    aad[n] = h[22] & 0x0F; // 순서번호는 0, 조각번호만
    aad[n + 1] = 0;
    n += 2;
    let tods_fromds = (h[1] & 3) == 3;
    if tods_fromds {
        aad[n..n + 6].copy_from_slice(&h[24..30]);
        n += 6;
    }
    let mut tid = 0u8;
    if qos {
        let q = if tods_fromds { 30 } else { 24 };
        aad[n] = h[q] & 0x0F;
        aad[n + 1] = 0;
        n += 2;
        tid = h[q] & 0x0F;
    }
    nonce[0] = tid;
    nonce[1..7].copy_from_slice(&h[10..16]);
    for i in 0..6 {
        nonce[7 + i] = pn[5 - i];
    }
    n
}

/// CCMP 암호화 (`ccmp_encrypt`): `hdr` 는 802.11 헤더(24 또는 26 바이트), `pn[0..6]` = PN0..PN5. 출력 = CCMP 머리 8 + 암호문 + MIC 8. 쓴 길이를 돌려준다.
pub fn ccmp_encrypt(a: &Aes128, hdr: &[u8], pn: &[u8; 6], keyid: u8, pt: &[u8], out: &mut [u8]) -> usize {
    let (mut aad, mut nonce) = ([0u8; 32], [0u8; 13]);
    let al = ccmp_aad_nonce(hdr, pn, &mut aad, &mut nonce);
    out[0] = pn[0];
    out[1] = pn[1];
    out[2] = 0;
    out[3] = 0x20 | (keyid << 6);
    out[4] = pn[2];
    out[5] = pn[3];
    out[6] = pn[4];
    out[7] = pn[5];
    ccm_encrypt(a, 8, 2, &nonce, &aad[..al], pt, &mut out[8..]);
    8 + pt.len() + 8
}

/// CCMP 복호 (`ccmp_decrypt`): `body` = CCMP 머리 + 암호문 + MIC. 성공하면 평문 길이와 PN 을 돌려준다.
pub fn ccmp_decrypt(a: &Aes128, hdr: &[u8], body: &[u8], out: &mut [u8]) -> Option<(usize, [u8; 6])> {
    if body.len() < 16 || body[3] & 0x20 == 0 {
        return None;
    }
    let pn = [body[0], body[1], body[4], body[5], body[6], body[7]];
    let (mut aad, mut nonce) = ([0u8; 32], [0u8; 13]);
    let al = ccmp_aad_nonce(hdr, &pn, &mut aad, &mut nonce);
    if !ccm_decrypt(a, 8, 2, &nonce, &aad[..al], &body[8..], out) {
        return None;
    }
    Some((body.len() - 16, pn))
}

// ---------------------------------------------------------------- CCMP 수신 PN 되풀이(replay) 방어

/// 수신 프레임의 TID (QoS 데이터면 QoS 제어의 하위 4비트, 아니면 16 = 비QoS 칸). 4주소 프레임은 QoS 제어가 30바이트 자리.
pub fn rx_tid(f: &[u8]) -> usize {
    if f.len() < 2 || f[0] & 0x80 == 0 {
        return 16;
    }
    let off = if f[1] & 3 == 3 { 30 } else { 24 };
    f.get(off).map_or(16, |q| usize::from(q & 0x0f))
}

/// CCMP 수신 PN 되풀이 검사표: 개별 키(PTK) 17칸(TID 0~15 + 비QoS) + 그룹 키(GTK) 키 번호 4개 × 17칸.
/// 칸마다 '다음에 받을 수 있는 가장 작은 PN'(`next`)을 기억한다. 처음 0 은 "하나도 못 받음" 이라 첫 프레임이 PN 0 이어도 받는다.
/// 검사는 O(1), 할당 없음. **복호(MIC)가 성공한 프레임에만** 부를 것 — 가짜 프레임이 기억값을 올리지 못하게.
pub struct RxPnWindow {
    ptk: [u64; 17],
    gtk: [[u64; 17]; 4],
}

impl RxPnWindow {
    pub const fn new() -> Self {
        Self { ptk: [0; 17], gtk: [[0; 17]; 4] }
    }

    /// 전부 처음 상태로 (접속 정리·새 접속 때)
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// 개별 키를 새로 설치·다시 맺을 때
    pub fn reset_ptk(&mut self) {
        self.ptk = [0; 17];
    }

    /// 그룹 키(번호 `idx`)를 새로 설치할 때. 번호가 0~3 밖이면 그룹 키 전부.
    pub fn reset_gtk(&mut self, idx: u8) {
        match self.gtk.get_mut(usize::from(idx)) {
            Some(w) => *w = [0; 17],
            None => self.gtk = [[0; 17]; 4],
        }
    }

    /// 개별 키 프레임 하나를 검사: 받아도 되면 `true` 하고 기억값을 `pn + 1` 로 올린다.
    pub fn accept_ptk(&mut self, tid: usize, pn: [u8; 6]) -> bool {
        Self::accept(&mut self.ptk[tid.min(16)], pn)
    }

    /// 그룹 키(프레임 CCMP 머리의 키 번호 `kid` = 머리 3번째 바이트 >> 6) 프레임 하나를 검사.
    pub fn accept_gtk(&mut self, kid: u8, tid: usize, pn: [u8; 6]) -> bool {
        Self::accept(&mut self.gtk[usize::from(kid & 3)][tid.min(16)], pn)
    }

    /// `next` 보다 작으면 거부. 받으면 `pn + 1` (48비트 끝 `2^48 - 1` 을 받으면 `next = 2^48` 이라 이후는 모두 거부).
    fn accept(next: &mut u64, pn: [u8; 6]) -> bool {
        let p = u64::from(pn[0]) | u64::from(pn[1]) << 8 | u64::from(pn[2]) << 16 | u64::from(pn[3]) << 24 | u64::from(pn[4]) << 32 | u64::from(pn[5]) << 40;
        if p < *next {
            return false;
        }
        *next = p + 1;
        true
    }
}

impl Default for RxPnWindow {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod rx_pn_tests {
    use super::*;

    fn pn(n: u64) -> [u8; 6] {
        [n as u8, (n >> 8) as u8, (n >> 16) as u8, (n >> 24) as u8, (n >> 32) as u8, (n >> 40) as u8]
    }

    #[test]
    fn first_zero_accepted_then_replay_dropped() {
        let mut w = RxPnWindow::new();
        assert!(w.accept_ptk(0, pn(0)), "처음 PN 0 은 받는다 (키 설치 뒤 첫 프레임)");
        assert!(!w.accept_ptk(0, pn(0)), "같은 0 은 버림");
        assert!(w.accept_ptk(0, pn(1)));
        assert!(!w.accept_ptk(0, pn(1)));
        assert!(w.accept_ptk(0, pn(5)), "건너뛴 번호는 받는다");
        assert!(!w.accept_ptk(0, pn(4)), "낮은 번호는 버림");
        assert!(!w.accept_ptk(0, pn(2)));
        assert!(w.accept_ptk(0, pn(6)));
    }

    #[test]
    fn group_key_works_the_same_and_is_independent_per_key_id() {
        let mut w = RxPnWindow::new();
        assert!(w.accept_gtk(1, 16, pn(0)));
        assert!(!w.accept_gtk(1, 16, pn(0)));
        assert!(w.accept_gtk(1, 16, pn(9)));
        assert!(!w.accept_gtk(1, 16, pn(8)));
        assert!(w.accept_gtk(2, 16, pn(0)), "다른 키 번호는 따로");
        assert!(w.accept_ptk(16, pn(0)), "개별 키와 그룹 키는 따로");
        assert!(!w.accept_ptk(16, pn(0)));
        assert!(w.accept_gtk(0, 16, pn(3)));
    }

    #[test]
    fn tids_are_independent() {
        let mut w = RxPnWindow::new();
        for tid in 0..17 {
            assert!(w.accept_ptk(tid, pn(100)));
        }
        for tid in 0..17 {
            assert!(!w.accept_ptk(tid, pn(100)));
            assert!(!w.accept_ptk(tid, pn(99)));
            assert!(w.accept_ptk(tid, pn(101)));
        }
        let mut w = RxPnWindow::new();
        assert!(w.accept_ptk(3, pn(50)));
        assert!(w.accept_ptk(4, pn(7)), "TID 3 이 올라가도 TID 4 는 그대로");
        assert!(w.accept_gtk(0, 3, pn(7)));
    }

    #[test]
    fn reinstall_and_reset_clear_the_memory() {
        let mut w = RxPnWindow::new();
        assert!(w.accept_ptk(0, pn(40)));
        assert!(w.accept_gtk(1, 0, pn(40)));
        assert!(w.accept_gtk(2, 0, pn(40)));
        w.reset_ptk();
        assert!(w.accept_ptk(0, pn(0)), "개별 키 다시 맺음 → 0 부터");
        assert!(!w.accept_gtk(1, 0, pn(40)), "그룹은 안 지워짐");
        w.reset_gtk(1);
        assert!(w.accept_gtk(1, 0, pn(0)));
        assert!(!w.accept_gtk(2, 0, pn(10)), "다른 키 번호는 안 지워짐");
        w.reset_gtk(9); // 범위 밖이면 전부
        assert!(w.accept_gtk(2, 0, pn(0)));
        assert!(w.accept_ptk(0, pn(1)));
        w.reset();
        assert!(w.accept_ptk(0, pn(0)) && w.accept_gtk(2, 0, pn(0)));
        // TID 가 범위 밖이어도 멈추지 않는다
        assert!(w.accept_ptk(99, pn(0)));
    }

    #[test]
    fn end_of_48_bits_drops_everything_after() {
        let mut w = RxPnWindow::new();
        let last = (1u64 << 48) - 1;
        assert!(w.accept_ptk(0, pn(last - 1)));
        assert!(w.accept_ptk(0, pn(last)));
        assert!(!w.accept_ptk(0, pn(last)));
        assert!(!w.accept_ptk(0, pn(0)));
        assert!(!w.accept_ptk(0, pn(last - 1)));
    }

    #[test]
    fn rx_tid_follows_qos_control() {
        let mut f = [0u8; 40];
        assert_eq!(rx_tid(&f), 16, "비QoS");
        f[0] = 0x88;
        f[1] = 0x42; // ToDS=0 FromDS=1
        f[24] = 0x15;
        assert_eq!(rx_tid(&f), 5);
        f[1] = 0x43; // 4주소
        f[30] = 0x0a;
        assert_eq!(rx_tid(&f), 10);
        assert_eq!(rx_tid(&f[..26]), 16, "QoS 제어 자리가 없으면 비QoS 칸");
    }

    /// 복호가 안 되는(MIC 틀린) 프레임은 기억값을 못 올린다 — 호출하는 쪽은 `ccmp_decrypt` 가 `Some` 일 때만 검사표를 부른다
    #[test]
    fn forged_frame_cannot_raise_the_memory() {
        let a = Aes128::new(&[3u8; 16]);
        let mut h = [0u8; 26];
        h[0] = 0x88;
        h[1] = 0x42;
        let pt = [1u8; 20];
        let mut enc = [0u8; 64];
        let mut w = RxPnWindow::new();
        let mut out = [0u8; 64];
        let mut rx = |w: &mut RxPnWindow, p: u64, forge: bool| -> bool {
            let n = ccmp_encrypt(&a, &h, &pn(p), 0, &pt, &mut enc);
            if forge {
                enc[n - 1] ^= 1; // MIC 깨짐
            }
            match ccmp_decrypt(&a, &h, &enc[..n], &mut out) {
                Some((_, q)) => w.accept_ptk(rx_tid(&h), q),
                None => false,
            }
        };
        assert!(!rx(&mut w, 1_000_000, true), "가짜(MIC 틀림)는 버림");
        assert!(rx(&mut w, 1, false), "진짜 PN 1 은 가짜 큰 번호 때문에 막히지 않는다");
        assert!(!rx(&mut w, 1, false), "진짜 재전송은 버림");
        assert!(rx(&mut w, 2, false));
    }
}

// ---------------------------------------------------------------- TKIP 수신 복호 (IEEE 802.11i)

fn tk_sb16(i: u16) -> u16 {
    let v = SB[(i & 0xFF) as usize];
    let x = xt(v);
    (u16::from(x) << 8) | u16::from(x ^ v)
}

fn tk_s(v: u16) -> u16 {
    let a = tk_sb16(v & 0xFF);
    let b = tk_sb16(v >> 8);
    a ^ b.rotate_left(8)
}

fn le16(p: &[u8]) -> u16 {
    u16::from(p[0]) | u16::from(p[1]) << 8
}

fn ror1(x: u16) -> u16 {
    x.rotate_right(1)
}

fn crc32b(p: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in p {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg());
        }
    }
    !c
}

/// TKIP 복호 (`tkip_decrypt`, 수신 전용): `body` = IV 8 + 암호문 + MIC 8 + ICV 4. 평문 길이(MIC 제외), 틀리면 `Err(-2)`(ICV)·`Err(-1)`(형식).
/// Michael MIC 은 검사하지 않는다.
pub fn tkip_decrypt(tk: &[u8; 16], hdr: &[u8], body: &[u8], out: &mut [u8]) -> Result<usize, i32> {
    if body.len() < 8 + 12 || body[3] & 0x20 == 0 {
        return Err(-1);
    }
    let ta = &hdr[10..16];
    let iv16 = u16::from(body[0]) << 8 | u16::from(body[2]);
    let iv32 = u32::from(body[4]) | u32::from(body[5]) << 8 | u32::from(body[6]) << 16 | u32::from(body[7]) << 24;
    let mut p = [iv32 as u16, (iv32 >> 16) as u16, le16(ta), le16(&ta[2..]), le16(&ta[4..])];
    for i in 0..8u16 {
        let j = 2 * (i as usize & 1);
        p[0] = p[0].wrapping_add(tk_s(p[4] ^ le16(&tk[j..])));
        p[1] = p[1].wrapping_add(tk_s(p[0] ^ le16(&tk[4 + j..])));
        p[2] = p[2].wrapping_add(tk_s(p[1] ^ le16(&tk[8 + j..])));
        p[3] = p[3].wrapping_add(tk_s(p[2] ^ le16(&tk[12 + j..])));
        p[4] = p[4].wrapping_add(tk_s(p[3] ^ le16(&tk[j..]))).wrapping_add(i);
    }
    let mut q = [p[0], p[1], p[2], p[3], p[4], p[4].wrapping_add(iv16)];
    q[0] = q[0].wrapping_add(tk_s(q[5] ^ le16(tk)));
    q[1] = q[1].wrapping_add(tk_s(q[0] ^ le16(&tk[2..])));
    q[2] = q[2].wrapping_add(tk_s(q[1] ^ le16(&tk[4..])));
    q[3] = q[3].wrapping_add(tk_s(q[2] ^ le16(&tk[6..])));
    q[4] = q[4].wrapping_add(tk_s(q[3] ^ le16(&tk[8..])));
    q[5] = q[5].wrapping_add(tk_s(q[4] ^ le16(&tk[10..])));
    q[0] = q[0].wrapping_add(ror1(q[5] ^ le16(&tk[12..])));
    q[1] = q[1].wrapping_add(ror1(q[0] ^ le16(&tk[14..])));
    q[2] = q[2].wrapping_add(ror1(q[1]));
    q[3] = q[3].wrapping_add(ror1(q[2]));
    q[4] = q[4].wrapping_add(ror1(q[3]));
    q[5] = q[5].wrapping_add(ror1(q[4]));
    let mut key = [0u8; 16];
    key[0] = (iv16 >> 8) as u8;
    key[1] = (((iv16 >> 8) | 0x20) & 0x7F) as u8;
    key[2] = iv16 as u8;
    key[3] = (((q[5] ^ le16(tk)) >> 1) & 0xFF) as u8;
    for i in 0..6 {
        key[4 + 2 * i] = q[i] as u8;
        key[5 + 2 * i] = (q[i] >> 8) as u8;
    }
    let mut s = [0u8; 256];
    for (i, v) in s.iter_mut().enumerate() {
        *v = i as u8;
    }
    let mut j = 0usize;
    for i in 0..256 {
        j = (j + usize::from(s[i]) + usize::from(key[i & 15])) & 255;
        s.swap(i, j);
    }
    let n = body.len() - 8;
    let plain = n - 4;
    if plain > 1900 {
        return Err(-1);
    }
    let mut tmp = [0u8; 1920];
    let (mut i, mut j) = (0usize, 0usize);
    for k in 0..n {
        i = (i + 1) & 255;
        j = (j + usize::from(s[i])) & 255;
        s.swap(i, j);
        tmp[k] = body[8 + k] ^ s[(usize::from(s[i]) + usize::from(s[j])) & 255];
    }
    let c = crc32b(&tmp[..plain]);
    let got = u32::from_le_bytes([tmp[plain], tmp[plain + 1], tmp[plain + 2], tmp[plain + 3]]);
    if c != got {
        return Err(-2);
    }
    if plain < 8 {
        return Ok(0);
    }
    out[..plain - 8].copy_from_slice(&tmp[..plain - 8]); // 끝의 Michael MIC 8 바이트는 뺌
    Ok(plain - 8)
}
