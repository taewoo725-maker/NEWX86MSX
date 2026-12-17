// made in Kim.T.W. 수정일 : 2026-11-28
//! 인터 예측: 움직임 벡터 예측과 매크로블록 예측 (원본 `h264bsd_inter_prediction.c`). 참조 그림은 `ref_off(번호)` 가 돌려주는 작업 영역 안의 위치로 가리킨다.

use super::image::Image;
use super::macroblock_layer::*;
use super::neighbour::*;
use super::reconstruct::predict_samples;
use super::{NOK, OK};

#[derive(Clone, Copy)]
struct InterNeighbour {
    available: bool,
    ref_index: u32,
    mv: Mv,
}

const fn n(mb: u8, index: u8) -> Neighbour {
    Neighbour { mb, index }
}
const NA: Neighbour = n(MB_NA, 0);
const A: u8 = MB_A;
const B: u8 = MB_B;
const C: u8 = MB_C;
const D: u8 = MB_D;
const CU: u8 = MB_CURR;

type SubPart = [[[Neighbour; 4]; 4]; 4];

const N_A_SUB_PART: SubPart = [
    [[n(A, 5), NA, NA, NA], [n(A, 5), n(A, 7), NA, NA], [n(A, 5), n(CU, 0), NA, NA], [n(A, 5), n(CU, 0), n(A, 7), n(CU, 2)]],
    [[n(CU, 1), NA, NA, NA], [n(CU, 1), n(CU, 3), NA, NA], [n(CU, 1), n(CU, 4), NA, NA], [n(CU, 1), n(CU, 4), n(CU, 3), n(CU, 6)]],
    [[n(A, 13), NA, NA, NA], [n(A, 13), n(A, 15), NA, NA], [n(A, 13), n(CU, 8), NA, NA], [n(A, 13), n(CU, 8), n(A, 15), n(CU, 10)]],
    [[n(CU, 9), NA, NA, NA], [n(CU, 9), n(CU, 11), NA, NA], [n(CU, 9), n(CU, 12), NA, NA], [n(CU, 9), n(CU, 12), n(CU, 11), n(CU, 14)]],
];
const N_B_SUB_PART: SubPart = [
    [[n(B, 10), NA, NA, NA], [n(B, 10), n(CU, 0), NA, NA], [n(B, 10), n(B, 11), NA, NA], [n(B, 10), n(B, 11), n(CU, 0), n(CU, 1)]],
    [[n(B, 14), NA, NA, NA], [n(B, 14), n(CU, 4), NA, NA], [n(B, 14), n(B, 15), NA, NA], [n(B, 14), n(B, 15), n(CU, 4), n(CU, 5)]],
    [[n(CU, 2), NA, NA, NA], [n(CU, 2), n(CU, 8), NA, NA], [n(CU, 2), n(CU, 3), NA, NA], [n(CU, 2), n(CU, 3), n(CU, 8), n(CU, 9)]],
    [[n(CU, 6), NA, NA, NA], [n(CU, 6), n(CU, 12), NA, NA], [n(CU, 6), n(CU, 7), NA, NA], [n(CU, 6), n(CU, 7), n(CU, 12), n(CU, 13)]],
];
const N_C_SUB_PART: SubPart = [
    [[n(B, 14), NA, NA, NA], [n(B, 14), n(MB_NA, 4), NA, NA], [n(B, 11), n(B, 14), NA, NA], [n(B, 11), n(B, 14), n(CU, 1), n(MB_NA, 4)]],
    [[n(C, 10), NA, NA, NA], [n(C, 10), NA, NA, NA], [n(B, 15), n(C, 10), NA, NA], [n(B, 15), n(C, 10), n(CU, 5), NA]],
    [[n(CU, 6), NA, NA, NA], [n(CU, 6), n(MB_NA, 12), NA, NA], [n(CU, 3), n(CU, 6), NA, NA], [n(CU, 3), n(CU, 6), n(CU, 9), n(MB_NA, 12)]],
    [[n(MB_NA, 2), NA, NA, NA], [n(MB_NA, 2), n(MB_NA, 8), NA, NA], [n(CU, 7), n(MB_NA, 2), NA, NA], [n(CU, 7), n(MB_NA, 2), n(CU, 13), n(MB_NA, 8)]],
];
const N_D_SUB_PART: SubPart = [
    [[n(D, 15), NA, NA, NA], [n(D, 15), n(A, 5), NA, NA], [n(D, 15), n(B, 10), NA, NA], [n(D, 15), n(B, 10), n(A, 5), n(CU, 0)]],
    [[n(B, 11), NA, NA, NA], [n(B, 11), n(CU, 1), NA, NA], [n(B, 11), n(B, 14), NA, NA], [n(B, 11), n(B, 14), n(CU, 1), n(CU, 4)]],
    [[n(A, 7), NA, NA, NA], [n(A, 7), n(A, 13), NA, NA], [n(A, 7), n(CU, 2), NA, NA], [n(A, 7), n(CU, 2), n(A, 13), n(CU, 8)]],
    [[n(CU, 3), NA, NA, NA], [n(CU, 3), n(CU, 9), NA, NA], [n(CU, 3), n(CU, 6), NA, NA], [n(CU, 3), n(CU, 6), n(CU, 9), n(CU, 12)]],
];

