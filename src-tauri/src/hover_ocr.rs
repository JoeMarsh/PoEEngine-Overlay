//! Manual tooltip OCR. One screen capture per player-triggered check.
//!
//! Captures the on-screen PoE2 tooltip region near the cursor in Windowed Fullscreen using
//! standard OS screen capture + built-in Windows WinRT `Windows.Media.Ocr.OcrEngine`,
//! masks out our own overlay window, locates the dark PoE2 tooltip panel + colored rarity header,
//! repairs minor OCR glitches, normalizes PoE2 ALL-CAPS tooltip headers/base names, and
//! reconstructs PoE2 clipboard-like text for `poe2_paste::parse_clipboard_item`.
//!
//! Zero memory reading, zero DirectX/Vulkan hooks, zero synthetic keypresses.

use poe2_paste::TemplateTable;

use crate::win_overlay::WorkRect;

/// Bounding rectangle inside a captured BGRA32 screen patch.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct TooltipBox {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub inferred_rarity: &'static str,
}

#[inline]
fn pixel_luma(bgra: &[u8], idx: usize) -> u32 {
    let b = bgra[idx] as u32;
    let g = bgra[idx + 1] as u32;
    let r = bgra[idx + 2] as u32;
    (r * 3 + g * 6 + b) / 10
}

#[inline]
fn is_tooltip_header_pixel(bgra: &[u8], idx: usize) -> bool {
    let b = bgra[idx] as i32;
    let g = bgra[idx + 1] as i32;
    let r = bgra[idx + 2] as i32;
    let luma = (r * 3 + g * 6 + b) / 10;
    if luma < 56 {
        return true;
    }
    // Rare dark-gold / warm brown header & gold title text
    if r >= b + 12 && r <= 235 && g <= 215 && luma < 175 {
        return true;
    }
    // Magic cool-blue header & blue title text
    if b >= r + 10 && b <= 235 && luma < 175 {
        return true;
    }
    // Unique warm rust/orange header
    if r >= b + 20 && g <= 145 && luma < 165 {
        return true;
    }
    // Normal grey header
    if (r - g).abs() <= 14 && (g - b).abs() <= 14 && luma < 140 {
        return true;
    }
    false
}

/// Mask out a screen-relative rectangle (e.g. our own visible overlay window) in a captured
/// BGRA32 buffer so Hover OCR can never mistake our own dark UI panel for a PoE2 tooltip.
pub fn mask_rect_in_bgra(
    bgra: &mut [u8],
    cap_x: i32,
    cap_y: i32,
    cap_w: u32,
    cap_h: u32,
    exclude: WorkRect,
) {
    let pad = 4;
    let x0 = (exclude.left - pad - cap_x).clamp(0, cap_w as i32) as u32;
    let y0 = (exclude.top - pad - cap_y).clamp(0, cap_h as i32) as u32;
    let x1 = (exclude.right + pad - cap_x).clamp(0, cap_w as i32) as u32;
    let y1 = (exclude.bottom + pad - cap_y).clamp(0, cap_h as i32) as u32;
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    for y in y0..y1 {
        let row_base = (y * cap_w) as usize;
        for x in x0..x1 {
            let idx = (row_base + x as usize) * 4;
            if idx + 3 < bgra.len() {
                bgra[idx] = 245;
                bgra[idx + 1] = 245;
                bgra[idx + 2] = 245;
                bgra[idx + 3] = 255;
            }
        }
    }
}

#[derive(Clone, Debug)]
struct PanelCluster {
    y0: u32,
    y1: u32,
    last_row: u32,
    min_x: u32,
    max_x: u32,
    sum_l: u64,
    sum_r: u64,
    row_count: u32,
}

impl PanelCluster {
    fn avg_l(&self) -> u32 {
        (self.sum_l / self.row_count.max(1) as u64) as u32
    }
    fn avg_r(&self) -> u32 {
        (self.sum_r / self.row_count.max(1) as u64) as u32
    }
    fn height(&self) -> u32 {
        self.y1.saturating_sub(self.y0) + 1
    }
}

