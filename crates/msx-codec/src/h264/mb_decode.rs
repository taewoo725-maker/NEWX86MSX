// made in Kim.T.W. 수정일 : 2026-11-28
//! 매크로블록 복원 (원본 `h264bsdDecodeMacroblock`): 잔차 역양자화·역변환 → 예측 → 그림에 쓰기

use super::image::Image;
use super::inter::inter_prediction;
use super::intra::intra_prediction;
use super::macroblock_layer::*;
use super::transform::{process_block, process_chroma_dc, process_luma_dc};
use super::{EMPTY_RESIDUAL, NOK, OK, QP_C};

/// 잔차 블록 24개를 역양자화·역변환한다 (원본 `ProcessResidual`)
fn process_residual(m: &MbStorage, layer: &mut MacroblockLayer) -> u32 {
    let level = &mut layer.residual.level;
    let cmap = &layer.residual.coeff_map;
    let tc = &m.total_coeff;
    if mb_part_pred_mode(m.mb_type) == PRED_MODE_INTRA16X16 {
        if tc[24] != 0 {
            process_luma_dc(&mut level[24], m.qp_y);
        }
        let dc = level[24];
        let idx = dc_coeff_index();
        for i in 0..16 {
            level[i][0] = dc[idx[i] as usize];
            if level[i][0] != 0 || tc[i] != 0 {
                if process_block(&mut level[i], m.qp_y, true, cmap[i]) != OK {
                    return NOK;
                }
            } else {
                level[i][0] = EMPTY_RESIDUAL;
            }
        }
    } else {
        for i in 0..16 {
            if tc[i] != 0 {
                if process_block(&mut level[i], m.qp_y, false, cmap[i]) != OK {
                    return NOK;
                }
            } else {
                level[i][0] = EMPTY_RESIDUAL;
            }
        }
    }
    let chroma_qp = QP_C[(m.qp_y as i32).wrapping_add(m.chroma_qp_index_offset).clamp(0, 51) as usize];
    if tc[25] != 0 || tc[26] != 0 {
        process_chroma_dc(&mut level[25], chroma_qp);
    }
    let cdc = level[25];
    for i in 0..8 {
        let b = 16 + i;
        level[b][0] = cdc[i];
        if level[b][0] != 0 || tc[b] != 0 {
            if process_block(&mut level[b], chroma_qp, true, cmap[b]) != OK {
                return NOK;
            }
        } else {
            level[b][0] = EMPTY_RESIDUAL;
        }
    }
    OK
}

/// 해독한 매크로블록 층을 그림에 복원한다. `qp_y` 는 슬라이스 안에서 이어지는 양자화 값
#[allow(clippy::too_many_arguments)]
pub fn decode_macroblock(
    mbs: &mut [MbStorage],
    cur: u32,
    layer: &mut MacroblockLayer,
    arena: &mut [u8],
    cur_off: usize,
    width: u32,
    height: u32,
    ref_off: &dyn Fn(u32) -> Option<u32>,
    qp_y: &mut i32,
    constrained: bool,
    data: &mut [u8; 384],
) -> u32 {
    let size = (width * height * 384) as usize;
    let mb_type = layer.mb_type;
    {
        let m = &mut mbs[cur as usize];
        m.mb_type = mb_type;
        m.decoded += 1;
    }
    if mb_type == I_PCM {
        let m = &mut mbs[cur as usize];
        m.qp_y = 0;
        if m.decoded > 1 {
            m.total_coeff[..24].fill(16);
            return OK;
        }
        for i in 0..24 {
            m.total_coeff[i] = 16;
            for j in 0..16 {
                data[i * 16 + j] = layer.residual.level[i][j] as u8;
            }
        }
        let mut image = Image { data: &mut arena[cur_off..cur_off + size], width, height };
        image.write_macroblock(cur, data);
        return OK;
    }
    if mb_type != P_SKIP {
        {
            let m = &mut mbs[cur as usize];
            m.total_coeff = layer.residual.total_coeff;
            if layer.mb_qp_delta != 0 {
                *qp_y += layer.mb_qp_delta;
                if *qp_y < 0 {
                    *qp_y += 52;
                } else if *qp_y >= 52 {
                    *qp_y -= 52;
                }
            }
            m.qp_y = *qp_y as u32;
        }
        let m = mbs[cur as usize].clone();
        if process_residual(&m, layer) != OK {
            return NOK;
        }
    } else {
        let m = &mut mbs[cur as usize];
        m.total_coeff = [0; 27];
        m.qp_y = *qp_y as u32;
    }
    if mb_part_pred_mode(mb_type) != PRED_MODE_INTER {
        let mut image = Image { data: &mut arena[cur_off..cur_off + size], width, height };
        intra_prediction(mbs, cur, layer, &mut image, constrained, data)
    } else {
        inter_prediction(mbs, cur, layer, arena, cur_off, width, height, ref_off, data)
    }
}