fn median(a: i32, b: i32, c: i32) -> i32 {
    let (mut max, mut min) = (a, a);
    if b > max {
        max = b;
    } else if b < min {
        min = b;
    }
    if c > max {
        max
    } else if c < min {
        min
    } else {
        c
    }
}

fn get_inter_neighbour(mbs: &[MbStorage], slice_id: u32, n_mb: u32, index: usize) -> InterNeighbour {
    let mut r = InterNeighbour { available: false, ref_index: 0xFFFF_FFFF, mv: Mv::default() };
    if n_mb != NO_MB && slice_id == mbs[n_mb as usize].slice_id {
        let m = &mbs[n_mb as usize];
        r.available = true;
        if m.mb_type <= P_8X8REF0 {
            r.mv = m.mv[index];
            r.ref_index = m.ref_pic[index >> 2];
        }
    }
    r
}

fn get_prediction_mv(a: &[InterNeighbour; 3], ref_index: u32) -> Mv {
    if a[1].available || a[2].available || !a[0].available {
        let is_a = a[0].ref_index == ref_index;
        let is_b = a[1].ref_index == ref_index;
        let is_c = a[2].ref_index == ref_index;
        if u32::from(is_a) + u32::from(is_b) + u32::from(is_c) != 1 {
            Mv {
                hor: median(i32::from(a[0].mv.hor), i32::from(a[1].mv.hor), i32::from(a[2].mv.hor)) as i16,
                ver: median(i32::from(a[0].mv.ver), i32::from(a[1].mv.ver), i32::from(a[2].mv.ver)) as i16,
            }
        } else if is_a {
            a[0].mv
        } else if is_b {
            a[1].mv
        } else {
            a[2].mv
        }
    } else {
        a[0].mv
    }
}

/// 차분 + 예측, 범위 밖이면 `None`
fn add_mv(mvd: Mv, pred: Mv) -> Option<Mv> {
    let mv = Mv { hor: mvd.hor.wrapping_add(pred.hor), ver: mvd.ver.wrapping_add(pred.ver) };
    if (i32::from(mv.hor) + 8192) as u32 >= 16384 || (i32::from(mv.ver) + 2048) as u32 >= 4096 {
        None
    } else {
        Some(mv)
    }
}

type RefOff<'a> = &'a dyn Fn(u32) -> Option<u32>;

fn dummy() -> InterNeighbour {
    InterNeighbour { available: false, ref_index: 0, mv: Mv::default() }
}