/// Detect the dark PoE2 item tooltip panel inside a BGRA32 capture patch, tolerate text/separator
/// gaps, prefer the tooltip nearest `cursor_rel` (handles Shift-Compare dual tooltips), expand
/// upward over the colored rarity header bar (`Rare`/`Magic`/`Unique`/`Normal`), and infer rarity.
pub fn detect_poe2_tooltip_box_guided(
    bgra: &[u8],
    width: u32,
    height: u32,
    cursor_rel: Option<(u32, u32)>,
) -> Option<TooltipBox> {
    if width < 140 || height < 100 || bgra.len() < (width * height * 4) as usize {
        return None;
    }

    let min_box_w = (width / 6).clamp(150, 320);
    let max_box_w = (width * 85) / 100;
    let min_box_h = (height / 11).clamp(60, 140);
    // PoE2 tooltip body background is near-pure black (luma <= 14), with unbroken black padding
    // rows between every line of text. Tight horizontal gap bridging avoids bleeding into dark
    // dungeon/inventory panels, while vertical gap bridging crosses text rows and dividers cleanly.
    let h_gap_bridge = (width / 110).clamp(8, 22);
    let v_gap_bridge = (height / 16).clamp(32, 110);
    let align_tol = (width / 22).clamp(28, 85);

    let mut active: Vec<PanelCluster> = Vec::new();
    let mut finished: Vec<PanelCluster> = Vec::new();

    for y in 0..height {
        let row_base = (y * width) as usize;
        // Find all qualifying near-black spans on row `y` (luma <= 14)
        let mut spans: Vec<(u32, u32)> = Vec::new();
        let mut in_span = false;
        let mut s_start = 0u32;
        let mut s_last_dark = 0u32;
        let mut s_dark_cnt = 0u32;
        let mut gap = 0u32;

        for x in 0..width {
            let luma = pixel_luma(bgra, (row_base + x as usize) * 4);
            if luma <= 14 {
                if !in_span {
                    in_span = true;
                    s_start = x;
                    s_dark_cnt = 0;
                }
                s_last_dark = x;
                s_dark_cnt += 1;
                gap = 0;
            } else if in_span {
                gap += 1;
                if gap > h_gap_bridge {
                    let span_w = s_last_dark.saturating_sub(s_start) + 1;
                    if span_w >= min_box_w
                        && span_w <= max_box_w
                        && s_dark_cnt * 100 >= span_w * 72
                    {
                        spans.push((s_start, s_last_dark + 1));
                    }
                    in_span = false;
                    gap = 0;
                }
            }
        }
        if in_span {
            let span_w = s_last_dark.saturating_sub(s_start) + 1;
            if span_w >= min_box_w && span_w <= max_box_w && s_dark_cnt * 100 >= span_w * 72 {
                spans.push((s_start, s_last_dark + 1));
            }
        }

        // Flush stale active clusters
        let mut still_active = Vec::with_capacity(active.len());
        for cl in active.drain(..) {
            if y.saturating_sub(cl.last_row) > v_gap_bridge {
                finished.push(cl);
            } else {
                still_active.push(cl);
            }
        }
        active = still_active;

        // Match each row span to an existing aligned cluster or start a new cluster
        for (lx, rx) in spans {
            let mut matched_idx = None;
            let mut best_err = u32::MAX;
            for (idx, cl) in active.iter().enumerate() {
                let err_l = cl.avg_l().abs_diff(lx);
                let err_r = cl.avg_r().abs_diff(rx);
                if err_l <= align_tol && err_r <= align_tol {
                    let err = err_l + err_r;
                    if err < best_err {
                        best_err = err;
                        matched_idx = Some(idx);
                    }
                }
            }
            if let Some(idx) = matched_idx {
                let cl = &mut active[idx];
                cl.y1 = y;
                cl.last_row = y;
                cl.min_x = cl.min_x.min(lx);
                cl.max_x = cl.max_x.max(rx);
                cl.sum_l += lx as u64;
                cl.sum_r += rx as u64;
                cl.row_count += 1;
            } else {
                active.push(PanelCluster {
                    y0: y,
                    y1: y,
                    last_row: y,
                    min_x: lx,
                    max_x: rx,
                    sum_l: lx as u64,
                    sum_r: rx as u64,
                    row_count: 1,
                });
            }
        }
    }
    finished.extend(active);

    // Pick best tooltip panel: tall dark rectangle closest to the hovered cursor
    let mut best_cl: Option<PanelCluster> = None;
    let mut best_score = f64::NEG_INFINITY;
    for cl in finished {
        let h = cl.height();
        let lx = cl.avg_l();
        let rx = cl.avg_r();
        let w = rx.saturating_sub(lx);
        // Since text rows are bridged vertically, qualifying near-black padding rows make up >=18% of tooltip height
        if h < min_box_h || w < min_box_w || cl.row_count * 100 < h * 18 {
            continue;
        }
        let mut score = (h as f64) * 0.7 + (cl.row_count as f64) * 0.3;
        if let Some((cx, cy)) = cursor_rel {
            let box_cx = (lx + rx) / 2;
            let dx = (box_cx as f64 - cx as f64).abs();
            // Horizontal distance to the tooltip center is decisive when 2 tooltips are open (Shift Compare)
            let dy = if cy > cl.y1 {
                (cy - cl.y1) as f64
            } else if cy < cl.y0 {
                (cl.y0 - cy) as f64
            } else {
                0.0
            };
            score -= dx * 0.85 + dy * 0.35;
        }
        if score > best_score {
            best_score = score;
            best_cl = Some(cl);
        }
    }

    let cl = best_cl?;
    let mut min_x = cl.avg_l();
    let mut max_x = cl.avg_r().min(width);
    let mut body_y1 = cl.y1.min(height.saturating_sub(1));

    // Step A: Walk UPWARD from `cl.y0` across the dark tooltip body using the seed's horizontal span
    // to find `body_top` (directly beneath the opaque rarity header bottom border).
    let seed_x0 = (min_x + 6).min(max_x);
    let seed_x1 = max_x.saturating_sub(6).max(seed_x0 + 1);
    let seed_w = seed_x1 - seed_x0;
    let seed_margin = (seed_w / 10).clamp(12, 40).min(seed_w / 3);

    let mut body_top = cl.y0;
    let mut body_miss = 0u32;
    for y in (0..cl.y0).rev() {
        let row_base = (y * width) as usize;
        let mut d22 = 0u32;
        let mut d56 = 0u32;
        for x in seed_x0..seed_x1 {
            let l = pixel_luma(bgra, (row_base + x as usize) * 4);
            if l <= 22 {
                d22 += 1;
                d56 += 1;
            } else if l <= 56 {
                d56 += 1;
            }
        }
        let mut edge_dark = 0u32;
        let edge_tot = seed_margin * 2;
        for dx in 0..seed_margin {
            if pixel_luma(bgra, (row_base + (seed_x0 + dx) as usize) * 4) <= 26 {
                edge_dark += 1;
            }
            if pixel_luma(bgra, (row_base + (seed_x1 - 1 - dx) as usize) * 4) <= 26 {
                edge_dark += 1;
            }
        }
        let is_body_row = d22 * 100 >= seed_w * 52
            || (d56 * 100 >= seed_w * 74 && edge_dark * 100 >= edge_tot.max(1) * 58);
        if is_body_row {
            body_top = y;
            body_miss = 0;
        } else {
            body_miss += 1;
            if body_miss > 12 {
                break;
            }
        }
    }

    // Step B: Trace PoE2's 100% opaque horizontal header frame borders right above `body_top`!
    // Every PoE2 item tooltip (Rare gold / Magic blue / Unique orange / Normal grey) has crisp
    // horizontal frame border rows at the bottom and top of the rarity banner spanning the exact
    // full tooltip width (never broken by translucent icons behind the body, and cleanly broken
    // at the gap between Shift-Compare tooltips).
    let max_hdr_scan = ((max_x - min_x) / 2).clamp(110, 260);
    let hdr_scan_top = body_top.saturating_sub(max_hdr_scan);
    let mut bottom_border_span: Option<(u32, u32)> = None;
    let mut top_border_y: Option<u32> = None;

    for y in (hdr_scan_top..body_top).rev() {
        let row_base = (y * width) as usize;
        let mut bright_cnt = 0u32;
        for x in seed_x0..seed_x1 {
            let l = pixel_luma(bgra, (row_base + x as usize) * 4);
            if (38..=230).contains(&l) {
                bright_cnt += 1;
            }
        }
        if bright_cnt * 100 >= seed_w * 82 {
            // Trace this exact horizontal border line LEFT and RIGHT until the frame ends
            let mut lx = seed_x0;
            let mut miss = 0u32;
            for x in (0..seed_x0).rev() {
                let l = pixel_luma(bgra, (row_base + x as usize) * 4);
                if (32..=235).contains(&l) {
                    lx = x;
                    miss = 0;
                } else {
                    miss += 1;
                    if miss > 6 {
                        break;
                    }
                }
            }
            let mut rx = seed_x1;
            miss = 0;
            for x in seed_x1..width {
                let l = pixel_luma(bgra, (row_base + x as usize) * 4);
                if (32..=235).contains(&l) {
                    rx = x + 1;
                    miss = 0;
                } else {
                    miss += 1;
                    if miss > 6 {
                        break;
                    }
                }
            }
            let span_w = rx.saturating_sub(lx);
            if span_w >= min_box_w && span_w <= max_box_w {
                if bottom_border_span.is_none() {
                    bottom_border_span = Some((lx, rx));
                }
                // Only accept top border rows horizontally consistent with the tooltip header
                if let Some((bl, br)) = bottom_border_span {
                    if lx.abs_diff(bl) <= 120 && rx.abs_diff(br) <= 120 {
                        top_border_y = Some(y);
                    }
                }
            }
        }
    }

    if let Some((bl, br)) = bottom_border_span {
        min_x = min_x.min(bl);
        max_x = max_x.max(br);
    }

    // Apply 10 px horizontal safety pad so leftmost/rightmost glyphs are never clipped
    min_x = min_x.saturating_sub(10);
    max_x = (max_x + 10).min(width);
    let box_w = max_x.saturating_sub(min_x);
    if box_w < min_box_w {
        return None;
    }

    let inner_x0 = (min_x + 10).min(max_x);
    let inner_x1 = max_x.saturating_sub(10).max(inner_x0 + 1);
    let inner_w = inner_x1 - inner_x0;
    let margin_w = (inner_w / 10).clamp(16, 48).min(inner_w / 3);

    // Step C: Walk DOWNWARD across the full recovered tooltip width to include bottom mod lines
    // while stopping cleanly before the bright inventory grid below the tooltip.
    let mut down_miss = 0u32;
    for y in (body_y1 + 1)..height {
        let row_base = (y * width) as usize;
        let mut d20 = 0u32;
        let mut d56 = 0u32;
        for x in inner_x0..inner_x1 {
            let l = pixel_luma(bgra, (row_base + x as usize) * 4);
            if l <= 20 {
                d20 += 1;
                d56 += 1;
            } else if l <= 56 {
                d56 += 1;
            }
        }
        let mut edge_dark = 0u32;
        let edge_tot = margin_w * 2;
        for dx in 0..margin_w {
            if pixel_luma(bgra, (row_base + (inner_x0 + dx) as usize) * 4) <= 24 {
                edge_dark += 1;
            }
            if pixel_luma(bgra, (row_base + (inner_x1 - 1 - dx) as usize) * 4) <= 24 {
                edge_dark += 1;
            }
        }
        let is_body_row = d20 * 100 >= inner_w * 60
            || (d56 * 100 >= inner_w * 82 && edge_dark * 100 >= edge_tot.max(1) * 70);
        if is_body_row {
            body_y1 = y;
            down_miss = 0;
        } else {
            down_miss += 1;
            if down_miss > 8 {
                break;
            }
        }
    }

    // Step D: Finalize top_y from the traced top header border (with fallback tint scan for
    // synthetic/borderless tooltips).
    let mut top_y = top_border_y.unwrap_or(body_top);
    if top_border_y.is_none() {
        let max_hdr_expand = ((box_w * 28) / 100).clamp(90, 280);
        let mut hdr_miss = 0u32;
        let scan_top = body_top.saturating_sub(max_hdr_expand);
        for y in (scan_top..body_top).rev() {
            let row_base = (y * width) as usize;
            let mut d56 = 0u32;
            let mut hdr_ok = 0u32;
            for x in inner_x0..inner_x1 {
                let idx = (row_base + x as usize) * 4;
                if pixel_luma(bgra, idx) <= 56 {
                    d56 += 1;
                }
                if is_tooltip_header_pixel(bgra, idx) {
                    hdr_ok += 1;
                }
            }
            if d56 * 100 >= inner_w * 76 || hdr_ok * 100 >= inner_w * 88 {
                top_y = y;
                hdr_miss = 0;
            } else {
                hdr_miss += 1;
                if hdr_miss > 12 {
                    break;
                }
            }
        }
    }

    let final_y0 = top_y.saturating_sub(4);
    let final_y1 = (body_y1 + 5).min(height);
    let final_h = final_y1.saturating_sub(final_y0);

    // Sample top header band to infer rarity (Rare gold / Unique orange-brown / Magic blue / Normal grey)
    let header_h = (body_top.saturating_sub(final_y0))
        .max((final_h / 6).clamp(28, 120))
        .min(final_h);
    let mut rare_votes = 0u32;
    let mut unique_votes = 0u32;
    let mut magic_votes = 0u32;
    for y in final_y0..(final_y0 + header_h) {
        for x in min_x..max_x {
            let idx = ((y * width + x) * 4) as usize;
            let b = bgra[idx] as i32;
            let g = bgra[idx + 1] as i32;
            let r = bgra[idx + 2] as i32;
            if r > 165 && g > 130 && b < 115 {
                rare_votes += 1;
            } else if r > 145 && g > 58 && g < 125 && b < 58 {
                unique_votes += 1;
            } else if b > 150 && r < 140 && g < 155 {
                magic_votes += 1;
            }
        }
    }
    let inferred_rarity =
        if unique_votes > rare_votes && unique_votes > magic_votes && unique_votes > 15 {
            "Unique"
        } else if magic_votes > rare_votes && magic_votes > 15 {
            "Magic"
        } else if rare_votes > 15 {
            "Rare"
        } else {
            "Normal"
        };

    Some(TooltipBox {
        x: min_x,
        y: final_y0,
        w: box_w,
        h: final_h,
        inferred_rarity,
    })
}

