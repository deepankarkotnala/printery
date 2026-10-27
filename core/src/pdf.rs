//! A minimal PDF writer: one full-page JPEG per page, tagged sRGB.
//! The PDF's page size is exactly the paper size, so CUPS prints it 1:1.

use std::fmt::Write as _;

pub struct PdfPage {
    pub jpeg: Vec<u8>,
    pub px_w: u32,
    pub px_h: u32,
    pub w_pt: f32,
    pub h_pt: f32,
}

/// `icc` is an sRGB profile; without one the images are DeviceRGB.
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
                "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {color_space} /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
                p.px_w,
                p.px_h,
                p.jpeg.len()
            )
            .as_bytes(),
        );
        out.extend_from_slice(&p.jpeg);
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

/// The system's sRGB profile, embedded so ColorSync maps colours correctly.
pub fn system_srgb_profile() -> Option<Vec<u8>> {
    [
        "/System/Library/ColorSync/Profiles/sRGB Profile.icc",
        "C:/Windows/System32/spool/drivers/color/sRGB Color Space Profile.icm",
        "/usr/share/color/icc/colord/sRGB.icc",
    ]
    .iter()
    .find_map(|p| std::fs::read(p).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xref_offsets_point_at_objects() {
        let page = PdfPage { jpeg: vec![0xFF, 0xD8, 0xFF, 0xD9], px_w: 1, px_h: 1, w_pt: 288.0, h_pt: 432.0 };
        for icc in [None, Some(&b"fakeicc"[..])] {
            let pdf = write_pdf(&[page_clone(&page), page_clone(&page)], icc);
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

    fn page_clone(p: &PdfPage) -> PdfPage {
        PdfPage { jpeg: p.jpeg.clone(), px_w: p.px_w, px_h: p.px_h, w_pt: p.w_pt, h_pt: p.h_pt }
    }
}