fn mv_prediction_16x16(mbs: &mut [MbStorage], cur: u32, pred: &MbPred, ref_off: RefOff<'_>) -> u32 {
    let (slice_id, mb_a, mb_b, mb_c, mb_d, mb_type) = {
        let m = &mbs[cur as usize];
        (m.slice_id, m.mb_a, m.mb_b, m.mb_c, m.mb_d, m.mb_type)
    };
    let ref_index = pred.ref_idx_l0[0];
    let mut a = [dummy(); 3];
    a[0] = get_inter_neighbour(mbs, slice_id, mb_a, 5);
    a[1] = get_inter_neighbour(mbs, slice_id, mb_b, 10);
    let zero = |x: &InterNeighbour| x.mv.hor == 0 && x.mv.ver == 0;
    let mv;
    if mb_type == P_SKIP && (!a[0].available || !a[1].available || (a[0].ref_index == 0 && zero(&a[0])) || (a[1].ref_index == 0 && zero(&a[1]))) {
        mv = Mv { hor: 0, ver: 0 };
    } else {
        a[2] = get_inter_neighbour(mbs, slice_id, mb_c, 10);
        if !a[2].available {
            a[2] = get_inter_neighbour(mbs, slice_id, mb_d, 15);
        }
        let mv_pred = get_prediction_mv(&a, ref_index);
        match add_mv(pred.mvd_l0[0], mv_pred) {
            Some(v) => mv = v,
            None => return NOK,
        }
    }
    let Some(addr) = ref_off(ref_index) else { return NOK };
    let m = &mut mbs[cur as usize];
    m.mv = [mv; 16];
    m.ref_pic = [ref_index; 4];
    m.ref_addr = [addr; 4];
    OK
}

fn mv_prediction_16x8(mbs: &mut [MbStorage], cur: u32, pred: &MbPred, ref_off: RefOff<'_>) -> u32 {
    let (slice_id, mb_a, mb_b, mb_c, mb_d) = {
        let m = &mbs[cur as usize];
        (m.slice_id, m.mb_a, m.mb_b, m.mb_c, m.mb_d)
    };
    let mut a = [dummy(); 3];
    let mut ref_index = pred.ref_idx_l0[0];
    a[1] = get_inter_neighbour(mbs, slice_id, mb_b, 10);
    let mv_pred;
    if a[1].ref_index == ref_index {
        mv_pred = a[1].mv;
    } else {
        a[0] = get_inter_neighbour(mbs, slice_id, mb_a, 5);
        a[2] = get_inter_neighbour(mbs, slice_id, mb_c, 10);
        if !a[2].available {
            a[2] = get_inter_neighbour(mbs, slice_id, mb_d, 15);
        }
        mv_pred = get_prediction_mv(&a, ref_index);
    }
    let Some(mv) = add_mv(pred.mvd_l0[0], mv_pred) else { return NOK };
    let Some(addr) = ref_off(ref_index) else { return NOK };
    {
        let m = &mut mbs[cur as usize];
        for i in 0..8 {
            m.mv[i] = mv;
        }
        m.ref_pic[0] = ref_index;
        m.ref_pic[1] = ref_index;
        m.ref_addr[0] = addr;
        m.ref_addr[1] = addr;
    }
    ref_index = pred.ref_idx_l0[1];
    a[0] = get_inter_neighbour(mbs, slice_id, mb_a, 13);
    let mv_pred;
    if a[0].ref_index == ref_index {
        mv_pred = a[0].mv;
    } else {
        a[1].available = true;
        a[1].ref_index = mbs[cur as usize].ref_pic[0];
        a[1].mv = mbs[cur as usize].mv[0];
        a[2] = get_inter_neighbour(mbs, slice_id, mb_a, 7);
        mv_pred = get_prediction_mv(&a, ref_index);
    }
    let Some(mv) = add_mv(pred.mvd_l0[1], mv_pred) else { return NOK };
    let Some(addr) = ref_off(ref_index) else { return NOK };
    let m = &mut mbs[cur as usize];
    for i in 8..16 {
        m.mv[i] = mv;
    }
    m.ref_pic[2] = ref_index;
    m.ref_pic[3] = ref_index;
    m.ref_addr[2] = addr;
    m.ref_addr[3] = addr;
    OK
}

