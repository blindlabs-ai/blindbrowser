//! Zero-dependency pure-Rust RFC 1951/1950/1952 inflate for W3C `DecompressionStream`.
//!
//! Enforces strict input and output size caps to reject decompression bombs,
//! verifies gzip CRC-32/ISIZE (including concatenated members) and zlib Adler-32,
//! and rejects trailing garbage, truncated streams, and reserved block types.

pub(crate) const MAX_COMPRESS_IN_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const MAX_DECOMPRESS_BYTES: usize = 16 * 1024 * 1024;

const MAX_BITS: usize = 15;
const MAX_DEFLATE_BLOCKS: usize = 65_536;
const CL_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];
const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

/// Validates a W3C `CompressionFormat` string for `DecompressionStream`.
pub(crate) fn parse_decompress_format(raw: &str) -> Option<&'static str> {
    match raw {
        "gzip" => Some("gzip"),
        "deflate" => Some("deflate"),
        "deflate-raw" => Some("deflate-raw"),
        _ => None,
    }
}

/// Decompresses a buffered stream in `"gzip"`, `"deflate"`, or `"deflate-raw"` format.
pub(crate) fn decompress_stream_bytes(format: &str, data: &[u8]) -> Result<Vec<u8>, &'static str> {
    if data.len() > MAX_COMPRESS_IN_BYTES {
        return Err("decompression input exceeds size limit");
    }
    match format {
        "gzip" => decode_gzip_capped(data, MAX_DECOMPRESS_BYTES),
        "deflate" => decode_zlib_capped(data, MAX_DECOMPRESS_BYTES),
        "deflate-raw" => decode_deflate_raw_capped(data, MAX_DECOMPRESS_BYTES),
        _ => Err("unsupported decompression format"),
    }
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u32,
    cnt: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0, buf: 0, cnt: 0 }
    }

    fn read_bits(&mut self, n: u8) -> Result<u32, &'static str> {
        if n == 0 {
            return Ok(0);
        }
        if n > 16 {
            return Err("deflate: bit width overflow");
        }
        while self.cnt < n {
            let b = *self.data.get(self.pos).ok_or("deflate: unexpected eof")?;
            self.pos = self.pos.saturating_add(1);
            self.buf |= u32::from(b) << self.cnt;
            self.cnt = self.cnt.saturating_add(8);
        }
        let mask = (1u32 << n).saturating_sub(1);
        let val = self.buf & mask;
        self.buf >>= n;
        self.cnt = self.cnt.saturating_sub(n);
        Ok(val)
    }

    fn align_to_byte(&mut self) -> Result<(), &'static str> {
        let drop_bits = self.cnt & 7;
        self.buf >>= drop_bits;
        self.cnt = self.cnt.saturating_sub(drop_bits);
        let full_bytes = usize::from(self.cnt / 8);
        self.pos = self.pos.checked_sub(full_bytes).ok_or("deflate: byte align underflow")?;
        self.buf = 0;
        self.cnt = 0;
        Ok(())
    }

    fn read_aligned_u16(&mut self) -> Result<u16, &'static str> {
        let lo = *self.data.get(self.pos).ok_or("deflate: truncated u16")?;
        let hi = *self
            .data
            .get(self.pos.saturating_add(1))
            .ok_or("deflate: truncated u16")?;
        self.pos = self.pos.saturating_add(2);
        Ok(u16::from_le_bytes([lo, hi]))
    }

    fn copy_aligned_bytes(
        &mut self,
        len: usize,
        out: &mut Vec<u8>,
        max_out_bytes: usize,
    ) -> Result<(), &'static str> {
        let end = self.pos.checked_add(len).ok_or("deflate: stored block overflow")?;
        let next_len = out.len().checked_add(len).ok_or("deflate: output size overflow")?;
        if next_len > max_out_bytes {
            return Err("deflate: output exceeds size limit");
        }
        let slice = self.data.get(self.pos..end).ok_or("deflate: stored block truncated")?;
        out.extend_from_slice(slice);
        self.pos = end;
        Ok(())
    }
}