/// Convenience wrapper without cursor hint (used in unit tests).
pub fn detect_poe2_tooltip_box(bgra: &[u8], width: u32, height: u32) -> Option<TooltipBox> {
    detect_poe2_tooltip_box_guided(bgra, width, height, None)
}

/// Clean minor OCR character glitches on a single line (e.g. `+7O to maximum Life` -> `+70 to maximum Life`).
pub fn repair_ocr_line(raw: &str) -> String {
    let trimmed = raw
        .replace('\u{2014}', "-")
        .replace('\u{2013}', "-")
        .replace('−', "-")
        .replace(" :", ":")
        .replace('|', "I")
        .trim()
        .to_string();
    let chars: Vec<char> = trimmed.chars().collect();
    let mut out = String::with_capacity(trimmed.len());
    for i in 0..chars.len() {
        let c = chars[i];
        let prev_is_num =
            i > 0 && (chars[i - 1].is_ascii_digit() || matches!(chars[i - 1], '+' | '-'));
        let next_is_num =
            i + 1 < chars.len() && (chars[i + 1].is_ascii_digit() || chars[i + 1] == '%');
        if (c == 'O' || c == 'o') && (prev_is_num || next_is_num) {
            out.push('0');
        } else if matches!(c, 'l' | 'I') && prev_is_num && next_is_num {
            out.push('1');
        } else {
            out.push(c);
        }
    }
    out
}

