#![forbid(unsafe_code)]

use blindbrowser::css_text::{
    glyph_advance_256, text_width_px, text_width_px_styled, wrap_text_lines_v2,
};
use blindbrowser::svg_raster::rasterize_svg_rgba;

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn count_nonzero_alpha(rgba: &[u8]) -> usize {
    rgba.chunks_exact(4).filter(|p| p[3] > 0).count()
}

#[test]
fn law_fixed_point_monospace_vs_sans_and_combining_zero_advance() {
    let mut rng = 0x9021_0001_u64;
    let narrow_chars = ['i', 'l', '.', '!', '|', '\''];
    let wide_chars = ['W', 'M', '@', '%', 'm', 'Q'];
    let marks = [
        '\u{0300}', '\u{0301}', '\u{0303}', '\u{0308}', '\u{0327}',
        '\u{1AB0}', '\u{1DC0}', '\u{20D0}', '\u{FE20}',
    ];

    for &m in &marks {
        assert_eq!(glyph_advance_256(m, false), 0);
        assert_eq!(glyph_advance_256(m, true), 0);
    }

    for _ in 0..32 {
        let len = 4 + (splitmix64(&mut rng) % 14) as usize;
        let fs = 8 + (splitmix64(&mut rng) % 48) as u32;
        let bold = (splitmix64(&mut rng) & 1) == 1;
        let mut narrow = String::with_capacity(len);
        let mut wide = String::with_capacity(len);
        for _ in 0..len {
            let ni = (splitmix64(&mut rng) as usize) % narrow_chars.len();
            let wi = (splitmix64(&mut rng) as usize) % wide_chars.len();
            narrow.push(narrow_chars[ni]);
            wide.push(wide_chars[wi]);
        }

        let wn_mono = text_width_px_styled(&narrow, fs, bold, true);
        let ww_mono = text_width_px_styled(&wide, fs, bold, true);
        assert_eq!(wn_mono, ww_mono, "monospace must assign equal advance regardless of glyph");

        let wn_sans = text_width_px_styled(&narrow, fs, bold, false);
        let ww_sans = text_width_px_styled(&wide, fs, bold, false);
        assert_ne!(wn_mono, wn_sans, "monospace must not fall back to sans table");
        assert!(wn_sans < ww_sans);

        let mut with_marks = String::new();
        for ch in narrow.chars() {
            with_marks.push(ch);
            let mi = (splitmix64(&mut rng) as usize) % marks.len();
            with_marks.push(marks[mi]);
        }
        assert_eq!(
            text_width_px_styled(&with_marks, fs, bold, false),
            wn_sans,
            "combining marks must contribute zero sans advance"
        );
        assert_eq!(
            text_width_px_styled(&with_marks, fs, bold, true),
            wn_mono,
            "combining marks must contribute zero mono advance"
        );
    }
}

#[test]
fn law_subpixel_additive_monoid_single_round_and_mono_wrap() {
    let mut rng = 0x9021_0002_u64;
    let adv_i = glyph_advance_256('i', false);
    for _ in 0..16 {
        let fs = 10 + (splitmix64(&mut rng) % 15) as u32;
        let repeat = 12 + (splitmix64(&mut rng) % 16) as usize;
        let single_w = text_width_px("i", fs, false);
        let run = "i".repeat(repeat);
        let run_w = text_width_px(&run, fs, false);
        let exact_run_w = (repeat as u32 * adv_i * 10 * fs + 1280) / 2560;
        assert_eq!(run_w, exact_run_w, "run must follow exact Z[1/2560] monoid");
        let per_glyph_sum = single_w.saturating_mul(repeat as u32);
        if (adv_i * fs) % 256 >= 128 {
            assert!(
                run_w <= per_glyph_sum,
                "single-round run={run_w} must not exceed up-rounded sum={per_glyph_sum}"
            );
        } else {
            assert!(
                run_w >= per_glyph_sum,
                "single-round run={run_w} must not fall below down-rounded sum={per_glyph_sum}"
            );
        }
    }

    // At 13px, 'i' is 57/256*13 = 2.894px (rounds to 3px individually),
    // whereas 20 * 2.894 = 57.89px rounds once to 58px (< 60px).
    let run_20 = "i".repeat(20);
    assert!(text_width_px(&run_20, 13, false) < 20 * text_width_px("i", 13, false));

    let wrap_sample = "iii iii iii iii iii";
    let w_mono = wrap_text_lines_v2(wrap_sample, 16, false, 60, false, false, true);
    let w_sans = wrap_text_lines_v2(wrap_sample, 16, false, 60, false, false, false);
    assert_ne!(w_mono, w_sans);
    assert!(w_mono.len() > w_sans.len());
}