fn mv_prediction_8x16(mbs: &mut [MbStorage], cur: u32, pred: &MbPred, ref_off: RefOff<'_>) -> u32 {
    let (slice_id, mb_a, mb_b, mb_c, mb_d) = {
        let m = &mbs[cur as usize];
        (m.slice_id, m.mb_a, m.mb_b, m.mb_c, m.mb_d)
    };
    let mut a = [dummy(); 3];
    let mut ref_index = pred.ref_idx_l0[0];
    a[0] = get_inter_neighbour(mbs, slice_id, mb_a, 5);
    let mv_pred;
    if a[0].ref_index == ref_index {
        mv_pred = a[0].mv;
    } else {
        a[1] = get_inter_neighbour(mbs, slice_id, mb_b, 10);
        a[2] = get_inter_neighbour(mbs, slice_id, mb_b, 14);
        if !a[2].available {
            a[2] = get_inter_neighbour(mbs, slice_id, mb_d, 15);
        }
        mv_pred = get_prediction_mv(&a, ref_index);
    }
    let Some(mv) = add_mv(pred.mvd_l0[0], mv_pred) else { return NOK };
    let Some(addr) = ref_off(ref_index) else { return NOK };
    {
        let m = &mut mbs[cur as usize];
        for i in [0, 1, 2, 3, 8, 9, 10, 11] {
            m.mv[i] = mv;
        }
        m.ref_pic[0] = ref_index;
        m.ref_pic[2] = ref_index;
        m.ref_addr[0] = addr;
        m.ref_addr[2] = addr;
    }
    ref_index = pred.ref_idx_l0[1];
    a[2] = get_inter_neighbour(mbs, slice_id, mb_c, 10);
    if !a[2].available {
        a[2] = get_inter_neighbour(mbs, slice_id, mb_b, 11);
    }
    let mv_pred;
    if a[2].ref_index == ref_index {
        mv_pred = a[2].mv;
    } else {
        a[0].available = true;
        a[0].ref_index = mbs[cur as usize].ref_pic[0];
        a[0].mv = mbs[cur as usize].mv[0];
        a[1] = get_inter_neighbour(mbs, slice_id, mb_b, 14);
        mv_pred = get_prediction_mv(&a, ref_index);
    }
    let Some(mv) = add_mv(pred.mvd_l0[1], mv_pred) else { return NOK };
    let Some(addr) = ref_off(ref_index) else { return NOK };
    let m = &mut mbs[cur as usize];
    for i in [4, 5, 6, 7, 12, 13, 14, 15] {
        m.mv[i] = mv;
    }
    m.ref_pic[1] = ref_index;
    m.ref_pic[3] = ref_index;
    m.ref_addr[1] = addr;
    m.ref_addr[3] = addr;
    OK
}

fn mv_prediction_sub(mbs: &mut [MbStorage], cur: u32, sub: &SubMbPred, part: usize, sub_part: usize) -> u32 {
    let slice_id = mbs[cur as usize].slice_id;
    let mode = sub_mb_part_mode(sub.sub_mb_type[part]) as usize;
    let ref_index = sub.ref_idx_l0[part];
    let mut a = [dummy(); 3];
    let nbr = |tab: &SubPart| tab[part][mode][sub_part];
    let fetch = |mbs: &[MbStorage], nn: Neighbour| {
        let nmb = get_neighbour_mb(mbs, cur, nn.mb);
        get_inter_neighbour(mbs, slice_id, nmb, usize::from(nn.index))
    };
    a[0] = fetch(mbs, nbr(&N_A_SUB_PART));
    a[1] = fetch(mbs, nbr(&N_B_SUB_PART));
    a[2] = fetch(mbs, nbr(&N_C_SUB_PART));
    if !a[2].available {
        a[2] = fetch(mbs, nbr(&N_D_SUB_PART));
    }
    let mv_pred = get_prediction_mv(&a, ref_index);
    let Some(mv) = add_mv(sub.mvd_l0[part][sub_part], mv_pred) else { return NOK };
    let m = &mut mbs[cur as usize];
    match mode {
        0 => {
            for k in 0..4 {
                m.mv[4 * part + k] = mv;
            }
        }
        1 => {
            m.mv[4 * part + 2 * sub_part] = mv;
            m.mv[4 * part + 2 * sub_part + 1] = mv;
        }
        2 => {
            m.mv[4 * part + sub_part] = mv;
            m.mv[4 * part + sub_part + 2] = mv;
        }
        _ => m.mv[4 * part + sub_part] = mv,
    }
    OK
}