fn title_case_phrase(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut cap_next = true;
    for ch in s.chars() {
        if ch.is_ascii_alphabetic() {
            if cap_next {
                out.push(ch.to_ascii_uppercase());
                cap_next = false;
            } else {
                out.push(ch.to_ascii_lowercase());
            }
        } else {
            cap_next = ch.is_whitespace() || ch == '-' || ch == '/';
            out.push(ch);
        }
    }
    out
}

fn item_class_from_type(item_type: &str) -> &'static str {
    match item_type.to_ascii_lowercase().as_str() {
        "one hand mace" | "one hand maces" => "One Hand Maces",
        "two hand mace" | "two hand maces" => "Two Hand Maces",
        "one hand sword" | "one hand swords" => "One Hand Swords",
        "two hand sword" | "two hand swords" => "Two Hand Swords",
        "one hand axe" | "one hand axes" => "One Hand Axes",
        "two hand axe" | "two hand axes" => "Two Hand Axes",
        "bow" | "bows" => "Bows",
        "crossbow" | "crossbows" => "Crossbows",
        "quarterstaff" | "quarterstaves" | "warstaff" => "Quarterstaves",
        "staff" | "staves" => "Staves",
        "wand" | "wands" => "Wands",
        "sceptre" | "sceptres" => "Sceptres",
        "spear" | "spears" => "Spears",
        "flail" | "flails" => "Flails",
        "dagger" | "daggers" => "Daggers",
        "claw" | "claws" => "Claws",
        "talisman" | "talismans" => "Talismans",
        "body armour" | "body armours" => "Body Armours",
        "helmet" | "helmets" => "Helmets",
        "gloves" => "Gloves",
        "boots" => "Boots",
        "shield" | "shields" => "Shields",
        "buckler" | "bucklers" => "Bucklers",
        "focus" | "foci" => "Foci",
        "quiver" | "quivers" => "Quivers",
        "amulet" | "amulets" => "Amulets",
        "ring" | "rings" => "Rings",
        "belt" | "belts" => "Belts",
        "jewel" | "jewels" => "Jewels",
        "charm" | "charms" => "Charms",
        _ => "",
    }
}

/// Exact case-insensitive PoE2 base item matcher (first pass: prevents Rare names from
/// colliding with short base substrings).
fn find_base_exact_ci<'a>(tbl: &'a TemplateTable, line: &str) -> Option<(&'a str, &'a str)> {
    let low = line.trim().to_ascii_lowercase();
    if low.len() < 4 || low.contains(':') || low.starts_with("requires") {
        return None;
    }
    let clean = low.strip_prefix("superior ").unwrap_or(&low);
    for b in &tbl.decoded.bases {
        if b.name.eq_ignore_ascii_case(clean) {
            return Some((b.name.as_str(), b.item_type.as_str()));
        }
    }
    None
}

/// Word-boundary substring case-insensitive PoE2 base matcher (for Magic/Normal names like
/// `"HALE GOLD RING OF THE DRAKE"`).
fn find_base_substring_ci<'a>(tbl: &'a TemplateTable, line: &str) -> Option<(&'a str, &'a str)> {
    let low = line.trim().to_ascii_lowercase();
    if low.len() < 4 || low.contains(':') || low.starts_with("requires") {
        return None;
    }
    let clean = low.strip_prefix("superior ").unwrap_or(&low);
    let mut best: Option<(&'a str, &'a str)> = None;
    let mut best_len = 0usize;
    for b in &tbl.decoded.bases {
        let bn_low = b.name.to_ascii_lowercase();
        if bn_low.len() < 4 || bn_low.len() <= best_len {
            continue;
        }
        if let Some(pos) = clean.find(&bn_low) {
            let left_ok = pos == 0 || !clean.as_bytes()[pos - 1].is_ascii_alphanumeric();
            let end = pos + bn_low.len();
            let right_ok = end == clean.len() || !clean.as_bytes()[end].is_ascii_alphanumeric();
            if left_ok && right_ok {
                best_len = bn_low.len();
                best = Some((b.name.as_str(), b.item_type.as_str()));
            }
        }
    }
    best
}

// OCR often drops commas between the level and attribute requirements.
// Preserve the distinction between required level and item level.
fn requirements_header(low: &str) -> Option<String> {
    let tail = low.strip_prefix("requires")?.trim_start_matches([':', ' ']);
    let mut tokens = tail.split(|c: char| !c.is_ascii_alphanumeric()).filter(|s| !s.is_empty());
    let mut level = 0;
    let mut attrs = String::new();
    while let Some(key) = tokens.next() {
        let value = tokens.next()?;
        if key == "level" || key == "lvl" {
            level = value.parse::<u16>().ok()?;
        } else {
            let stat = match value {
                "str" | "strength" => "Str",
                "int" | "intelligence" => "Int",
                "dex" | "dexterity" => "Dex",
                _ => return None,
            };
            let amount = key.parse::<u16>().ok()?;
            attrs.push_str(&format!(", {amount} {stat}"));
        }
    }
    (level > 0 || !attrs.is_empty()).then(|| format!("Requires Level {level}{attrs}"))
}

