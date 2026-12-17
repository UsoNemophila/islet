//! Vector glyphs drawn from SVG path data: a tiny parser for single-outline
//! paths (M/L/H/V/C/Z, absolute and relative) that flattens curves into a
//! polygon for `DrawCtx::fill_polygon`.

/// The Claude symbol (Wikimedia Commons "Claude AI symbol.svg", CC0),
/// in a 100×100 box. Used only on the Claude usage page, at the user's request.
pub const CLAUDE_MARK: &str = "m19.6 66.5 19.7-11 .3-1-.3-.5h-1l-3.3-.2-11.2-.3L14 53l-9.5-.5-2.4-.5L0 49l.2-1.5 2-1.3 2.9.2 6.3.5 9.5.6 6.9.4L38 49.1h1.6l.2-.7-.5-.4-.4-.4L29 41l-10.6-7-5.6-4.1-3-2-1.5-2-.6-4.2 2.7-3 3.7.3.9.2 3.7 2.9 8 6.1L37 36l1.5 1.2.6-.4.1-.3-.7-1.1L33 25l-6-10.4-2.7-4.3-.7-2.6c-.3-1-.4-2-.4-3l3-4.2L28 0l4.2.6L33.8 2l2.6 6 4.1 9.3L47 29.9l2 3.8 1 3.4.3 1h.7v-.5l.5-7.2 1-8.7 1-11.2.3-3.2 1.6-3.8 3-2L61 2.6l2 2.9-.3 1.8-1.1 7.7L59 27.1l-1.5 8.2h.9l1-1.1 4.1-5.4 6.9-8.6 3-3.5L77 13l2.3-1.8h4.3l3.1 4.7-1.4 4.9-4.4 5.6-3.7 4.7-5.3 7.1-3.2 5.7.3.4h.7l12-2.6 6.4-1.1 7.6-1.3 3.5 1.6.4 1.6-1.4 3.4-8.2 2-9.6 2-14.3 3.3-.2.1.2.3 6.4.6 2.8.2h6.8l12.6 1 3.3 2 1.9 2.7-.3 2-5.1 2.6-6.8-1.6-16-3.8-5.4-1.3h-.8v.4l4.6 4.5 8.3 7.5L89 80.1l.5 2.4-1.3 2-1.4-.2-9.2-7-3.6-3-8-6.8h-.5v.7l1.8 2.7 9.8 14.7.5 4.5-.7 1.4-2.6 1-2.7-.6-5.8-8-6-9-4.7-8.2-.5.4-2.9 30.2-1.3 1.5-3 1.2-2.5-2-1.4-3 1.4-6.2 1.6-8 1.3-6.4 1.2-7.9.7-2.6v-.2H49L43 72l-9 12.3-7.2 7.6-1.7.7-3-1.5.3-2.8L24 86l10-12.8 6-7.9 4-4.6-.1-.5h-.3L17.2 77.4l-4.7.6-2-2 .2-3 1-1 8-5.5Z";

/// Segments per cubic curve when flattening.
const CURVE_STEPS: usize = 6;

/// The outline of a single-figure SVG path as polygon points. Unknown
/// commands end the parse (what was read so far is returned).
pub fn parse_path(d: &str) -> Vec<(f32, f32)> {
    let toks = tokens(d);
    let mut out = Vec::new();
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let mut cmd = ' ';
    let mut i = 0;
    let num = |i: &mut usize| -> Option<f32> {
        match toks.get(*i) {
            Some(Tok::Num(v)) => {
                *i += 1;
                Some(*v)
            }
            _ => None,
        }
    };
    while i < toks.len() {
        if let Tok::Cmd(c) = toks[i] {
            cmd = c;
            i += 1;
            if c == 'Z' || c == 'z' {
                continue;
            }
        }
        let rel = cmd.is_ascii_lowercase();
        let (ox, oy) = if rel { (x, y) } else { (0.0, 0.0) };
        match cmd.to_ascii_uppercase() {
            'M' | 'L' => {
                let (Some(a), Some(b)) = (num(&mut i), num(&mut i)) else { break };
                (x, y) = (ox + a, oy + b);
                out.push((x, y));
                // Extra pairs after a move are line-tos.
                if cmd == 'M' {
                    cmd = 'L';
                } else if cmd == 'm' {
                    cmd = 'l';
                }
            }
            'H' => {
                let Some(a) = num(&mut i) else { break };
                x = ox + a;
                out.push((x, y));
            }
            'V' => {
                let Some(b) = num(&mut i) else { break };
                y = oy + b;
                out.push((x, y));
            }
            'C' => {
                let mut v = [0.0f32; 6];
                for slot in v.iter_mut() {
                    let Some(n) = num(&mut i) else { return out };
                    *slot = n;
                }
                let (p0, p1, p2, p3) = ((x, y), (ox + v[0], oy + v[1]), (ox + v[2], oy + v[3]), (ox + v[4], oy + v[5]));
                for s in 1..=CURVE_STEPS {
                    let t = s as f32 / CURVE_STEPS as f32;
                    let u = 1.0 - t;
                    let (a, b, c, e) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                    out.push((a * p0.0 + b * p1.0 + c * p2.0 + e * p3.0, a * p0.1 + b * p1.1 + c * p2.1 + e * p3.1));
                }
                (x, y) = p3;
            }
            _ => break,
        }
    }
    out
}