struct HuffTable {
    counts: [u16; MAX_BITS + 1],
    first_code: [u32; MAX_BITS + 1],
    first_sym: [u16; MAX_BITS + 1],
    symbols: Vec<u16>,
}

impl HuffTable {
    fn from_lengths(lens: &[u8]) -> Result<Self, &'static str> {
        let mut counts = [0u16; MAX_BITS + 1];
        let mut total = 0usize;
        for &l in lens {
            let lu = usize::from(l);
            if lu > MAX_BITS {
                return Err("deflate: huffman code length > 15");
            }
            if lu > 0 {
                let slot = counts.get_mut(lu).ok_or("deflate: huffman count bounds")?;
                *slot = slot.checked_add(1).ok_or("deflate: huffman count overflow")?;
                total = total.saturating_add(1);
            }
        }
        if total == 0 {
            return Err("deflate: empty huffman table");
        }
        let mut first_code = [0u32; MAX_BITS + 1];
        let mut first_sym = [0u16; MAX_BITS + 1];
        let mut offsets = [0usize; MAX_BITS + 1];
        let mut code = 0u32;
        let mut sym_off = 0usize;
        for bits in 1..=MAX_BITS {
            code <<= 1;
            let c = u32::from(counts.get(bits).copied().unwrap_or(0));
            if code.saturating_add(c) > (1u32 << bits) {
                return Err("deflate: oversubscribed huffman tree");
            }
            if let Some(fc) = first_code.get_mut(bits) {
                *fc = code;
            }
            if let Some(fs) = first_sym.get_mut(bits) {
                *fs = u16::try_from(sym_off).map_err(|_| "deflate: symbol offset overflow")?;
            }
            if let Some(of) = offsets.get_mut(bits) {
                *of = sym_off;
            }
            code = code.saturating_add(c);
            sym_off = sym_off.saturating_add(c as usize);
        }
        let mut symbols = vec![0u16; total];
        for (sym, &l) in lens.iter().enumerate() {
            let lu = usize::from(l);
            if lu > 0 {
                let dst_idx = offsets.get_mut(lu).ok_or("deflate: offset bounds")?;
                let slot = symbols.get_mut(*dst_idx).ok_or("deflate: symbol bounds")?;
                *slot = u16::try_from(sym).map_err(|_| "deflate: symbol id overflow")?;
                *dst_idx = dst_idx.saturating_add(1);
            }
        }
        Ok(Self { counts, first_code, first_sym, symbols })
    }

    fn decode(&self, br: &mut BitReader<'_>) -> Result<u16, &'static str> {
        let mut code = 0u32;
        for bits in 1..=MAX_BITS {
            code = (code << 1) | br.read_bits(1)?;
            let fc = self.first_code.get(bits).copied().unwrap_or(0);
            let cnt = u32::from(self.counts.get(bits).copied().unwrap_or(0));
            if code >= fc {
                let delta = code.saturating_sub(fc);
                if delta < cnt {
                    let base = usize::from(self.first_sym.get(bits).copied().unwrap_or(0));
                    return self
                        .symbols
                        .get(base.saturating_add(delta as usize))
                        .copied()
                        .ok_or("deflate: huffman symbol out of range");
                }
            }
        }
        Err("deflate: invalid huffman code")
    }
}

fn fixed_tables() -> Result<(HuffTable, Option<HuffTable>), &'static str> {
    let mut lit = [0u8; 288];
    for (i, slot) in lit.iter_mut().enumerate() {
        *slot = if i <= 143 {
            8
        } else if i <= 255 {
            9
        } else if i <= 279 {
            7
        } else {
            8
        };
    }
    let dist = [5u8; 32];
    Ok((HuffTable::from_lengths(&lit)?, Some(HuffTable::from_lengths(&dist)?)))
}

