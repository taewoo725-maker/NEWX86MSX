// made in Kim.T.W. 수정일 : 2026-11-28
//! MSX-BASIC 프로그램(메모리의 토큰)을 글(LIST 와 같은 모양)로 바꾸기 (9.0.23 `kernel/basictxt.c`·`basictxt.h` 이식 — 플랫폼과 무관).
//!
//! `peek` 로 MSX 메모리를 읽는다. 줄 끝은 CR LF. 9.0.23 과 같은 규칙: `:ELSE` → `ELSE`, `:REM'` → `'`, REM 은 끝까지 그대로, DATA 는 `:` 까지 그대로,
//! 문자열 안은 그대로, 정수·줄 번호·&O·&H·단정도·배정도(BCD)를 글로. 줄 연결이 깨지면 거기까지만 돌려준다.

const TOK1: [&str; 124] = [
    "END", "FOR", "NEXT", "DATA", "INPUT", "DIM", "READ", "LET", "GOTO", "RUN", "IF", "RESTORE", "GOSUB", "RETURN", "REM", "STOP", "PRINT", "CLEAR", "LIST", "NEW", "ON", "WAIT", "DEF", "POKE", "CONT", "CSAVE",
    "CLOAD", "OUT", "LPRINT", "LLIST", "CLS", "WIDTH", "ELSE", "TRON", "TROFF", "SWAP", "ERASE", "ERROR", "RESUME", "DELETE", "AUTO", "RENUM", "DEFSTR", "DEFINT", "DEFSNG", "DEFDBL", "LINE", "OPEN", "FIELD",
    "GET", "PUT", "CLOSE", "LOAD", "MERGE", "FILES", "LSET", "RSET", "SAVE", "LFILES", "CIRCLE", "COLOR", "DRAW", "PAINT", "BEEP", "PLAY", "PSET", "PRESET", "SOUND", "SCREEN", "VPOKE", "SPRITE", "VDP", "BASE",
    "CALL", "TIME", "KEY", "MAX", "MOTOR", "BLOAD", "BSAVE", "DSKO$", "SET", "NAME", "KILL", "IPL", "COPY", "CMD", "LOCATE", "TO", "THEN", "TAB(", "STEP", "USR", "FN", "SPC(", "NOT", "ERL", "ERR", "STRING$",
    "USING", "INSTR", "'", "VARPTR", "CSRLIN", "ATTR$", "DSKI$", "OFF", "INKEY$", "POINT", ">", "=", "<", "+", "-", "*", "/", "^", "AND", "OR", "XOR", "EQV", "IMP", "MOD", "\\",
];

/// 0xFF 0x81~: 함수
const TOK2: [&str; 48] = [
    "LEFT$", "RIGHT$", "MID$", "SGN", "INT", "ABS", "SQR", "RND", "SIN", "LOG", "EXP", "COS", "TAN", "ATN", "FRE", "INP", "POS", "LEN", "STR$", "VAL", "ASC", "CHR$", "PEEK", "VPEEK", "SPACE$", "OCT$", "HEX$",
    "LPOS", "BIN$", "CINT", "CSNG", "CDBL", "FIX", "STICK", "STRIG", "PDL", "PAD", "DSKF", "FPOS", "CVI", "CVS", "CVD", "EOF", "LOC", "LOF", "MKI$", "MKS$", "MKD$",
];

const T_REM: u8 = 0x8F;
const T_DATA: u8 = 0x84;
const T_ELSE: u8 = 0xA1;
const T_QUOTE: u8 = 0xE6;

/// 변환 오류
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BasError {
    /// 프로그램이 없거나 메모리 모양이 이상함 (BASIC 이 아님)
    NotBasic,
    /// 출력 자리가 모자람
    NoRoom,
}

struct Out<'a> {
    o: &'a mut [u8],
    n: usize,
    err: bool,
}

impl Out<'_> {
    fn put(&mut self, c: u8) {
        if self.n < self.o.len() {
            self.o[self.n] = c;
            self.n += 1;
        } else {
            self.err = true;
        }
    }
    fn puts(&mut self, s: &str) {
        for &c in s.as_bytes() {
            self.put(c);
        }
    }
    fn putu(&mut self, mut v: u32) {
        let mut t = [0u8; 12];
        let mut k = 0;
        loop {
            t[k] = b'0' + (v % 10) as u8;
            k += 1;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        while k > 0 {
            k -= 1;
            self.put(t[k]);
        }
    }
}