fn mv_prediction_8x8(mbs: &mut [MbStorage], cur: u32, sub: &SubMbPred, ref_off: RefOff<'_>) -> u32 {
    for i in 0..4usize {
        let num = num_sub_mb_part(sub.sub_mb_type[i]);
        mbs[cur as usize].ref_pic[i] = sub.ref_idx_l0[i];
        let Some(addr) = ref_off(sub.ref_idx_l0[i]) else {
            mbs[cur as usize].ref_addr[i] = u32::MAX;
            return NOK;
        };
        mbs[cur as usize].ref_addr[i] = addr;
        for j in 0..num as usize {
            if mv_prediction_sub(mbs, cur, sub, i, j) != OK {
                return NOK;
            }
        }
    }
    OK
}

/// 인터 매크로블록 하나를 예측해 그림에 쓴다 (원본 `h264bsdInterPrediction`). `arena` 는 현재 그림(`cur_off`)과 참조 그림들이 든 작업 영역
#[allow(clippy::too_many_arguments)]
pub fn inter_prediction(mbs: &mut [MbStorage], cur: u32, layer: &MacroblockLayer, arena: &mut [u8], cur_off: usize, width: u32, height: u32, ref_off: RefOff<'_>, data: &mut [u8; 384]) -> u32 {
    let size = (width * height * 384) as usize;
    let (col, row) = ((cur % width) * 16, (cur / width) * 16);
    let mb_type = mbs[cur as usize].mb_type;
    let r = match mb_type {
        P_SKIP | P_L0_16X16 => mv_prediction_16x16(mbs, cur, &layer.mb_pred, ref_off),
        P_L0_L0_16X8 => mv_prediction_16x8(mbs, cur, &layer.mb_pred, ref_off),
        P_L0_L0_8X16 => mv_prediction_8x16(mbs, cur, &layer.mb_pred, ref_off),
        _ => mv_prediction_8x8(mbs, cur, &layer.sub_mb_pred, ref_off),
    };
    if r != OK {
        return NOK;
    }
    let m = mbs[cur as usize].clone();
    {
        let pic = |slot: usize| -> &[u8] {
            let o = m.ref_addr[slot] as usize;
            &arena[o..o + size]
        };
        let mut put = |slot: usize, mv_idx: usize, px: u32, py: u32, pw: u32, ph: u32| {
            predict_samples(data, m.mv[mv_idx], pic(slot), width, height, col, row, px, py, pw, ph);
        };
        match mb_type {
            P_SKIP | P_L0_16X16 => put(0, 0, 0, 0, 16, 16),
            P_L0_L0_16X8 => {
                put(0, 0, 0, 0, 16, 8);
                put(2, 8, 0, 8, 16, 8);
            }
            P_L0_L0_8X16 => {
                put(0, 0, 0, 0, 8, 16);
                put(1, 4, 8, 0, 8, 16);
            }
            _ => {
                for i in 0..4usize {
                    let (x, y) = (if i & 1 != 0 { 8 } else { 0 }, if i < 2 { 0 } else { 8 });
                    match sub_mb_part_mode(layer.sub_mb_pred.sub_mb_type[i]) {
                        0 => put(i, 4 * i, x, y, 8, 8),
                        1 => {
                            put(i, 4 * i, x, y, 8, 4);
                            put(i, 4 * i + 2, x, y + 4, 8, 4);
                        }
                        2 => {
                            put(i, 4 * i, x, y, 4, 8);
                            put(i, 4 * i + 1, x + 4, y, 4, 8);
                        }
                        _ => {
                            put(i, 4 * i, x, y, 4, 4);
                            put(i, 4 * i + 1, x + 4, y, 4, 4);
                            put(i, 4 * i + 2, x, y + 4, 4, 4);
                            put(i, 4 * i + 3, x + 4, y + 4, 4, 4);
                        }
                    }
                }
            }
        }
    }
    if m.decoded > 1 {
        return OK;
    }
    let mut image = Image { data: &mut arena[cur_off..cur_off + size], width, height };
    if mb_type != P_SKIP {
        image.write_output_blocks(cur, data, &layer.residual.level);
    } else {
        image.write_macroblock(cur, data);
    }
    OK
}