fn dynamic_tables(br: &mut BitReader<'_>) -> Result<(HuffTable, Option<HuffTable>), &'static str> {
    let hlit = (br.read_bits(5)? as usize).saturating_add(257);
    let hdist = (br.read_bits(5)? as usize).saturating_add(1);
    let hclen = (br.read_bits(4)? as usize).saturating_add(4);
    if hlit > 286 || hdist > 30 || hclen > 19 {
        return Err("deflate: invalid dynamic header counts");
    }
    let mut cl_lens = [0u8; 19];
    for idx in 0..hclen {
        let target = CL_ORDER.get(idx).copied().unwrap_or(0);
        let v = br.read_bits(3)? as u8;
        if let Some(slot) = cl_lens.get_mut(target) {
            *slot = v;
        }
    }
    let cl_table = HuffTable::from_lengths(&cl_lens)?;
    let total = hlit.saturating_add(hdist);
    let mut all_lens = Vec::with_capacity(total);
    while all_lens.len() < total {
        let sym = cl_table.decode(br)?;
        if sym <= 15 {
            all_lens.push(sym as u8);
        } else if sym == 16 {
            let prev = *all_lens.last().ok_or("deflate: repeat 16 with no previous length")?;
            let rep = (br.read_bits(2)? as usize).saturating_add(3);
            let next = all_lens.len().saturating_add(rep);
            if next > total {
                return Err("deflate: code length overflow");
            }
            all_lens.resize(next, prev);
        } else if sym == 17 {
            let rep = (br.read_bits(3)? as usize).saturating_add(3);
            let next = all_lens.len().saturating_add(rep);
            if next > total {
                return Err("deflate: code length overflow");
            }
            all_lens.resize(next, 0);
        } else if sym == 18 {
            let rep = (br.read_bits(7)? as usize).saturating_add(11);
            let next = all_lens.len().saturating_add(rep);
            if next > total {
                return Err("deflate: code length overflow");
            }
            all_lens.resize(next, 0);
        } else {
            return Err("deflate: invalid code-length symbol");
        }
    }
    let lit_slice = all_lens.get(..hlit).ok_or("deflate: lit slice")?;
    let dist_slice = all_lens.get(hlit..total).ok_or("deflate: dist slice")?;
    let lit_tbl = HuffTable::from_lengths(lit_slice)?;
    let dist_tbl = if dist_slice.iter().all(|&l| l == 0) {
        None
    } else {
        Some(HuffTable::from_lengths(dist_slice)?)
    };
    Ok((lit_tbl, dist_tbl))
}

fn decode_huffman_block(
    br: &mut BitReader<'_>,
    lit_tbl: &HuffTable,
    dist_tbl: Option<&HuffTable>,
    out: &mut Vec<u8>,
    max_out_bytes: usize,
) -> Result<(), &'static str> {
    loop {
        let sym = lit_tbl.decode(br)?;
        if sym < 256 {
            if out.len() >= max_out_bytes {
                return Err("deflate: output exceeds size limit");
            }
            out.push(sym as u8);
        } else if sym == 256 {
            return Ok(());
        } else {
            let dt = dist_tbl.ok_or("deflate: back-reference without distance table")?;
            let lidx = usize::from(sym.saturating_sub(257));
            let base = *LEN_BASE.get(lidx).ok_or("deflate: invalid length symbol")?;
            let extra = *LEN_EXTRA.get(lidx).ok_or("deflate: invalid length extra")?;
            let length = usize::from(base).saturating_add(br.read_bits(extra)? as usize);

            let dsym = usize::from(dt.decode(br)?);
            let dbase = *DIST_BASE.get(dsym).ok_or("deflate: invalid distance symbol")?;
            let dextra = *DIST_EXTRA.get(dsym).ok_or("deflate: invalid distance extra")?;
            let dist = usize::from(dbase).saturating_add(br.read_bits(dextra)? as usize);

            if dist == 0 || dist > out.len() {
                return Err("deflate: invalid back-reference distance");
            }
            let next_len = out.len().checked_add(length).ok_or("deflate: output size overflow")?;
            if next_len > max_out_bytes {
                return Err("deflate: output exceeds size limit");
            }
            for _ in 0..length {
                let src_idx = out.len().saturating_sub(dist);
                let b = *out.get(src_idx).ok_or("deflate: back-reference out of range")?;
                out.push(b);
            }
        }
    }
}