/// BCD 실수 (`b[0]` = 부호·지수, `b[1..]` = BCD 두 자리씩). MSX LIST 처럼: 고정 소수점 또는 E 표기, 필요하면 `!` `#`
fn putreal(w: &mut Out<'_>, b: &[u8], dbl: bool) {
    if b[0] & 0x7F == 0 {
        w.puts("0");
        w.put(if dbl { b'#' } else { b'!' });
        return;
    }
    let mut d = [0u8; 16];
    let mut nd = 0usize;
    for &x in &b[1..] {
        d[nd] = b'0' + (x >> 4);
        d[nd + 1] = b'0' + (x & 15);
        nd += 2;
    }
    while nd > 1 && d[nd - 1] == b'0' {
        nd -= 1;
    }
    let e = i32::from(b[0] & 0x7F) - 0x40; // 값 = 0.d × 10^e
    let prec = if dbl { 14 } else { 6 };
    if b[0] & 0x80 != 0 {
        w.put(b'-');
    }
    let mut has = false;
    if (-1..=prec).contains(&e) {
        // 고정 소수점
        if e <= 0 {
            w.put(b'.');
            for _ in 0..-e {
                w.put(b'0');
            }
            for &c in &d[..nd] {
                w.put(c);
            }
            has = true;
        } else {
            for i in 0..e as usize {
                w.put(d.get(i).copied().filter(|_| i < nd).unwrap_or(b'0'));
            }
            if nd > e as usize {
                w.put(b'.');
                for &c in &d[e as usize..nd] {
                    w.put(c);
                }
                has = true;
            }
        }
    } else {
        // E 표기
        w.put(d[0]);
        if nd > 1 {
            w.put(b'.');
            for &c in &d[1..nd] {
                w.put(c);
            }
        }
        w.put(if dbl { b'D' } else { b'E' });
        let mut x = e - 1;
        w.put(if x < 0 { b'-' } else { b'+' });
        if x < 0 {
            x = -x;
        }
        w.put(b'0' + (x / 10) as u8);
        w.put(b'0' + (x % 10) as u8);
        has = true;
    }
    if dbl && !has && nd <= 6 {
        w.put(b'#'); // 1# 처럼: 안 붙이면 단정도로 읽힘
    } else if !dbl && !has {
        w.put(b'!'); // 40000! 처럼: 안 붙이면 정수로 읽힘
    }
}

