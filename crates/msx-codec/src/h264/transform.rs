// made in Kim.T.W. 수정일 : 2026-11-28
//! 역양자화·4×4 역변환 (원본 `h264bsd_transform.c`). 입력이 이상해도 멈추지 않게 정수 연산은 돌려 감는다(원본은 부호 있는 넘침이 정의되지 않음).

use super::{NOK, OK};

const LEVEL_SCALE: [[i32; 3]; 6] = [[10, 13, 16], [11, 14, 18], [13, 16, 20], [14, 18, 23], [16, 20, 25], [18, 23, 29]];

fn qp_mod6(qp: u32) -> usize {
    (qp % 6) as usize
}
fn qp_div6(qp: u32) -> u32 {
    qp / 6
}

fn out_of_range(v: i32) -> bool {
    (v.wrapping_add(512) as u32) > 1023
}

/// 블록 하나를 역양자화·역변환한다 (원본 `h264bsdProcessBlock`). `skip` = DC 를 이미 처리함(인트라 16×16·크로마), `coeff_map` = 계수가 있는 자리 비트표.
/// 결과 범위(−512..511)를 벗어나면 `NOK`
pub fn process_block(data: &mut [i32], qp: u32, skip: bool, coeff_map: u32) -> u32 {
    let qp_div = qp_div6(qp);
    let m = qp_mod6(qp);
    let tmp1 = LEVEL_SCALE[m][0] << qp_div;
    let tmp2 = LEVEL_SCALE[m][1] << qp_div;
    let tmp3 = LEVEL_SCALE[m][2] << qp_div;
    if !skip {
        data[0] = data[0].wrapping_mul(tmp1);
    }
    if coeff_map & 0xFF9C != 0 {
        let (d1, d2, d3) = (data[1], data[14], data[15]);
        data[1] = d1.wrapping_mul(tmp2);
        data[14] = d2.wrapping_mul(tmp2);
        data[15] = d3.wrapping_mul(tmp3);
        let (d1, d2, d3) = (data[2], data[5], data[4]);
        data[4] = d1.wrapping_mul(tmp2);
        data[2] = d2.wrapping_mul(tmp1);
        data[5] = d3.wrapping_mul(tmp3);
        let (d1, d2, d3) = (data[8], data[3], data[6]);
        let t0 = d1.wrapping_mul(tmp2);
        data[8] = d2.wrapping_mul(tmp1);
        data[3] = d3.wrapping_mul(tmp2);
        let (d1, d2, d3) = (data[7], data[12], data[9]);
        data[6] = d1.wrapping_mul(tmp2);
        data[7] = d2.wrapping_mul(tmp3);
        data[12] = d3.wrapping_mul(tmp2);
        data[9] = t0;
        let (d1, d2, d3) = (data[10], data[11], data[13]);
        data[13] = d1.wrapping_mul(tmp3);
        data[10] = d2.wrapping_mul(tmp1);
        data[11] = d3.wrapping_mul(tmp2);
        for row in 0..4 {
            let p = row * 4;
            let t0 = data[p].wrapping_add(data[p + 2]);
            let t1 = data[p].wrapping_sub(data[p + 2]);
            let t2 = (data[p + 1] >> 1).wrapping_sub(data[p + 3]);
            let t3 = data[p + 1].wrapping_add(data[p + 3] >> 1);
            data[p] = t0.wrapping_add(t3);
            data[p + 1] = t1.wrapping_add(t2);
            data[p + 2] = t1.wrapping_sub(t2);
            data[p + 3] = t0.wrapping_sub(t3);
        }
        for col in 0..4 {
            let t0 = data[col].wrapping_add(data[col + 8]);
            let t1 = data[col].wrapping_sub(data[col + 8]);
            let t2 = (data[col + 4] >> 1).wrapping_sub(data[col + 12]);
            let t3 = data[col + 4].wrapping_add(data[col + 12] >> 1);
            data[col] = t0.wrapping_add(t3).wrapping_add(32) >> 6;
            data[col + 4] = t1.wrapping_add(t2).wrapping_add(32) >> 6;
            data[col + 8] = t1.wrapping_sub(t2).wrapping_add(32) >> 6;
            data[col + 12] = t0.wrapping_sub(t3).wrapping_add(32) >> 6;
            if out_of_range(data[col]) || out_of_range(data[col + 4]) || out_of_range(data[col + 8]) || out_of_range(data[col + 12]) {
                return NOK;
            }
        }
    } else if coeff_map & 0x62 == 0 {
        let t0 = data[0].wrapping_add(32) >> 6;
        if out_of_range(t0) {
            return NOK;
        }
        for d in data.iter_mut().take(16) {
            *d = t0;
        }
    } else {
        data[1] = data[1].wrapping_mul(tmp2);
        data[2] = data[5].wrapping_mul(tmp1);
        data[3] = data[6].wrapping_mul(tmp2);
        let t0 = data[0].wrapping_add(data[2]);
        let t1 = data[0].wrapping_sub(data[2]);
        let t2 = (data[1] >> 1).wrapping_sub(data[3]);
        let t3 = data[1].wrapping_add(data[3] >> 1);
        data[0] = t0.wrapping_add(t3).wrapping_add(32) >> 6;
        data[1] = t1.wrapping_add(t2).wrapping_add(32) >> 6;
        data[2] = t1.wrapping_sub(t2).wrapping_add(32) >> 6;
        data[3] = t0.wrapping_sub(t3).wrapping_add(32) >> 6;
        for k in 0..4 {
            let v = data[k];
            data[4 + k] = v;
            data[8 + k] = v;
            data[12 + k] = v;
        }
        if out_of_range(data[0]) || out_of_range(data[1]) || out_of_range(data[2]) || out_of_range(data[3]) {
            return NOK;
        }
    }
    OK
}