/// Normalize a PoE2 tooltip header/property line (typically ALL-CAPS from OCR) into the exact
/// Title Case prefix that `poe2_paste::parse_clipboard_item` parses.
fn normalize_ocr_header_line(ln: &str) -> Option<String> {
    let low = ln.trim().to_ascii_lowercase();
    if let Some(req) = requirements_header(&low) {
        return Some(req);
    }
    let pairs: &[(&str, &str)] = &[
        ("item level:", "Item Level:"),
        ("item level ", "Item Level:"),
        ("quality:", "Quality:"),
        ("physical damage:", "Physical Damage:"),
        ("critical hit chance:", "Critical Hit Chance:"),
        ("critical strike chance:", "Critical Hit Chance:"),
        ("attacks per second:", "Attacks per Second:"),
        ("aitacks per second:", "Attacks per Second:"),
        ("weapon range:", "Weapon Range:"),
        ("reload time:", "Reload Time:"),
        ("armour:", "Armour:"),
        ("evasion rating:", "Evasion Rating:"),
        ("evasion:", "Evasion Rating:"),
        ("energy shield:", "Energy Shield:"),
        ("runic ward:", "Runic Ward:"),
        ("ward:", "Runic Ward:"),
        ("block chance:", "Block chance:"),
        ("chance to block:", "Block chance:"),
        ("spirit:", "Spirit:"),
        ("requires: level ", "Requires: Level "),
        ("requires level ", "Requires Level "),
    ];
    for &(prefix_low, canonical) in pairs {
        if low.starts_with(prefix_low) {
            let rest = ln.trim()[prefix_low.len()..].trim();
            return Some(if canonical.ends_with(' ') {
                format!("{}{}", canonical, rest)
            } else {
                format!("{} {}", canonical, rest)
            });
        }
    }
    match low.as_str() {
        "corrupted" => Some("Corrupted".to_string()),
        "mirrored" => Some("Mirrored".to_string()),
        "unidentified" => Some("Unidentified".to_string()),
        _ => None,
    }
}

fn is_ocr_display_or_ui_noise(ln: &str) -> bool {
    let low = ln.trim().to_ascii_lowercase();
    low.starts_with("fire damage:")
        || low.starts_with("cold damage:")
        || low.starts_with("lightning damage:")
        || low.starts_with("elemental damage:")
        || low.starts_with("chaos damage:")
        || low.starts_with("alt ")
        || low.starts_with("shift ")
        || low == "inspect"
        || low == "compare"
        || low.starts_with("right click")
        || low.starts_with("left click")
        || low.starts_with("place into")
}

fn extract_dash_ranges(s: &str) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let lo_s = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let lo_end = i;
        while i < bytes.len() && bytes[i] == b' ' {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'-' {
            i += 1;
            while i < bytes.len() && bytes[i] == b' ' {
                i += 1;
            }
            let hi_s = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i > hi_s {
                if let (Ok(lo), Ok(hi)) = (
                    s[lo_s..lo_end].parse::<u32>(),
                    s[hi_s..i].parse::<u32>(),
                ) {
                    if hi >= lo && hi > 0 {
                        out.push((lo, hi));
                    }
                }
            }
        }
    }
    out
}

fn parse_header_ele_ranges(ln: &str) -> Vec<(&'static str, u32, u32)> {
    let low = ln.trim().to_ascii_lowercase();
    let (elem, prefix_len) = if low.starts_with("fire damage:") {
        ("Fire", "fire damage:".len())
    } else if low.starts_with("cold damage:") {
        ("Cold", "cold damage:".len())
    } else if low.starts_with("lightning damage:") {
        ("Lightning", "lightning damage:".len())
    } else if low.starts_with("elemental damage:") {
        ("Elemental", "elemental damage:".len())
    } else {
        return Vec::new();
    };
    let rest = &ln.trim()[prefix_len..];
    extract_dash_ranges(rest)
        .into_iter()
        .map(|(lo, hi)| (elem, lo, hi))
        .collect()
}

fn body_contains_ele_range(body_lines: &[String], lo: u32, hi: u32) -> bool {
    for ln in body_lines {
        let low = ln.to_ascii_lowercase();
        if !low.contains("adds ") || !low.contains(" damage") {
            continue;
        }
        if !(low.contains("fire") || low.contains("cold") || low.contains("lightning")) {
            continue;
        }
        // Extract first two integers from "Adds X to Y ..."
        let nums: Vec<u32> = ln
            .split(|c: char| !c.is_ascii_digit())
            .filter(|p| !p.is_empty())
            .filter_map(|p| p.parse::<u32>().ok())
            .collect();
        if nums.len() >= 2 && nums[0].abs_diff(lo) <= 1 && nums[1].abs_diff(hi) <= 1 {
            return true;
        }
    }
    false
}

