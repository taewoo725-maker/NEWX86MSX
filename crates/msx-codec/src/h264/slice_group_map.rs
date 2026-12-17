// made in Kim.T.W. 수정일 : 2026-11-28
//! 슬라이스 그룹 지도 (원본 `h264bsd_slice_group_map.c`): 매크로블록마다 어느 슬라이스 그룹인지.
//! (원본은 잘못된 PPS 값에서 지도 밖을 쓰는데, 여기서는 범위 밖이면 건너뛴다 — 올바른 스트림의 결과는 같다.)

use super::pps::PicParamSet;

fn decode_interleaved_map(map: &mut [u32], num_slice_groups: u32, run_length: &[u32], pic_size: u32) {
    let mut i = 0u32;
    loop {
        let mut group = 0u32;
        while group < num_slice_groups && i < pic_size {
            let mut j = 0u32;
            while j < run_length[group as usize] && i + j < pic_size {
                map[(i + j) as usize] = group;
                j += 1;
            }
            i = i.wrapping_add(run_length[group as usize]);
            group += 1;
        }
        if i >= pic_size {
            break;
        }
    }
}

fn decode_dispersed_map(map: &mut [u32], num_slice_groups: u32, pic_width: u32, pic_height: u32) {
    let pic_size = pic_width * pic_height;
    for i in 0..pic_size {
        map[i as usize] = ((i % pic_width) + (((i / pic_width) * num_slice_groups) >> 1)) % num_slice_groups;
    }
}

fn decode_foreground_left_over_map(map: &mut [u32], num_slice_groups: u32, top_left: &[u32], bottom_right: &[u32], pic_width: u32, pic_height: u32) {
    let pic_size = pic_width * pic_height;
    for i in 0..pic_size {
        map[i as usize] = num_slice_groups - 1;
    }
    let mut group = num_slice_groups - 1;
    while group > 0 {
        group -= 1;
        let y_top_left = top_left[group as usize] / pic_width;
        let x_top_left = top_left[group as usize] % pic_width;
        let y_bottom_right = bottom_right[group as usize] / pic_width;
        let x_bottom_right = bottom_right[group as usize] % pic_width;
        for y in y_top_left..=y_bottom_right {
            for x in x_top_left..=x_bottom_right {
                let idx = (y * pic_width + x) as usize;
                if idx < pic_size as usize {
                    map[idx] = group;
                }
            }
        }
    }
}

fn decode_box_out_map(map: &mut [u32], dir_flag: u32, units_in_slice_group0: u32, pic_width: u32, pic_height: u32) {
    let pic_size = pic_width * pic_height;
    for i in 0..pic_size {
        map[i as usize] = 1;
    }
    let mut x = (pic_width.wrapping_sub(dir_flag) >> 1) as i32;
    let mut y = (pic_height.wrapping_sub(dir_flag) >> 1) as i32;
    let (mut left_bound, mut top_bound, mut right_bound, mut bottom_bound) = (x, y, x, y);
    let mut x_dir = dir_flag as i32 - 1;
    let mut y_dir = dir_flag as i32;
    let mut k = 0u32;
    while k < units_in_slice_group0 {
        let idx = (y as u32).wrapping_mul(pic_width).wrapping_add(x as u32) as usize;
        let vacant = idx < map.len() && map[idx] == 1;
        if vacant {
            map[idx] = 0;
        }
        if x_dir == -1 && x == left_bound {
            left_bound = (left_bound - 1).max(0);
            x = left_bound;
            x_dir = 0;
            y_dir = 2 * dir_flag as i32 - 1;
        } else if x_dir == 1 && x == right_bound {
            right_bound = (right_bound + 1).min(pic_width as i32 - 1);
            x = right_bound;
            x_dir = 0;
            y_dir = 1 - 2 * dir_flag as i32;
        } else if y_dir == -1 && y == top_bound {
            top_bound = (top_bound - 1).max(0);
            y = top_bound;
            x_dir = 1 - 2 * dir_flag as i32;
            y_dir = 0;
        } else if y_dir == 1 && y == bottom_bound {
            bottom_bound = (bottom_bound + 1).min(pic_height as i32 - 1);
            y = bottom_bound;
            x_dir = 2 * dir_flag as i32 - 1;
            y_dir = 0;
        } else {
            x += x_dir;
            y += y_dir;
        }
        if vacant {
            k += 1;
        }
    }
}

fn decode_raster_scan_map(map: &mut [u32], dir_flag: u32, size_of_upper_left_group: u32, pic_size: u32) {
    for i in 0..pic_size {
        map[i as usize] = if i < size_of_upper_left_group { dir_flag } else { 1 - dir_flag };
    }
}

fn decode_wipe_map(map: &mut [u32], dir_flag: u32, size_of_upper_left_group: u32, pic_width: u32, pic_height: u32) {
    let mut k = 0u32;
    for j in 0..pic_width {
        for i in 0..pic_height {
            let v = if k < size_of_upper_left_group { dir_flag } else { 1 - dir_flag };
            k += 1;
            map[(i * pic_width + j) as usize] = v;
        }
    }
}

/// 지도를 만든다 (원본 `h264bsdDecodeSliceGroupMap`). `map` 은 `pic_width × pic_height` 칸 이상
pub fn decode_slice_group_map(map: &mut [u32], pps: &PicParamSet, slice_group_change_cycle: u32, pic_width: u32, pic_height: u32) {
    let pic_size = pic_width * pic_height;
    if pps.num_slice_groups == 1 {
        map[..pic_size as usize].fill(0);
        return;
    }
    let (mut units_in_slice_group0, mut size_of_upper_left_group) = (0u32, 0u32);
    if pps.slice_group_map_type > 2 && pps.slice_group_map_type < 6 {
        units_in_slice_group0 = slice_group_change_cycle.wrapping_mul(pps.slice_group_change_rate).min(pic_size);
        if pps.slice_group_map_type == 4 || pps.slice_group_map_type == 5 {
            size_of_upper_left_group = if pps.slice_group_change_direction_flag != 0 { pic_size - units_in_slice_group0 } else { units_in_slice_group0 };
        }
    }
    match pps.slice_group_map_type {
        0 => decode_interleaved_map(map, pps.num_slice_groups, &pps.run_length, pic_size),
        1 => decode_dispersed_map(map, pps.num_slice_groups, pic_width, pic_height),
        2 => decode_foreground_left_over_map(map, pps.num_slice_groups, &pps.top_left, &pps.bottom_right, pic_width, pic_height),
        3 => decode_box_out_map(map, pps.slice_group_change_direction_flag, units_in_slice_group0, pic_width, pic_height),
        4 => decode_raster_scan_map(map, pps.slice_group_change_direction_flag, size_of_upper_left_group, pic_size),
        5 => decode_wipe_map(map, pps.slice_group_change_direction_flag, size_of_upper_left_group, pic_width, pic_height),
        _ => {
            for i in 0..pic_size as usize {
                map[i] = u32::from(pps.slice_group_id[i]);
            }
        }
    }
}

/// 같은 슬라이스 그룹의 다음 매크로블록 번호, 없으면 0 (원본 `h264bsdNextMbAddress`)
pub fn next_mb_address(slice_group_map: &[u32], pic_size_in_mbs: u32, curr_mb_addr: u32) -> u32 {
    let slice_group = slice_group_map[curr_mb_addr as usize];
    let mut i = curr_mb_addr + 1;
    while i < pic_size_in_mbs && slice_group_map[i as usize] != slice_group {
        i += 1;
    }
    if i == pic_size_in_mbs { 0 } else { i }
}