enum Tok {
    Cmd(char),
    Num(f32),
}

/// Commands and numbers; a number ends at a sign or a second `.`.
fn tokens(d: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let flush = |cur: &mut String, out: &mut Vec<Tok>| {
        if let Ok(v) = cur.parse::<f32>() {
            out.push(Tok::Num(v));
        }
        cur.clear();
    };
    for ch in d.chars() {
        match ch {
            '0'..='9' => cur.push(ch),
            '.' => {
                if cur.contains('.') {
                    flush(&mut cur, &mut out);
                }
                cur.push('.');
            }
            '-' | '+' => {
                flush(&mut cur, &mut out);
                cur.push(ch);
            }
            c if c.is_ascii_alphabetic() => {
                flush(&mut cur, &mut out);
                out.push(Tok::Cmd(c));
            }
            _ => flush(&mut cur, &mut out),
        }
    }
    flush(&mut cur, &mut out);
    out
}

/// Points of `d` scaled from a `box_size` square into one of `size`
/// centred on `(cx, cy)`.
pub fn fit(points: &[(f32, f32)], box_size: f32, cx: f32, cy: f32, size: f32) -> Vec<(f32, f32)> {
    let k = size / box_size;
    points.iter().map(|&(x, y)| (cx + (x - box_size / 2.0) * k, cy + (y - box_size / 2.0) * k)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: &[(f32, f32)], b: &[(f32, f32)]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(p, q)| (p.0 - q.0).abs() < 1e-4 && (p.1 - q.1).abs() < 1e-4)
    }

    #[test]
    fn lines_absolute_relative_and_axis() {
        // After m, further pairs are relative line-tos.
        assert!(close(&parse_path("m1 2 3 4h1v-1Z"), &[(1.0, 2.0), (4.0, 6.0), (5.0, 6.0), (5.0, 5.0)]));
        assert!(close(&parse_path("M1 2L3 4H0V9z"), &[(1.0, 2.0), (3.0, 4.0), (0.0, 4.0), (0.0, 9.0)]));
        assert!(close(&parse_path("M0 0l1 1 2 2"), &[(0.0, 0.0), (1.0, 1.0), (3.0, 3.0)]));
    }

    #[test]
    fn compact_numbers() {
        // ".3-1" is 0.3 then -1; "1.5.5" is 1.5 then 0.5.
        assert!(close(&parse_path("M0 0l.3-1 1.5.5"), &[(0.0, 0.0), (0.3, -1.0), (1.8, -0.5)]));
    }

    #[test]
    fn curves_flatten_to_their_end_point() {
        let p = parse_path("M0 0c0 1 1 1 1 0");
        assert_eq!(p.len(), 1 + CURVE_STEPS);
        let last = *p.last().unwrap();
        assert!((last.0 - 1.0).abs() < 1e-4 && last.1.abs() < 1e-4);
        // The middle of the curve bulges toward the control points.
        assert!(p[CURVE_STEPS / 2].1 > 0.5);
        // A following relative command continues from the curve's end.
        assert_eq!(*parse_path("M0 0c0 1 1 1 1 0l1 0").last().unwrap(), (2.0, 0.0));
    }

    #[test]
    fn claude_mark_fills_its_box() {
        let p = parse_path(CLAUDE_MARK);
        assert!(p.len() > 150, "every segment read ({} points)", p.len());
        let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for &(x, y) in &p {
            lo = (lo.0.min(x), lo.1.min(y));
            hi = (hi.0.max(x), hi.1.max(y));
        }
        assert!(lo.0 >= -0.01 && lo.1 >= -0.01 && hi.0 <= 100.01 && hi.1 <= 100.01, "{lo:?} {hi:?}");
        assert!(hi.0 - lo.0 > 95.0 && hi.1 - lo.1 > 95.0, "{lo:?} {hi:?}");
        // Ends next to where it started (the data is rounded; Z closes the gap).
        let (a, b) = (p[0], *p.last().unwrap());
        assert!((a.0 - b.0).abs() < 0.2 && (a.1 - b.1).abs() < 0.2, "{a:?} {b:?}");
    }

    #[test]
    fn fit_scales_around_a_centre() {
        let p = fit(&[(0.0, 0.0), (100.0, 100.0)], 100.0, 10.0, 20.0, 16.0);
        assert!(close(&p, &[(2.0, 12.0), (18.0, 28.0)]));
    }
}