/// Reconstruct PoE2 clipboard-style text from raw WinRT OCR lines so `poe2_paste` can score it.
/// Requires at least a recognized PoE2 base item OR item class so partial/garbled crops never
/// produce false "No matching slot" upgrade alerts. Also reconciles weapon Quality and missing
/// flat elemental damage against the tooltip's displayed Physical/Elemental Damage headers.
pub fn reconstruct_ocr_item_text(
    tbl: &TemplateTable,
    ocr_lines: &[String],
    inferred_rarity: &str,
) -> Option<String> {
    let cleaned: Vec<String> = ocr_lines
        .iter()
        .map(|l| repair_ocr_line(l))
        .filter(|l| !l.is_empty())
        .collect();
    if cleaned.len() < 2 {
        return None;
    }

    // 1. Scan top lines case-insensitively for a known PoE2 base item (exact match first, then magic substring)
    let mut matched_base: Option<(usize, String, String)> = None;
    for (idx, ln) in cleaned.iter().take(8).enumerate() {
        if let Some((bname, btype)) = find_base_exact_ci(tbl, ln) {
            matched_base = Some((idx, bname.to_string(), btype.to_string()));
            break;
        }
    }
    if matched_base.is_none() {
        for (idx, ln) in cleaned.iter().take(8).enumerate() {
            if let Some((bname, btype)) = find_base_substring_ci(tbl, ln) {
                matched_base = Some((idx, bname.to_string(), btype.to_string()));
                break;
            }
        }
    }

    // 2. Scan top lines for an explicit bare PoE2 item class header (e.g. "TWO HAND MACE")
    let mut detected_item_class = matched_base
        .as_ref()
        .map(|(_, _, btype)| item_class_from_type(btype).to_string())
        .unwrap_or_default();
    let mut class_line_idx: Option<usize> = None;
    for (idx, ln) in cleaned.iter().take(10).enumerate() {
        let cls = item_class_from_type(ln.trim());
        if !cls.is_empty() {
            if detected_item_class.is_empty() {
                detected_item_class = cls.to_string();
            }
            class_line_idx = Some(idx);
            break;
        }
    }

    let mut mod_hits = 0usize;
    let mut header_lines = Vec::new();
    let mut body_lines = Vec::new();
    let mut has_quality_hdr = false;
    let mut shown_phys_range: Option<(u32, u32)> = None;
    let mut shown_ele_ranges: Vec<(&'static str, u32, u32)> = Vec::new();

    for (idx, ln) in cleaned.iter().enumerate() {
        if Some(idx) == class_line_idx {
            continue;
        }
        if let Some((b_idx, _, _)) = matched_base {
            if idx == b_idx || (b_idx > 0 && idx == b_idx - 1 && !ln.contains(':')) {
                continue;
            }
        }
        if let Some(norm_hdr) = normalize_ocr_header_line(ln) {
            if norm_hdr.starts_with("Quality:") {
                has_quality_hdr = true;
            } else if let Some(rest) = norm_hdr.strip_prefix("Physical Damage:") {
                if let Some(&pair) = extract_dash_ranges(rest).first() {
                    shown_phys_range = Some(pair);
                }
            }
            header_lines.push(norm_hdr);
            continue;
        }
        let ele = parse_header_ele_ranges(ln);
        if !ele.is_empty() {
            shown_ele_ranges.extend(ele);
            // Keep canonical Elemental/Fire/Cold/Lightning header line so `reconcile_ocr_header_stats`
            // can read exact in-game displayed tooltip DPS directly without jitter.
            let low = ln.trim().to_ascii_lowercase();
            let canonical_ele = if low.starts_with("elemental damage:") {
                format!("Elemental Damage: {}", ln.trim()["elemental damage:".len()..].trim())
            } else if low.starts_with("fire damage:") {
                format!("Fire Damage: {}", ln.trim()["fire damage:".len()..].trim())
            } else if low.starts_with("cold damage:") {
                format!("Cold Damage: {}", ln.trim()["cold damage:".len()..].trim())
            } else if low.starts_with("lightning damage:") {
                format!("Lightning Damage: {}", ln.trim()["lightning damage:".len()..].trim())
            } else {
                String::new()
            };
            if !canonical_ele.is_empty() {
                header_lines.push(canonical_ele);
            }
            continue;
        }
        if ln.trim().to_ascii_lowercase().starts_with("chaos damage:") {
            let rest = ln.trim()["chaos damage:".len()..].trim();
            header_lines.push(format!("Chaos Damage: {}", rest));
            continue;
        }
        if is_ocr_display_or_ui_noise(ln) {
            continue;
        }
        if tbl.match_mod_line(ln).is_some() {
            mod_hits += 1;
            body_lines.push(ln.clone());
        }
    }

    // Strict gate: must identify a real PoE2 base OR item class, and Rare/Magic items must have
    // at least 1 recognized mod or weapon/armour stat header (rejects half-clipped 0-mod crops).
    if matched_base.is_none() && detected_item_class.is_empty() {
        return None;
    }
    if matched_base.is_none() && mod_hits < 2 {
        return None;
    }
    if (inferred_rarity == "Rare" || inferred_rarity == "Magic")
        && mod_hits == 0
        && shown_phys_range.is_none()
        && shown_ele_ranges.is_empty()
        && !header_lines.iter().any(|h| ["Armour:", "Energy Shield:", "Evasion Rating:", "Block chance:", "Chaos Damage:"]
            .iter().any(|prefix| h.starts_with(prefix)))
    {
        return None;
    }

    // Reconcile any elemental weapon damage displayed in the tooltip header ("Elemental Damage: 4-5, 8-13")
    // whose explicit mod line was obscured by translucent background art.
    for (elem, lo, hi) in shown_ele_ranges {
        // An untyped elemental range establishes total DPS only, never the damage type.
        if elem != "Elemental" && !body_contains_ele_range(&body_lines, lo, hi) {
            let elem_word = elem;
            body_lines.push(format!("Adds {} to {} {} Damage", lo, hi, elem_word));
        }
    }

    let build_text = |extra_quality: Option<i32>| -> String {
        let mut out = Vec::new();
        if !detected_item_class.is_empty() {
            out.push(format!("Item Class: {}", detected_item_class));
        }
        out.push(format!("Rarity: {}", inferred_rarity));

        if let Some((b_idx, ref bname, _)) = matched_base {
            if b_idx > 0 && inferred_rarity != "Magic" && inferred_rarity != "Normal" {
                let cand_name = cleaned[b_idx - 1].trim();
                if !cand_name.is_empty()
                    && !cand_name.contains(':')
                    && item_class_from_type(cand_name).is_empty()
                    && !is_ocr_display_or_ui_noise(cand_name)
                    && tbl.match_mod_line(cand_name).is_none()
                {
                    out.push(title_case_phrase(cand_name));
                } else {
                    out.push(bname.clone());
                }
            } else {
                out.push(bname.clone());
            }
            out.push(bname.clone());
        } else {
            let title_cand = cleaned
                .iter()
                .take(class_line_idx.unwrap_or(2))
                .find(|l| !l.contains(':') && !is_ocr_display_or_ui_noise(l))
                .map(|l| title_case_phrase(l))
                .unwrap_or_else(|| detected_item_class.clone());
            out.push(title_cand);
            out.push(detected_item_class.clone());
        }

        if !header_lines.is_empty() || extra_quality.is_some() {
            out.push("--------".to_string());
            if let Some(q) = extra_quality {
                out.push(format!("Quality: +{}% (augmented)", q));
            }
            out.extend(header_lines.iter().cloned());
        }
        if !body_lines.is_empty() {
            out.push("--------".to_string());
            out.extend(body_lines.iter().cloned());
        }
        out.join("\n")
    };

    let initial = build_text(None);

    // If Quality line was obscured by background world text (e.g. translucent over town labels)
    // estimate quality only when both displayed bounds fit the same scale.
    if !has_quality_hdr {
        if let Some((lo, hi)) = shown_phys_range {
            let trial = poe2_paste::parse_clipboard_item(tbl, &initial);
            if let Some(wd) = trial.weapon_data {
                let calc_avg = (wd.phys_min + wd.phys_max) * 0.5;
                let shown_avg = (lo as f64 + hi as f64) * 0.5;
                if calc_avg > 1.0 && shown_avg > calc_avg * 1.035 && shown_avg <= calc_avg * 1.32 {
                    let inferred_q = ((shown_avg / calc_avg - 1.0) * 100.0)
                        .round()
                        .clamp(1.0, 30.0) as i32;
                    let scale = 1.0 + inferred_q as f64 / 100.0;
                    if (wd.phys_min * scale - lo as f64).abs() <= 1.0
                        && (wd.phys_max * scale - hi as f64).abs() <= 1.0
                    {
                        return Some(build_text(Some(inferred_q)));
                    }
                }
            }
        }
    }

    Some(initial)
}

fn parse_first_num(s: &str) -> Option<f64> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && !bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i >= bytes.len() {
        return None;
    }
    let start = i;
    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
        i += 1;
    }
    s[start..i].parse::<f64>().ok()
}

