// made in Kim.T.W. 수정일 : 2026-11-28
//! 그림 저장소와 출력 블록 쓰기 (원본 `h264bsd_image.c`). 그림은 밝기 `폭×높이×256` 바이트 + Cb `×64` + Cr `×64` (매크로블록 단위 크기).

use super::EMPTY_RESIDUAL;

pub const BLOCK_X: [u32; 16] = [0, 4, 0, 4, 8, 12, 8, 12, 0, 4, 0, 4, 8, 12, 8, 12];
pub const BLOCK_Y: [u32; 16] = [0, 0, 4, 4, 0, 0, 4, 4, 8, 8, 12, 12, 8, 8, 12, 12];

/// 그림 한 장을 가리키는 창 (`width`·`height` 는 매크로블록 수)
pub struct Image<'a> {
    pub data: &'a mut [u8],
    pub width: u32,
    pub height: u32,
}

impl Image<'_> {
    pub fn pic_size(&self) -> usize {
        (self.width * self.height) as usize
    }
    /// 매크로블록 `mb` 의 밝기·Cb·Cr 시작 위치
    pub fn mb_offsets(&self, mb: u32) -> (usize, usize, usize) {
        let w = self.width as usize;
        let (row, col) = (mb as usize / w, mb as usize % w);
        let luma = row * w * 256 + col * 16;
        let cb = self.pic_size() * 256 + row * w * 64 + col * 8;
        (luma, cb, cb + self.pic_size() * 64)
    }

    /// 예측·잔차가 합쳐진 매크로블록(384 바이트)을 그림에 쓴다 (원본 `h264bsdWriteMacroblock`)
    pub fn write_macroblock(&mut self, mb: u32, data: &[u8]) {
        let (luma, cb, cr) = self.mb_offsets(mb);
        let w = self.width as usize;
        for r in 0..16 {
            let o = luma + r * w * 16;
            self.data[o..o + 16].copy_from_slice(&data[r * 16..r * 16 + 16]);
        }
        for r in 0..8 {
            let o = cb + r * w * 8;
            self.data[o..o + 8].copy_from_slice(&data[256 + r * 8..256 + r * 8 + 8]);
            let o = cr + r * w * 8;
            self.data[o..o + 8].copy_from_slice(&data[320 + r * 8..320 + r * 8 + 8]);
        }
    }

    /// 예측(`data`)에 잔차를 더해 그림에 쓴다 (원본 `h264bsdWriteOutputBlocks`)
    pub fn write_output_blocks(&mut self, mb: u32, data: &[u8], residual: &[[i32; 16]]) {
        let (luma, cb, cr) = self.mb_offsets(mb);
        let pic_w = self.width as usize * 16;
        for block in 0..16usize {
            let (x, y) = (BLOCK_X[block] as usize, BLOCK_Y[block] as usize);
            let res = &residual[block];
            let src = y * 16 + x;
            let dst = luma + y * pic_w + x;
            put_block(self.data, dst, pic_w, &data[src..], 16, res);
        }
        let pic_w = pic_w / 2;
        for block in 16..24usize {
            let (x, y) = (BLOCK_X[block & 3] as usize, BLOCK_Y[block & 3] as usize);
            let res = &residual[block];
            let (base, src_base) = if block >= 20 { (cr, 320) } else { (cb, 256) };
            let src = src_base + y * 8 + x;
            let dst = base + y * pic_w + x;
            put_block(self.data, dst, pic_w, &data[src..], 8, res);
        }
    }
}

fn put_block(out: &mut [u8], dst: usize, out_stride: usize, src: &[u8], src_stride: usize, res: &[i32; 16]) {
    let empty = res[0] == EMPTY_RESIDUAL;
    for r in 0..4 {
        for c in 0..4 {
            let p = i32::from(src[r * src_stride + c]);
            out[dst + r * out_stride + c] = if empty { p as u8 } else { (p + res[r * 4 + c]).clamp(0, 255) as u8 };
        }
    }
}
