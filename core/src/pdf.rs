//! A minimal PDF writer: one full-page picture per page, with its colour profile.
//! The PDF's page size is exactly the paper size, so CUPS prints it 1:1.

use crate::color::by_rows;
use flate2::{Compress, Compression, FlushCompress};
use image::RgbImage;
use std::fmt::Write as _;

/// A page's picture, compressed.
pub enum Pixels {
    Jpeg(Vec<u8>),
    /// Every pixel exactly as it was, packed like in a PNG file.
    Exact(Vec<u8>),
}

impl Pixels {
    /// Packs a picture without losing anything, on all processor cores.
    pub fn exact(img: &RgbImage) -> Self {
        const ROWS: usize = 128;
        const BASE: u64 = 65521;
        let line = img.width() as usize * 3;
        let raw = img.as_raw();
        let mut parts: Vec<Option<(Vec<u8>, u32, usize)>> = Vec::new();
        parts.resize_with((img.height() as usize).div_ceil(ROWS), || None);
        let last = parts.len() - 1;
        by_rows(&mut parts, 1, 1, |i, part| {
            // Neighbouring pixels are alike, so the difference to the one above packs better.
            let rows = i * ROWS..((i + 1) * ROWS).min(img.height() as usize);
            let mut data = Vec::with_capacity(rows.len() * (line + 1));
            for y in rows {
                data.push(2);
                let row = &raw[y * line..(y + 1) * line];
                match y {
                    0 => data.extend_from_slice(row),
                    _ => data.extend(row.iter().zip(&raw[(y - 1) * line..]).map(|(v, above)| v.wrapping_sub(*above))),
                }
            }
            let mut packed = Vec::with_capacity(data.len() + data.len() / 8 + 1024);
            let flush = if i == last { FlushCompress::Finish } else { FlushCompress::Sync };
            Compress::new(Compression::new(3), false).compress_vec(&data, &mut packed, flush).expect("there's room for the result");
            // Checksum (Adler-32) of this part alone.
            let (mut a, mut b) = (1u64, 0u64);
            for chunk in data.chunks(5000) {
                chunk.iter().for_each(|v| { a += *v as u64; b += a; });
                (a, b) = (a % BASE, b % BASE);
            }
            part[0] = Some((packed, (b << 16 | a) as u32, data.len()));
        });
        let mut out = vec![0x78, 0x01];
        let (mut a, mut b) = (1u64, 0u64);
        for (packed, sum, len) in parts.into_iter().flatten() {
            out.extend(packed);
            let (a2, b2) = ((sum & 0xffff) as u64, (sum >> 16) as u64);
            b = (b + b2 + (len as u64 % BASE) * (a + BASE - 1)) % BASE;
            a = (a + a2 + BASE - 1) % BASE;
        }
        out.extend(((b << 16 | a) as u32).to_be_bytes());
        Pixels::Exact(out)
    }

    fn data(&self) -> &[u8] {
        match self {
            Pixels::Jpeg(d) | Pixels::Exact(d) => d,
        }
    }

    fn filter(&self, width: u32) -> String {
        match self {
            Pixels::Jpeg(_) => "/Filter /DCTDecode".into(),
            Pixels::Exact(_) => format!("/Filter /FlateDecode /DecodeParms << /Predictor 15 /Colors 3 /BitsPerComponent 8 /Columns {width} >>"),
        }
    }
}

pub struct PdfPage {
    pub pixels: Pixels,
    pub px_w: u32,
    pub px_h: u32,
    pub w_pt: f32,
    pub h_pt: f32,
}