/// Reconcile a Hover OCR `ParsedItem`'s weapon DPS and armour defences directly against the exact
/// in-game computed header lines (`Physical Damage: 39-53`, `Elemental Damage: 4-5, 8-13`,
/// `Attacks per Second: 1.16`, `Armour:`, `Evasion Rating:`, `Energy Shield:`).
/// Also strips local weapon mods from `parsed.mods` if no `BaseItemDef` matched so they are never
/// double-counted globally on top of the tooltip's final displayed DPS.
pub fn reconcile_ocr_header_stats(
    tbl: &TemplateTable,
    raw_text: &str,
    parsed: &mut poe2_paste::ParsedItem,
) {
    let mut phys_pair: Option<(f64, f64)> = None;
    let mut ele_avg_sum = 0.0f64;
    let mut combined_ele = None;
    let mut chaos_avg_sum = 0.0f64;
    let mut header_aps: Option<f64> = None;
    let mut header_crit: Option<f64> = None;
    let mut header_armour: Option<f64> = None;
    let mut header_evasion: Option<f64> = None;
    let mut header_es: Option<f64> = None;

    for raw_ln in raw_text.lines() {
        let ln = raw_ln.trim();
        if let Some(rest) = ln.strip_prefix("Physical Damage:") {
            if let Some(&(lo, hi)) = extract_dash_ranges(rest).first() {
                phys_pair = Some((lo as f64, hi as f64));
            }
        } else if let Some(rest) = ln.strip_prefix("Elemental Damage:") {
            let sum: f64 = extract_dash_ranges(rest).into_iter()
                .map(|(lo, hi)| (lo as f64 + hi as f64) * 0.5).sum();
            if sum > 0.0 { combined_ele = Some(sum); }
        } else if let Some(rest) = ln.strip_prefix("Fire Damage:")
            .or_else(|| ln.strip_prefix("Cold Damage:"))
            .or_else(|| ln.strip_prefix("Lightning Damage:"))
        {
            for (lo, hi) in extract_dash_ranges(rest) {
                ele_avg_sum += (lo as f64 + hi as f64) * 0.5;
            }
        } else if let Some(rest) = ln.strip_prefix("Chaos Damage:") {
            for (lo, hi) in extract_dash_ranges(rest) {
                chaos_avg_sum += (lo as f64 + hi as f64) * 0.5;
            }
        } else if let Some(rest) = ln.strip_prefix("Attacks per Second:") {
            header_aps = parse_first_num(rest).filter(|&v| v > 0.2 && v < 15.0);
        } else if let Some(rest) = ln.strip_prefix("Critical Hit Chance:") {
            header_crit = parse_first_num(rest).filter(|&v| v > 0.0 && v <= 100.0);
        } else if let Some(rest) = ln.strip_prefix("Armour:") {
            header_armour = parse_first_num(rest).filter(|&v| v > 0.0);
        } else if let Some(rest) = ln.strip_prefix("Evasion Rating:") {
            header_evasion = parse_first_num(rest).filter(|&v| v > 0.0);
        } else if let Some(rest) = ln.strip_prefix("Energy Shield:") {
            header_es = parse_first_num(rest).filter(|&v| v > 0.0);
        }
    }

    // A combined header may overlap individually coloured elemental lines.
    ele_avg_sum = combined_ele.unwrap_or(ele_avg_sum);
    if phys_pair.is_some() || ele_avg_sum > 0.0 || chaos_avg_sum > 0.0 {
        let wd = parsed
            .weapon_data
            .get_or_insert_with(poe2_paste::WeaponData::default);
        let aps = header_aps
            .or_else(|| (wd.attack_rate > 0.2).then_some(wd.attack_rate))
            .unwrap_or(1.2);
        wd.attack_rate = aps;
        if let Some(c) = header_crit {
            wd.crit_chance = c;
        }
        if let Some((lo, hi)) = phys_pair {
            wd.phys_min = lo;
            wd.phys_max = hi;
            wd.phys_dps = (lo + hi) * 0.5 * aps;
        }
        if ele_avg_sum > 0.0 {
            wd.ele_dps = ele_avg_sum * aps;
        }
        if chaos_avg_sum > 0.0 {
            wd.chaos_dps = chaos_avg_sum * aps;
        }
        wd.total_dps = wd.phys_dps + wd.ele_dps + wd.chaos_dps;

        // Strip local weapon mods from `parsed.mods` when no BaseItemDef matched (otherwise
        // `poe2_paste::local_calc` did not consume them and they would double-count globally
        // on top of the tooltip's already-computed Physical/Elemental/APS header DPS!).
        if tbl.find_base(&parsed.base_name, None, &parsed.item_class).is_none() {
            let ids = &tbl.local_ids;
            parsed.mods.retain(|m| {
                let id = m.stat_id;
                let is_local_wpn = m.tag_len == 0
                    && m.kw_flags == 0
                    && (id == ids.physical_damage
                        || id == ids.phys_min
                        || id == ids.phys_max
                        || id == ids.fire_min
                        || id == ids.fire_max
                        || id == ids.cold_min
                        || id == ids.cold_max
                        || id == ids.light_min
                        || id == ids.light_max
                        || id == ids.chaos_min
                        || id == ids.chaos_max
                        || id == ids.speed
                        || id == ids.crit_chance);
                !is_local_wpn
            });
        }
    }

    if header_armour.is_some() || header_evasion.is_some() || header_es.is_some() {
        let ad = parsed
            .armour_data
            .get_or_insert_with(poe2_paste::ArmourData::default);
        if let Some(a) = header_armour {
            ad.armour = a;
        }
        if let Some(e) = header_evasion {
            ad.evasion = e;
        }
        if let Some(es) = header_es {
            ad.energy_shield = es;
        }
    }
}

