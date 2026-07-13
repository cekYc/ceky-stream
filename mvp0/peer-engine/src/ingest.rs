//! Video ingest (ARCHITECTURE.md §1 yayinci ingest).
//! NVENC H.264 Annex-B bitstream'ini FEC blok birimlerine boler (bayt-tam). Blok siniri
//! FEC/tasima icin sabit boyut; H.264 yapisi (NAL) korunur cunku yeniden birlestirme bayt-tam.
//! Gercek encode NVENC ile disarida (ffmpeg h264_nvenc) yapilir; burada chunk'lama + olcum.

/// Annex-B stream'i sabit boyutlu bloklara boler (son blok kisa olabilir).
pub fn split_blocks(data: &[u8], block_size: usize) -> Vec<&[u8]> {
    if block_size == 0 {
        return Vec::new();
    }
    data.chunks(block_size).collect()
}

/// Annex-B start-code'larini (00 00 01; 4-baytlik 00 00 00 01 de bunu icerir) sayar.
/// Bir stream'deki NAL birimi sayisi = ingest'in H.264 yapisini gordugunun kaniti.
pub fn count_nals(data: &[u8]) -> usize {
    let mut n = 0usize;
    let mut i = 0usize;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            n += 1;
            i += 3;
        } else {
            i += 1;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_join_is_byte_exact() {
        let data: Vec<u8> = (0..1000u32).map(|x| x as u8).collect();
        let blocks = split_blocks(&data, 128);
        assert_eq!(blocks.len(), (1000 + 127) / 128);
        let joined: Vec<u8> = blocks.concat();
        assert_eq!(joined, data); // bayt-tam yeniden birlestirme
    }

    #[test]
    fn last_block_may_be_short() {
        let data = vec![0u8; 130];
        let blocks = split_blocks(&data, 128);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[1].len(), 2);
    }

    #[test]
    fn counts_annexb_nals() {
        // 3 NAL: 4-bayt, 3-bayt, 4-bayt start-code
        let mut d = vec![0, 0, 0, 1, 0x67, 0xAA];
        d.extend_from_slice(&[0, 0, 1, 0x68, 0xBB]);
        d.extend_from_slice(&[0, 0, 0, 1, 0x65, 0xCC, 0xDD]);
        assert_eq!(count_nals(&d), 3);
    }
}