/// `icc` says what the colour numbers mean; without it the images are DeviceRGB.
pub fn write_pdf(pages: &[PdfPage], icc: Option<&[u8]>) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut offsets: Vec<usize> = Vec::new(); // index = object number - 1
    out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    // Object numbering: 1 catalog, 2 pages, 3 ICC (optional), then 3 objects per page.
    let icc_obj = icc.map(|_| 3);
    let first_page_obj = if icc.is_some() { 4 } else { 3 };
    let page_obj = |i: usize| first_page_obj + i * 3;

    fn begin(out: &mut Vec<u8>, offsets: &mut Vec<usize>, n: usize) {
        debug_assert_eq!(offsets.len() + 1, n);
        offsets.push(out.len());
        out.extend_from_slice(format!("{n} 0 obj\n").as_bytes());
    }

    begin(&mut out, &mut offsets, 1);
    out.extend_from_slice(b"<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

    begin(&mut out, &mut offsets, 2);
    let mut kids = String::new();
    for i in 0..pages.len() {
        let _ = write!(kids, "{} 0 R ", page_obj(i));
    }
    out.extend_from_slice(format!("<< /Type /Pages /Kids [{}] /Count {} >>\nendobj\n", kids.trim_end(), pages.len()).as_bytes());

    if let (Some(n), Some(icc)) = (icc_obj, icc) {
        begin(&mut out, &mut offsets, n);
        out.extend_from_slice(format!("<< /N 3 /Alternate /DeviceRGB /Length {} >>\nstream\n", icc.len()).as_bytes());
        out.extend_from_slice(icc);
        out.extend_from_slice(b"\nendstream\nendobj\n");
    }
    let color_space = match icc_obj {
        Some(n) => format!("[/ICCBased {n} 0 R]"),
        None => "/DeviceRGB".to_string(),
    };

    for (i, p) in pages.iter().enumerate() {
        let (pg, content, img) = (page_obj(i), page_obj(i) + 1, page_obj(i) + 2);
        let (w, h) = (fmt_num(p.w_pt), fmt_num(p.h_pt));

        begin(&mut out, &mut offsets, pg);
        out.extend_from_slice(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Resources << /XObject << /Im0 {img} 0 R >> >> /Contents {content} 0 R >>\nendobj\n"
            )
            .as_bytes(),
        );

        let ops = format!("q {w} 0 0 {h} 0 0 cm /Im0 Do Q");
        begin(&mut out, &mut offsets, content);
        out.extend_from_slice(format!("<< /Length {} >>\nstream\n{ops}\nendstream\nendobj\n", ops.len()).as_bytes());

        begin(&mut out, &mut offsets, img);
        out.extend_from_slice(
            format!(
                "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {color_space} /BitsPerComponent 8 {} /Length {} >>\nstream\n",
                p.px_w,
                p.px_h,
                p.pixels.filter(p.px_w),
                p.pixels.data().len()
            )
            .as_bytes(),
        );
        out.extend_from_slice(p.pixels.data());
        out.extend_from_slice(b"\nendstream\nendobj\n");
    }

    let xref = out.len();
    let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1);
    for o in &offsets {
        let _ = writeln!(table, "{o:010} 00000 n ");
    }
    let _ = write!(table, "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1);
    out.extend_from_slice(table.as_bytes());
    out
}

fn fmt_num(v: f32) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xref_offsets_point_at_objects() {
        let page = || PdfPage { pixels: Pixels::Jpeg(vec![0xFF, 0xD8, 0xFF, 0xD9]), px_w: 1, px_h: 1, w_pt: 288.0, h_pt: 432.0 };
        for icc in [None, Some(&b"fakeicc"[..])] {
            let pdf = write_pdf(&[page(), page()], icc);
            let find = |needle: &[u8]| pdf.windows(needle.len()).rposition(|w| w == needle).unwrap();
            let tail = &pdf[find(b"startxref
") + 10..];
            let xref_at: usize = std::str::from_utf8(tail).unwrap().lines().next().unwrap().parse().unwrap();
            let table = std::str::from_utf8(&pdf[xref_at..]).unwrap();
            assert!(table.starts_with("xref"));
            let entries: Vec<usize> = table.lines().skip(3).take_while(|l| l.ends_with(" n ")).map(|l| l[..10].parse().unwrap()).collect();
            assert_eq!(entries.len(), if icc.is_some() { 9 } else { 8 });
            for (i, off) in entries.iter().enumerate() {
                assert!(pdf[*off..].starts_with(format!("{} 0 obj", i + 1).as_bytes()), "object {}", i + 1);
            }
            assert!(find(b"/MediaBox [0 0 288 432]") > 0);
        }
    }

    #[test]
    fn exact_pixels_come_back_exactly() {
        // More rows than fit in one part, with every kind of value.
        let img = RgbImage::from_fn(37, 300, |x, y| image::Rgb([(x * y % 256) as u8, (y * 7 % 256) as u8, if x == y { 255 } else { 0 }]));
        let Pixels::Exact(packed) = Pixels::exact(&img) else { unreachable!() };
        let mut data = Vec::new();
        // Also checks the checksum.
        std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(&packed[..]), &mut data).unwrap();
        let mut above = vec![0u8; 37 * 3];
        for (y, row) in data.chunks(37 * 3 + 1).enumerate() {
            assert_eq!(row[0], 2);
            let line: Vec<u8> = row[1..].iter().zip(&above).map(|(v, a)| v.wrapping_add(*a)).collect();
            assert_eq!(line, img.as_raw()[y * 37 * 3..(y + 1) * 37 * 3]);
            above = line;
        }
        assert_eq!(data.len(), 300 * (37 * 3 + 1));
    }
}