#[cfg(windows)]
pub fn ocr_tooltip_from_bgra_patch(
    tbl: &TemplateTable,
    bgra: &[u8],
    cap_w: u32,
    cap_h: u32,
    cursor_rel: Option<(u32, u32)>,
) -> Option<(TooltipBox, Vec<String>, Option<String>)> {
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;

    let tbox = detect_poe2_tooltip_box_guided(bgra, cap_w, cap_h, cursor_rel)?;

    let mut cropped = vec![0u8; (tbox.w * tbox.h * 4) as usize];
    for row in 0..tbox.h {
        let src_off = (((tbox.y + row) * cap_w + tbox.x) * 4) as usize;
        let dst_off = (row * tbox.w * 4) as usize;
        let row_bytes = (tbox.w * 4) as usize;
        cropped[dst_off..dst_off + row_bytes].copy_from_slice(&bgra[src_off..src_off + row_bytes]);
    }

    let engine = OcrEngine::TryCreateFromUserProfileLanguages().ok()?;
    let writer = DataWriter::new().ok()?;
    writer.WriteBytes(&cropped).ok()?;
    let ibuf = writer.DetachBuffer().ok()?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &ibuf,
        BitmapPixelFormat::Bgra8,
        tbox.w as i32,
        tbox.h as i32,
    )
    .ok()?;
    let ocr_res = engine.RecognizeAsync(&bitmap).ok()?.get().ok()?;
    let lines_view = ocr_res.Lines().ok()?;

    let mut ocr_lines = Vec::new();
    for line in lines_view {
        if let Ok(txt) = line.Text() {
            ocr_lines.push(txt.to_string_lossy());
        }
    }

    let recon = reconstruct_ocr_item_text(tbl, &ocr_lines, tbox.inferred_rarity);
    Some((tbox, ocr_lines, recon))
}

#[cfg(windows)]
pub fn capture_and_ocr_near_cursor(
    tbl: &TemplateTable,
    overlay_hwnd: Option<isize>,
    exclude_overlay_rect: Option<WorkRect>,
) -> Option<(String, WorkRect)> {
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        SRCCOPY,
    };

    let cursor = crate::win_overlay::get_cursor_pos();
    let (_, mon_rect) = crate::win_overlay::get_active_monitor_bounds(cursor);
    let (cap_x, cap_y, cap_w, cap_h) =
        crate::win_overlay::compute_ocr_capture_rect(cursor, mon_rect);

    // 1. Capture screen patch around cursor via standard Win32 GDI BitBlt (no game hooks!),
    // temporarily excluding our own overlay via WDA_EXCLUDEFROMCAPTURE (~15 ms, zero flicker)
    // so Hover OCR reads pure unobstructed PoE2 pixels straight through the overlay while
    // keeping Windows screenshots / Snipping Tool working normally.
    let (bgra_opt, excluded_via_dwm) =
        crate::win_overlay::with_window_excluded_from_capture(overlay_hwnd, || unsafe {
            let hdc_screen = GetDC(std::ptr::null_mut());
            if hdc_screen.is_null() {
                return None;
            }
            let hdc_mem = CreateCompatibleDC(hdc_screen);
            let hbm = CreateCompatibleBitmap(hdc_screen, cap_w, cap_h);
            let old = SelectObject(hdc_mem, hbm as _);
            let ok = BitBlt(hdc_mem, 0, 0, cap_w, cap_h, hdc_screen, cap_x, cap_y, SRCCOPY) != 0;

            let mut buf = vec![0u8; (cap_w * cap_h * 4) as usize];
            if ok {
                let mut bmi: BITMAPINFO = std::mem::zeroed();
                bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                bmi.bmiHeader.biWidth = cap_w;
                bmi.bmiHeader.biHeight = -cap_h; // top-down DIB
                bmi.bmiHeader.biPlanes = 1;
                bmi.bmiHeader.biBitCount = 32;
                bmi.bmiHeader.biCompression = BI_RGB;
                GetDIBits(
                    hdc_mem,
                    hbm,
                    0,
                    cap_h as u32,
                    buf.as_mut_ptr() as _,
                    &mut bmi,
                    DIB_RGB_COLORS,
                );
            }
            SelectObject(hdc_mem, old);
            DeleteObject(hbm as _);
            DeleteDC(hdc_mem);
            ReleaseDC(std::ptr::null_mut(), hdc_screen);
            if ok {
                Some(buf)
            } else {
                None
            }
        });
    let mut bgra = bgra_opt?;

    // 2. Fallback rect mask only if DWM exclusion was unavailable (e.g. older Windows 10)
    if !excluded_via_dwm {
        if let Some(ex) = exclude_overlay_rect {
            mask_rect_in_bgra(&mut bgra, cap_x, cap_y, cap_w as u32, cap_h as u32, ex);
        }
    }

    let cursor_rel = (
        (cursor.x - cap_x).clamp(0, cap_w.saturating_sub(1)) as u32,
        (cursor.y - cap_y).clamp(0, cap_h.saturating_sub(1)) as u32,
    );

    let (tbox, _, recon) =
        ocr_tooltip_from_bgra_patch(tbl, &bgra, cap_w as u32, cap_h as u32, Some(cursor_rel))?;
    let text = recon?;
    let tooltip_rect = WorkRect {
        left: cap_x + tbox.x as i32,
        top: cap_y + tbox.y as i32,
        right: cap_x + (tbox.x + tbox.w) as i32,
        bottom: cap_y + (tbox.y + tbox.h) as i32,
    };
    Some((text, tooltip_rect))
}

#[cfg(not(windows))]
pub fn capture_and_ocr_near_cursor(
    _tbl: &TemplateTable,
    _overlay_hwnd: Option<isize>,
    _exclude_overlay_rect: Option<WorkRect>,
) -> Option<(String, WorkRect)> {
    None
}