fn decode_deflate_stream(
    br: &mut BitReader<'_>,
    out: &mut Vec<u8>,
    max_out_bytes: usize,
) -> Result<(), &'static str> {
    let mut done = false;
    for _ in 0..MAX_DEFLATE_BLOCKS {
        let bfinal = br.read_bits(1)? != 0;
        let btype = br.read_bits(2)?;
        match btype {
            0 => {
                br.align_to_byte()?;
                let len = br.read_aligned_u16()?;
                let nlen = br.read_aligned_u16()?;
                if (len ^ nlen) != 0xFFFF {
                    return Err("deflate: stored block nlen mismatch");
                }
                br.copy_aligned_bytes(usize::from(len), out, max_out_bytes)?;
            }
            1 => {
                let (lit, dist) = fixed_tables()?;
                decode_huffman_block(br, &lit, dist.as_ref(), out, max_out_bytes)?;
            }
            2 => {
                let (lit, dist) = dynamic_tables(br)?;
                decode_huffman_block(br, &lit, dist.as_ref(), out, max_out_bytes)?;
            }
            _ => return Err("deflate: reserved block type rejected"),
        }
        if bfinal {
            done = true;
            break;
        }
    }
    if !done {
        return Err("deflate: block limit exceeded");
    }
    br.align_to_byte()
}

fn adler32(data: &[u8]) -> u32 {
    const MOD_ADLER: u32 = 65_521;
    let (mut s1, mut s2) = (1u32, 0u32);
    for &b in data {
        s1 = (s1.wrapping_add(u32::from(b))) % MOD_ADLER;
        s2 = (s2.wrapping_add(s1)) % MOD_ADLER;
    }
    (s2 << 16) | s1
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = 0u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xEDB8_8320u32 & mask);
        }
    }
    !crc
}

/// Decompresses a raw RFC 1951 DEFLATE stream up to `max_out_bytes`.
pub(crate) fn decode_deflate_raw_capped(
    payload: &[u8],
    max_out_bytes: usize,
) -> Result<Vec<u8>, &'static str> {
    let mut br = BitReader::new(payload);
    let mut out = Vec::new();
    decode_deflate_stream(&mut br, &mut out, max_out_bytes)?;
    if br.pos != payload.len() {
        return Err("deflate: trailing bytes after final block");
    }
    Ok(out)
}

/// Decompresses an RFC 1950 zlib stream up to `max_out_bytes` with Adler-32 verification.
pub(crate) fn decode_zlib_capped(zlib: &[u8], max_out_bytes: usize) -> Result<Vec<u8>, &'static str> {
    if zlib.len() < 6 {
        return Err("zlib: stream too short");
    }
    let cmf = *zlib.first().ok_or("zlib: missing cmf")?;
    let flg = *zlib.get(1).ok_or("zlib: missing flg")?;
    let header = (u16::from(cmf) << 8) | u16::from(flg);
    if (cmf & 0x0F) != 8 || (cmf >> 4) > 7 || (flg & 0x20) != 0 || (header % 31) != 0 {
        return Err("zlib: invalid header");
    }
    let adler_off = zlib.len().checked_sub(4).ok_or("zlib: missing adler32")?;
    let adler_arr: [u8; 4] = zlib
        .get(adler_off..zlib.len())
        .ok_or("zlib: truncated adler32")?
        .try_into()
        .map_err(|_| "zlib: invalid adler32")?;
    let expected_adler = u32::from_be_bytes(adler_arr);

    let payload = zlib.get(2..adler_off).ok_or("zlib: truncated payload")?;
    let mut br = BitReader::new(payload);
    let mut out = Vec::new();
    decode_deflate_stream(&mut br, &mut out, max_out_bytes)?;
    if br.pos != payload.len() {
        return Err("zlib: trailing bytes in deflate payload");
    }
    if adler32(&out) != expected_adler {
        return Err("zlib: adler32 checksum mismatch");
    }
    Ok(out)
}