/// 인트라 16×16 루마 DC 처리 (원본 `h264bsdProcessLumaDc`)
pub fn process_luma_dc(data: &mut [i32], qp: u32) {
    let qp_mod = qp_mod6(qp);
    let qp_div = qp_div6(qp);
    let t = data[2];
    data[2] = data[5];
    data[5] = data[4];
    data[4] = t;
    let t = data[8];
    data[8] = data[3];
    data[3] = data[6];
    data[6] = data[7];
    data[7] = data[12];
    data[12] = data[9];
    data[9] = t;
    let t = data[10];
    data[10] = data[11];
    data[11] = data[13];
    data[13] = t;
    for row in 0..4 {
        let p = row * 4;
        let t0 = data[p].wrapping_add(data[p + 2]);
        let t1 = data[p].wrapping_sub(data[p + 2]);
        let t2 = data[p + 1].wrapping_sub(data[p + 3]);
        let t3 = data[p + 1].wrapping_add(data[p + 3]);
        data[p] = t0.wrapping_add(t3);
        data[p + 1] = t1.wrapping_add(t2);
        data[p + 2] = t1.wrapping_sub(t2);
        data[p + 3] = t0.wrapping_sub(t3);
    }
    let mut lev_scale = LEVEL_SCALE[qp_mod][0];
    if qp >= 12 {
        lev_scale <<= qp_div - 2;
        for col in 0..4 {
            let t0 = data[col].wrapping_add(data[col + 8]);
            let t1 = data[col].wrapping_sub(data[col + 8]);
            let t2 = data[col + 4].wrapping_sub(data[col + 12]);
            let t3 = data[col + 4].wrapping_add(data[col + 12]);
            data[col] = t0.wrapping_add(t3).wrapping_mul(lev_scale);
            data[col + 4] = t1.wrapping_add(t2).wrapping_mul(lev_scale);
            data[col + 8] = t1.wrapping_sub(t2).wrapping_mul(lev_scale);
            data[col + 12] = t0.wrapping_sub(t3).wrapping_mul(lev_scale);
        }
    } else {
        let tmp = if 1 - qp_div as i32 == 0 { 1 } else { 2 };
        let sh = 2 - qp_div;
        for col in 0..4 {
            let t0 = data[col].wrapping_add(data[col + 8]);
            let t1 = data[col].wrapping_sub(data[col + 8]);
            let t2 = data[col + 4].wrapping_sub(data[col + 12]);
            let t3 = data[col + 4].wrapping_add(data[col + 12]);
            data[col] = t0.wrapping_add(t3).wrapping_mul(lev_scale).wrapping_add(tmp) >> sh;
            data[col + 4] = t1.wrapping_add(t2).wrapping_mul(lev_scale).wrapping_add(tmp) >> sh;
            data[col + 8] = t1.wrapping_sub(t2).wrapping_mul(lev_scale).wrapping_add(tmp) >> sh;
            data[col + 12] = t0.wrapping_sub(t3).wrapping_mul(lev_scale).wrapping_add(tmp) >> sh;
        }
    }
}

/// 크로마 DC 처리 (원본 `h264bsdProcessChromaDc`): `data` 8 개(Cb 4 + Cr 4)
pub fn process_chroma_dc(data: &mut [i32], qp: u32) {
    let qp_div = qp_div6(qp);
    let mut lev_scale = LEVEL_SCALE[qp_mod6(qp)][0];
    let lev_shift;
    if qp >= 6 {
        lev_scale <<= qp_div - 1;
        lev_shift = 0;
    } else {
        lev_shift = 1;
    }
    for base in [0usize, 4] {
        let t0 = data[base].wrapping_add(data[base + 2]);
        let t1 = data[base].wrapping_sub(data[base + 2]);
        let t2 = data[base + 1].wrapping_sub(data[base + 3]);
        let t3 = data[base + 1].wrapping_add(data[base + 3]);
        data[base] = t0.wrapping_add(t3).wrapping_mul(lev_scale) >> lev_shift;
        data[base + 1] = t0.wrapping_sub(t3).wrapping_mul(lev_scale) >> lev_shift;
        data[base + 2] = t1.wrapping_add(t2).wrapping_mul(lev_scale) >> lev_shift;
        data[base + 3] = t1.wrapping_sub(t2).wrapping_mul(lev_scale) >> lev_shift;
    }
}