#[test]
fn law_svg_stroke_width_clip_path_and_gradients_counterfactual() {
    let mut rng = 0x9021_0003_u64;
    for _ in 0..8 {
        let r = 40 + (splitmix64(&mut rng) % 180) as u8;
        let g = 40 + (splitmix64(&mut rng) % 180) as u8;
        let b = 40 + (splitmix64(&mut rng) % 180) as u8;
        let col = format!("#{r:02x}{g:02x}{b:02x}");

        let rect_thin = format!(
            "<svg width=\"80\" height=\"80\"><rect x=\"18\" y=\"18\" width=\"44\" height=\"44\" \
             fill=\"none\" stroke=\"{col}\" stroke-width=\"1\"/></svg>"
        );
        let rect_thick = format!(
            "<svg width=\"80\" height=\"80\"><rect x=\"18\" y=\"18\" width=\"44\" height=\"44\" \
             fill=\"none\" stroke=\"{col}\" stroke-width=\"9\"/></svg>"
        );
        let (_, _, px_rt1) = rasterize_svg_rgba(&rect_thin, 80, 80).unwrap();
        let (_, _, px_rt9) = rasterize_svg_rgba(&rect_thick, 80, 80).unwrap();
        assert_ne!(px_rt1, px_rt9);
        assert!(count_nonzero_alpha(&px_rt9) > count_nonzero_alpha(&px_rt1));

        let circ_thin = format!(
            "<svg width=\"80\" height=\"80\"><circle cx=\"40\" cy=\"40\" r=\"20\" \
             fill=\"none\" stroke=\"{col}\" stroke-width=\"1\"/></svg>"
        );
        let circ_thick = format!(
            "<svg width=\"80\" height=\"80\"><circle cx=\"40\" cy=\"40\" r=\"20\" \
             fill=\"none\" stroke=\"{col}\" stroke-width=\"8.5\"/></svg>"
        );
        let (_, _, px_ct1) = rasterize_svg_rgba(&circ_thin, 80, 80).unwrap();
        let (_, _, px_ct8) = rasterize_svg_rgba(&circ_thick, 80, 80).unwrap();
        assert_ne!(px_ct1, px_ct8);
        assert!(count_nonzero_alpha(&px_ct8) > count_nonzero_alpha(&px_ct1));

        let ell_thin = format!(
            "<svg width=\"80\" height=\"80\"><ellipse cx=\"40\" cy=\"40\" rx=\"24\" ry=\"14\" \
             fill=\"none\" stroke=\"{col}\" stroke-width=\"1\"/></svg>"
        );
        let ell_thick = format!(
            "<svg width=\"80\" height=\"80\"><ellipse cx=\"40\" cy=\"40\" rx=\"24\" ry=\"14\" \
             fill=\"none\" stroke=\"{col}\" stroke-width=\"8\"/></svg>"
        );
        let (_, _, px_et1) = rasterize_svg_rgba(&ell_thin, 80, 80).unwrap();
        let (_, _, px_et8) = rasterize_svg_rgba(&ell_thick, 80, 80).unwrap();
        assert_ne!(px_et1, px_et8);
        assert!(count_nonzero_alpha(&px_et8) > count_nonzero_alpha(&px_et1));

        let unclipped = format!(
            "<svg width=\"80\" height=\"80\"><circle cx=\"40\" cy=\"40\" r=\"32\" \
             fill=\"{col}\"/></svg>"
        );
        let clipped = format!(
            "<svg width=\"80\" height=\"80\">\
             <defs><clipPath id=\"c0\"><rect x=\"10\" y=\"10\" width=\"30\" height=\"30\"/>\
             </clipPath></defs>\
             <circle cx=\"40\" cy=\"40\" r=\"32\" fill=\"{col}\" clip-path=\"url(#c0)\"/></svg>"
        );
        let (_, _, px_unc) = rasterize_svg_rgba(&unclipped, 80, 80).unwrap();
        let (_, _, px_clp) = rasterize_svg_rgba(&clipped, 80, 80).unwrap();
        assert_ne!(px_unc, px_clp);
        assert!(count_nonzero_alpha(&px_clp) < count_nonzero_alpha(&px_unc));
        // Outside clip rect at (60, 60) must remain transparent.
        assert_eq!(px_clp[(60 * 80 + 60) * 4 + 3], 0);
        // Inside clip rect at (25, 25) must be painted.
        assert!(px_clp[(25 * 80 + 25) * 4 + 3] > 0);

        let solid = "<svg width=\"80\" height=\"80\">\
             <rect x=\"8\" y=\"8\" width=\"64\" height=\"64\" fill=\"#22cc66\"/></svg>";
        let lin_grad = format!(
            "<svg width=\"80\" height=\"80\">\
             <defs><linearGradient id=\"g0\" x1=\"0%\" y1=\"0%\" x2=\"100%\" y2=\"100%\">\
             <stop offset=\"0%\" stop-color=\"#22cc66\"/>\
             <stop offset=\"100%\" stop-color=\"{col}\"/>\
             </linearGradient></defs>\
             <rect x=\"8\" y=\"8\" width=\"64\" height=\"64\" fill=\"url(#g0)\"/></svg>"
        );
        let rad_grad = format!(
            "<svg width=\"80\" height=\"80\">\
             <defs><radialGradient id=\"g0\" cx=\"50%\" cy=\"50%\" r=\"50%\">\
             <stop offset=\"0%\" stop-color=\"#22cc66\"/>\
             <stop offset=\"100%\" stop-color=\"{col}\"/>\
             </radialGradient></defs>\
             <rect x=\"8\" y=\"8\" width=\"64\" height=\"64\" fill=\"url(#g0)\"/></svg>"
        );
        let (_, _, px_sol) = rasterize_svg_rgba(solid, 80, 80).unwrap();
        let (_, _, px_lin) = rasterize_svg_rgba(&lin_grad, 80, 80).unwrap();
        let (_, _, px_rad) = rasterize_svg_rgba(&rad_grad, 80, 80).unwrap();
        assert_ne!(px_sol, px_lin);
        assert_ne!(px_sol, px_rad);
        assert_ne!(px_lin, px_rad);
    }
}