fn skip_cstr(data: &[u8], mut pos: usize, limit: usize) -> Result<usize, &'static str> {
    while pos < limit {
        if data.get(pos).copied() == Some(0) {
            return Ok(pos.saturating_add(1));
        }
        pos = pos.saturating_add(1);
    }
    Err("gzip: unterminated header string")
}

/// Decompresses an RFC 1952 gzip stream (including concatenated members) up to `max_out_bytes`.
pub(crate) fn decode_gzip_capped(gz: &[u8], max_out_bytes: usize) -> Result<Vec<u8>, &'static str> {
    if gz.is_empty() {
        return Err("gzip: empty stream");
    }
    let mut out = Vec::new();
    let mut offset = 0usize;
    while offset < gz.len() {
        let rem = gz.len().saturating_sub(offset);
        if rem < 18 {
            return Err("gzip: stream too short");
        }
        let m0 = gz.get(offset).copied();
        let m1 = gz.get(offset.saturating_add(1)).copied();
        let cm = gz.get(offset.saturating_add(2)).copied();
        if m0 != Some(0x1F) || m1 != Some(0x8B) || cm != Some(8) {
            return Err("gzip: invalid header magic or method");
        }
        let flg = gz.get(offset.saturating_add(3)).copied().unwrap_or(0);
        if (flg & 0xE0) != 0 {
            return Err("gzip: reserved header flags set");
        }
        let limit = gz.len().saturating_sub(8);
        let mut pos = offset.saturating_add(10);
        if (flg & 0x04) != 0 {
            let lo = *gz.get(pos).ok_or("gzip: truncated fextra")?;
            let hi = *gz.get(pos.saturating_add(1)).ok_or("gzip: truncated fextra")?;
            let xlen = usize::from(u16::from_le_bytes([lo, hi]));
            pos = pos
                .checked_add(2)
                .and_then(|v| v.checked_add(xlen))
                .ok_or("gzip: fextra overflow")?;
        }
        if (flg & 0x08) != 0 {
            pos = skip_cstr(gz, pos, limit)?;
        }
        if (flg & 0x10) != 0 {
            pos = skip_cstr(gz, pos, limit)?;
        }
        if (flg & 0x02) != 0 {
            pos = pos.checked_add(2).ok_or("gzip: fhcrc overflow")?;
        }
        if pos >= limit {
            return Err("gzip: truncated payload");
        }
        let payload = gz.get(pos..).ok_or("gzip: payload bounds")?;
        let member_start = out.len();
        let mut br = BitReader::new(payload);
        decode_deflate_stream(&mut br, &mut out, max_out_bytes)?;
        let trailer_off = pos.checked_add(br.pos).ok_or("gzip: trailer overflow")?;
        let end_off = trailer_off.checked_add(8).ok_or("gzip: trailer overflow")?;
        if end_off > gz.len() {
            return Err("gzip: truncated trailer");
        }
        let crc_arr: [u8; 4] = gz
            .get(trailer_off..trailer_off.saturating_add(4))
            .ok_or("gzip: missing crc32")?
            .try_into()
            .map_err(|_| "gzip: crc32 len")?;
        let isize_arr: [u8; 4] = gz
            .get(trailer_off.saturating_add(4)..end_off)
            .ok_or("gzip: missing isize")?
            .try_into()
            .map_err(|_| "gzip: isize len")?;
        let member_slice = out.get(member_start..).ok_or("gzip: member slice")?;
        if crc32_ieee(member_slice) != u32::from_le_bytes(crc_arr) {
            return Err("gzip: crc32 mismatch");
        }
        if (member_slice.len() as u32) != u32::from_le_bytes(isize_arr) {
            return Err("gzip: isize mismatch");
        }
        offset = end_off;
    }
    Ok(out)
}