/// 한 줄(토큰, 0 으로 끝)을 글로. 돌려주는 것 = 쓴 바이트 수 (`None` = 모자람)
pub fn detok_line(peek: &mut dyn FnMut(u16) -> u8, mut p: u16, out: &mut [u8]) -> Option<usize> {
    let mut w = Out { o: out, n: 0, err: false };
    let (mut quote, mut data) = (false, false);
    let mut guard = 0u32;
    loop {
        guard += 1;
        if guard > 1024 {
            break; // 줄이 0 으로 안 끝남: 그만
        }
        let c = peek(p);
        p = p.wrapping_add(1);
        if c == 0 {
            break;
        }
        if quote {
            w.put(c);
            if c == b'"' {
                quote = false;
            }
            continue;
        }
        if c == b'"' {
            w.put(b'"');
            quote = true;
            continue;
        }
        if data {
            if c == b':' {
                data = false;
            }
            w.put(c);
            continue;
        }
        if c == b':' && peek(p) == T_ELSE {
            continue; // :ELSE → ELSE
        }
        if c == b':' && peek(p) == T_REM && peek(p.wrapping_add(1)) == T_QUOTE {
            // :REM' → '
            w.put(b'\'');
            p = p.wrapping_add(2);
            loop {
                let q = peek(p);
                if q == 0 {
                    break;
                }
                let g = guard;
                guard += 1;
                if g >= 1024 {
                    break;
                }
                w.put(q);
                p = p.wrapping_add(1);
            }
            continue;
        }
        if c == T_REM {
            // REM: 끝까지 그대로
            w.puts("REM");
            loop {
                let q = peek(p);
                if q == 0 {
                    break;
                }
                let g = guard;
                guard += 1;
                if g >= 1024 {
                    break;
                }
                w.put(q);
                p = p.wrapping_add(1);
            }
            continue;
        }
        if (0x81..=0xFC).contains(&c) {
            w.puts(TOK1[usize::from(c - 0x81)]);
            if c == T_DATA {
                data = true;
            }
            continue;
        }
        if c == 0xFF {
            let f = peek(p);
            p = p.wrapping_add(1);
            if (0x81..=0xB0).contains(&f) {
                w.puts(TOK2[usize::from(f - 0x81)]);
            }
            continue;
        }
        if (0x11..=0x1A).contains(&c) {
            w.put(b'0' + c - 0x11);
            continue;
        }
        if c == 0x0F {
            let v = peek(p);
            p = p.wrapping_add(1);
            w.putu(u32::from(v));
            continue;
        }
        if matches!(c, 0x1C | 0x0B | 0x0C | 0x0E | 0x0D) {
            let v = u16::from(peek(p)) | u16::from(peek(p.wrapping_add(1))) << 8;
            p = p.wrapping_add(2);
            if c == 0x1C || c == 0x0E {
                w.putu(u32::from(v)); // 정수 (음수는 앞에 - 토큰) / 줄 번호
                continue;
            }
            if c == 0x0D {
                // RUN 뒤 줄 주소: 그 줄의 번호
                let ln = u16::from(peek(v.wrapping_add(3))) | u16::from(peek(v.wrapping_add(4))) << 8;
                w.putu(u32::from(ln));
                continue;
            }
            let mut t = [0u8; 8];
            let mut k = 0usize;
            let mut v = v;
            w.puts(if c == 0x0B { "&O" } else { "&H" });
            if c == 0x0B {
                loop {
                    t[k] = b'0' + (v & 7) as u8;
                    k += 1;
                    v >>= 3;
                    if v == 0 {
                        break;
                    }
                }
            } else {
                loop {
                    t[k] = b"0123456789ABCDEF"[usize::from(v & 15)];
                    k += 1;
                    v >>= 4;
                    if v == 0 {
                        break;
                    }
                }
            }
            while k > 0 {
                k -= 1;
                w.put(t[k]);
            }
            continue;
        }
        if c == 0x1D || c == 0x1F {
            // 단정도 4바이트, 배정도 8바이트
            let nb = if c == 0x1D { 4 } else { 8 };
            let mut b = [0u8; 8];
            for slot in b.iter_mut().take(nb) {
                *slot = peek(p);
                p = p.wrapping_add(1);
            }
            putreal(&mut w, &b[..nb], c == 0x1F);
            continue;
        }
        w.put(c); // 글자 그대로 (변수 이름, 기호, 빈칸)
    }
    if w.err { None } else { Some(w.n) }
}

/// 시작 주소 `txttab` 의 프로그램을 글로. 돌려주는 것 = (바이트 수, 줄 수). 프로그램 모양이 처음부터 틀리면 `NotBasic`
pub fn detok_at(peek: &mut dyn FnMut(u16) -> u8, txttab: u16, out: &mut [u8]) -> Result<(usize, u32), BasError> {
    let mut p = txttab;
    let mut last = 0u16;
    let mut n = 0usize;
    let mut cnt = 0u32;
    loop {
        let link = u16::from(peek(p)) | u16::from(peek(p.wrapping_add(1))) << 8;
        if link == 0 {
            break;
        }
        let ln = u16::from(peek(p.wrapping_add(2))) | u16::from(peek(p.wrapping_add(3))) << 8;
        if link <= p || link >= 0xF380 || (cnt != 0 && ln <= last) || ln > 65529 {
            // 모양이 깨짐: 거기까지
            return if cnt != 0 { Ok((n, cnt)) } else { Err(BasError::NotBasic) };
        }
        let mut w = Out { o: &mut out[n..], n: 0, err: false };
        w.putu(u32::from(ln));
        w.put(b' ');
        if w.err {
            return Err(BasError::NoRoom);
        }
        n += w.n;
        let k = detok_line(peek, p.wrapping_add(4), &mut out[n..]).ok_or(BasError::NoRoom)?;
        n += k;
        if n + 2 > out.len() {
            return Err(BasError::NoRoom);
        }
        out[n] = b'\r';
        out[n + 1] = b'\n';
        n += 2;
        last = ln;
        cnt += 1;
        p = link;
        if cnt > 20000 {
            break;
        }
    }
    Ok((n, cnt))
}

/// 메모리의 BASIC 프로그램(TXTTAB F676h)을 글로. 프로그램 자리가 RAM(8000h~)이 아니면 `NotBasic`
pub fn detok(peek: &mut dyn FnMut(u16) -> u8, out: &mut [u8]) -> Result<(usize, u32), BasError> {
    let txttab = u16::from(peek(0xF676)) | u16::from(peek(0xF677)) << 8;
    if !(0x8000..0xF000).contains(&txttab) {
        return Err(BasError::NotBasic);
    }
    detok_at(peek, txttab, out)
}

