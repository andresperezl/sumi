//! Number formatting and rewriting of `d`, `points`, `transform` and number lists.
//! Every rewriter returns None for input it does not fully understand, so it stays untouched.

/// Rounding grid: `decimals` places.
#[derive(Clone, Copy)]
pub(crate) struct Grid(usize);

impl Grid {
    pub fn new(decimals: usize) -> Self {
        Grid(decimals.min(12))
    }

    fn scale(self) -> f64 {
        10f64.powi(self.0 as i32)
    }

    /// Grid index of `v`; None when too large to be exact.
    fn index(self, v: f64) -> Option<i64> {
        let k = (v * self.scale()).round();
        (k.abs() < 9e15).then_some(k as i64)
    }

    fn print(self, k: i64) -> String {
        trim_zeros(&format!("{:.*}", self.0, k as f64 / self.scale()))
    }

    pub fn fmt(self, v: f64) -> Option<String> {
        self.index(v).map(|k| self.print(k))
    }
}

/// `1.500` -> `1.5`, `-0.0` -> `0`.
pub(crate) fn trim_zeros(s: &str) -> String {
    let t = if s.contains('.') && !s.contains(['e', 'E']) {
        s.trim_end_matches('0').trim_end_matches('.')
    } else {
        s
    };
    if t == "-0" { "0".into() } else { t.to_string() }
}

/// `v` with `digits` significant digits, for factors whose error scales with what they multiply.
pub(crate) fn sig(v: f64, digits: usize) -> Option<String> {
    if !v.is_finite() {
        return None;
    }
    // sin(pi) and friends
    if v.abs() < 1e-12 {
        return Some("0".into());
    }
    let r: f64 = format!("{:.*e}", digits.clamp(1, 17) - 1, v).parse().ok()?;
    Some(format!("{r}"))
}

fn drop_leading_zero(s: &str) -> String {
    if let Some(r) = s.strip_prefix("0.") {
        format!(".{r}")
    } else if let Some(r) = s.strip_prefix("-0.") {
        format!("-.{r}")
    } else {
        s.to_string()
    }
}

/// Appends numbers with the fewest separators the grammar allows.
#[derive(Default)]
struct Out {
    s: String,
    /// The last thing written is a number; true inside when it has a '.'.
    number: Option<bool>,
}

impl Out {
    fn command(&mut self, c: char) {
        self.s.push(c);
        self.number = None;
    }
    fn num(&mut self, n: &str) {
        let n = drop_leading_zero(n);
        if let Some(dotted) = self.number
            && !(n.starts_with('-') || (dotted && n.starts_with('.')))
        {
            self.s.push(' ');
        }
        self.number = Some(n.contains('.'));
        self.s.push_str(&n);
    }
}

struct Scan<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Scan<'a> {
    fn new(s: &'a str) -> Self {
        Scan {
            b: s.as_bytes(),
            i: 0,
        }
    }
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }
    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r' | 0x0c)) {
            self.i += 1;
        }
    }
    /// Whitespace with at most one comma; true when there was a comma.
    fn sep(&mut self) -> bool {
        self.ws();
        let comma = self.peek() == Some(b',');
        if comma {
            self.i += 1;
            self.ws();
        }
        comma
    }
    fn digits(&mut self) -> usize {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.i += 1;
        }
        self.i - start
    }
    fn number(&mut self) -> Option<f64> {
        let start = self.i;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.i += 1;
        }
        let mut n = self.digits();
        if self.peek() == Some(b'.') {
            self.i += 1;
            n += self.digits();
        }
        if n == 0 {
            self.i = start;
            return None;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            let mark = self.i;
            self.i += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if self.digits() == 0 {
                self.i = mark;
            }
        }
        std::str::from_utf8(&self.b[start..self.i])
            .ok()?
            .parse()
            .ok()
            .filter(|v: &f64| v.is_finite())
    }
    fn done(&self) -> bool {
        self.i >= self.b.len()
    }
}

/// A comma/space separated list of plain numbers.
pub(crate) fn numbers(s: &str) -> Option<Vec<f64>> {
    let mut p = Scan::new(s);
    let mut out = Vec::new();
    p.ws();
    while !p.done() {
        out.push(p.number()?);
        if p.sep() && p.done() {
            return None;
        }
    }
    Some(out)
}

struct Seg {
    cmd: u8,
    args: Vec<f64>,
}

fn parse_path(d: &str) -> Option<Vec<Seg>> {
    let mut p = Scan::new(d);
    let mut out: Vec<Seg> = Vec::new();
    p.ws();
    while let Some(c) = p.peek() {
        let arity = match c.to_ascii_lowercase() {
            b'm' | b'l' | b't' => 2,
            b'h' | b'v' => 1,
            b'c' => 6,
            b's' | b'q' => 4,
            b'a' => 7,
            b'z' => 0,
            _ => return None,
        };
        if out.is_empty() && !c.eq_ignore_ascii_case(&b'm') {
            return None;
        }
        p.i += 1;
        p.ws();
        if arity == 0 {
            out.push(Seg {
                cmd: c,
                args: vec![],
            });
            continue;
        }
        let mut cmd = c;
        loop {
            let mut args = Vec::with_capacity(arity);
            for i in 0..arity {
                if i > 0 {
                    p.sep();
                }
                if arity == 7 && (i == 3 || i == 4) {
                    args.push(match p.peek()? {
                        b'0' => 0.0,
                        b'1' => 1.0,
                        _ => return None,
                    });
                    p.i += 1;
                } else {
                    let v = p.number()?;
                    if arity == 7 && i < 2 && v < 0.0 {
                        return None;
                    }
                    args.push(v);
                }
            }
            out.push(Seg { cmd, args });
            // pairs after a moveto are linetos
            cmd = match cmd {
                b'm' => b'l',
                b'M' => b'L',
                c => c,
            };
            let comma = p.sep();
            match p.peek() {
                Some(n) if n.is_ascii_digit() || matches!(n, b'+' | b'-' | b'.') => {}
                _ if comma => return None,
                _ => break,
            }
        }
    }
    Some(out)
}

/// How far an arc's chord is from fitting its ellipse: >= 1 means the radii get scaled up.
fn arc_lambda(rx: f64, ry: f64, phi: f64, dx: f64, dy: f64) -> f64 {
    let (s, c) = phi.to_radians().sin_cos();
    let x = (c * dx + s * dy) / 2.0;
    let y = (-s * dx + c * dy) / 2.0;
    (x / rx).powi(2) + (y / ry).powi(2)
}

/// Distance from the chord to the centre, which decides where a near half turn bulges.
fn arc_height(rx: f64, ry: f64, lambda: f64) -> f64 {
    rx.min(ry) * (1.0 - lambda).max(0.0).sqrt()
}

/// Round path data, on a finer grid when an arc would not survive `grid`.
pub(crate) fn path(d: &str, grid: Grid, digits: usize) -> Option<String> {
    let segs = parse_path(d)?;
    write_path(&segs, grid, digits, true)
        .or_else(|| write_path(&segs, Grid::new(grid.0 + 3), digits, false))
}

/// Every point is rounded from its exact absolute position, and relative
/// commands are written as differences of rounded points, so error never accumulates.
fn write_path(segs: &[Seg], grid: Grid, digits: usize, strict: bool) -> Option<String> {
    let mut out = Out::default();
    // exact and rounded current point and subpath start
    let (mut cur, mut start) = ([0.0f64; 2], [0.0f64; 2]);
    let (mut rcur, mut rstart) = ([0i64; 2], [0i64; 2]);
    let mut implied = 0u8;
    for seg in segs {
        let cmd = seg.cmd;
        let low = cmd.to_ascii_lowercase();
        let rel = cmd == low;
        if low == b'z' {
            out.command(cmd as char);
            cur = start;
            rcur = rstart;
            implied = 0;
            continue;
        }
        if cmd != implied {
            out.command(cmd as char);
        }
        implied = match cmd {
            b'm' => b'l',
            b'M' => b'L',
            c => c,
        };
        let base = if rel { cur } else { [0.0; 2] };
        let rbase = if rel { rcur } else { [0; 2] };
        let a = &seg.args;
        let (mut end, mut rend) = (cur, rcur);
        match low {
            b'h' | b'v' => {
                let axis = usize::from(low == b'v');
                end[axis] = base[axis] + a[0];
                rend[axis] = grid.index(end[axis])?;
                out.num(&grid.print(rend[axis] - rbase[axis]));
            }
            b'a' => {
                end = [base[0] + a[5], base[1] + a[6]];
                rend = [grid.index(end[0])?, grid.index(end[1])?];
                // coinciding ends would delete the arc
                if rend == rcur && end != cur {
                    return None;
                }
                let phi = sig(a[2], digits)?;
                let turn: f64 = phi.parse().ok()?;
                let chord = [end[0] - cur[0], end[1] - cur[1]];
                // near a half turn the centre is very sensitive to the radii
                let fine = Grid::new(grid.0 + 3);
                let (mut rx, mut ry) = (fine.index(a[0])?, fine.index(a[1])?);
                if (rx == 0 && a[0] != 0.0) || (ry == 0 && a[1] != 0.0) {
                    return None;
                }
                let unit = grid.scale();
                let (dx, dy) = (
                    (rend[0] - rcur[0]) as f64 / unit,
                    (rend[1] - rcur[1]) as f64 / unit,
                );
                let u = fine.scale();
                let exact = arc_lambda(a[0], a[1], turn, chord[0], chord[1]);
                let rounded = arc_lambda(rx as f64 / u, ry as f64 / u, turn, dx, dy);
                if exact > 1.0 - 1e-6 {
                    // a half turn must stay one: radii short of the chord get scaled up
                    if rounded < 1.0 {
                        rx = (rx as f64 * rounded.sqrt()).floor() as i64;
                        ry = (ry as f64 * rounded.sqrt()).floor() as i64;
                    }
                } else if strict {
                    let moved = arc_height(rx as f64 / u, ry as f64 / u, rounded)
                        - arc_height(a[0], a[1], exact);
                    if moved.abs() > 0.25 / unit {
                        return None;
                    }
                }
                out.num(&fine.print(rx));
                out.num(&fine.print(ry));
                out.num(&phi);
                for flag in [a[3], a[4]] {
                    out.num(if flag == 0.0 { "0" } else { "1" });
                }
                // a flag followed by a sign is legal but trips some parsers
                out.s.push(' ');
                out.number = None;
                out.num(&grid.print(rend[0] - rbase[0]));
                out.num(&grid.print(rend[1] - rbase[1]));
            }
            _ => {
                for pair in a.chunks(2) {
                    end = [base[0] + pair[0], base[1] + pair[1]];
                    rend = [grid.index(end[0])?, grid.index(end[1])?];
                    out.num(&grid.print(rend[0] - rbase[0]));
                    out.num(&grid.print(rend[1] - rbase[1]));
                }
            }
        }
        cur = end;
        rcur = rend;
        if low == b'm' {
            start = cur;
            rstart = rcur;
        }
    }
    Some(out.s)
}

pub(crate) fn points(s: &str, grid: Grid) -> Option<String> {
    let v = numbers(s)?;
    if v.len() % 2 != 0 {
        return None;
    }
    let mut out = Out::default();
    for n in v {
        out.num(&grid.fmt(n)?);
    }
    Some(out.s)
}

pub(crate) struct Func {
    name: &'static str,
    args: Vec<f64>,
}

pub(crate) fn parse_transform(s: &str) -> Option<Vec<Func>> {
    let mut p = Scan::new(s);
    let mut out = Vec::new();
    p.ws();
    while !p.done() {
        let begin = p.i;
        while p.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            p.i += 1;
        }
        let (name, arity): (&str, &[usize]) = match &s[begin..p.i] {
            "matrix" => ("matrix", &[6]),
            "translate" => ("translate", &[1, 2]),
            "scale" => ("scale", &[1, 2]),
            "rotate" => ("rotate", &[1, 3]),
            "skewX" => ("skewX", &[1]),
            "skewY" => ("skewY", &[1]),
            _ => return None,
        };
        p.ws();
        if p.peek() != Some(b'(') {
            return None;
        }
        p.i += 1;
        p.ws();
        let mut args = Vec::new();
        while p.peek() != Some(b')') {
            args.push(p.number()?);
            if p.sep() && p.peek() == Some(b')') {
                return None;
            }
        }
        p.i += 1;
        if !arity.contains(&args.len()) {
            return None;
        }
        out.push(Func { name, args });
        p.sep();
    }
    Some(out)
}

/// The list as one matrix `a b c d e f`.
pub(crate) fn matrix(list: &[Func]) -> [f64; 6] {
    list.iter().fold([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], |m, f| {
        let a = &f.args;
        let second = a.get(1).copied();
        let n = match f.name {
            "matrix" => [a[0], a[1], a[2], a[3], a[4], a[5]],
            "translate" => [1.0, 0.0, 0.0, 1.0, a[0], second.unwrap_or(0.0)],
            "scale" => [a[0], 0.0, 0.0, second.unwrap_or(a[0]), 0.0, 0.0],
            "skewX" => [1.0, 0.0, a[0].to_radians().tan(), 1.0, 0.0, 0.0],
            "skewY" => [1.0, a[0].to_radians().tan(), 0.0, 1.0, 0.0, 0.0],
            _ => {
                let (s, c) = a[0].to_radians().sin_cos();
                let (x, y) = (second.unwrap_or(0.0), a.get(2).copied().unwrap_or(0.0));
                [c, s, -s, c, x - c * x + s * y, y - s * x - c * y]
            }
        };
        [
            m[0] * n[0] + m[2] * n[1],
            m[1] * n[0] + m[3] * n[1],
            m[0] * n[2] + m[2] * n[3],
            m[1] * n[2] + m[3] * n[3],
            m[0] * n[4] + m[2] * n[5] + m[4],
            m[1] * n[4] + m[3] * n[5] + m[5],
        ]
    })
}

/// The largest factor by which the list stretches a length.
pub(crate) fn stretch(list: &[Func]) -> f64 {
    let mut s = 1.0;
    for f in list {
        let a = &f.args;
        let m = match f.name {
            "matrix" => [a[0], a[1], a[2], a[3]],
            "scale" => [a[0], 0.0, 0.0, *a.get(1).unwrap_or(&a[0])],
            "skewX" => [1.0, 0.0, a[0].to_radians().tan(), 1.0],
            "skewY" => [1.0, a[0].to_radians().tan(), 0.0, 1.0],
            _ => continue,
        };
        // largest singular value of the 2x2 part
        let q = m.iter().map(|v| v * v).sum::<f64>();
        let det = m[0] * m[3] - m[1] * m[2];
        s *= ((q + (q * q - 4.0 * det * det).max(0.0).sqrt()) / 2.0).sqrt();
    }
    s
}

/// Translations are positions (`grid`); everything else keeps significant digits.
pub(crate) fn transform(list: &[Func], grid: Grid, digits: usize) -> Option<String> {
    let mut out = Out::default();
    for f in list {
        out.s.push_str(f.name);
        out.command('(');
        for (i, v) in f.args.iter().enumerate() {
            // `scale(1-1)` is legal but reads as a mistake and trips simple parsers
            if i > 0 {
                out.s.push(' ');
                out.number = None;
            }
            let position = match f.name {
                "translate" => true,
                "matrix" => i >= 4,
                "rotate" => i >= 1,
                _ => false,
            };
            out.num(&if position {
                grid.fmt(*v)?
            } else {
                sig(*v, digits)?
            });
        }
        out.command(')');
    }
    Some(out.s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(d: &str, decimals: usize) -> Option<String> {
        path(d, Grid::new(decimals), decimals + 4)
    }

    #[test]
    fn numbers_are_compact() {
        let g = Grid::new(3);
        assert_eq!(g.fmt(1.5000).unwrap(), "1.5");
        assert_eq!(g.fmt(-0.00001).unwrap(), "0");
        assert_eq!(g.fmt(2.0).unwrap(), "2");
        assert_eq!(g.fmt(100.0).unwrap(), "100");
        assert_eq!(Grid::new(0).fmt(10.0).unwrap(), "10");
        assert_eq!(g.fmt(1.23456789).unwrap(), "1.235");
        assert!(g.fmt(1e30).is_none());
        assert_eq!(sig(0.56789012345, 7).unwrap(), "0.5678901");
        assert_eq!(sig(0.000012345678, 4).unwrap(), "0.00001235");
        assert_eq!(sig(6e-17, 7).unwrap(), "0");
        assert_eq!(sig(1234567.891, 4).unwrap(), "1235000");
        assert_eq!(trim_zeros("10.500"), "10.5");
        assert_eq!(trim_zeros("100"), "100");
        assert_eq!(trim_zeros("-0.0"), "0");
    }

    #[test]
    fn path_separators_and_implicit_commands() {
        assert_eq!(
            p("M 10.000000, 20 L 0.5 -0.5 L 0.25,0.75", 3).unwrap(),
            "M10 20 .5-.5.25.75"
        );
        // a repeated moveto must keep its letter, or it becomes a lineto
        assert_eq!(p("M0 0M1 1m1 1m2 2", 3).unwrap(), "M0 0M1 1m1 1m2 2");
        assert_eq!(p("M0 0 1 1 2 2z", 3).unwrap(), "M0 0 1 1 2 2z");
        assert_eq!(p("M1e1 1E-1 2.5.5", 3).unwrap(), "M10 .1 2.5.5");
        assert_eq!(p("", 3).unwrap(), "");
    }

    #[test]
    fn arc_flags_without_separators() {
        assert_eq!(p("M0 0a1 1 0 01.5.5", 3).unwrap(), "M0 0a1 1 0 0 1 .5.5");
        assert_eq!(
            p("M0 0A5,5,0,1,0,10,0 5 5 0 0010-10", 3).unwrap(),
            "M0 0A5 5 0 1 0 10 0 5 5 0 0 0 10-10"
        );
        assert!(p("M0 0a1 1 0 2 1 1 1", 3).is_none());
    }

    #[test]
    fn half_turn_arcs_still_reach_their_ends() {
        // half turns written with more radius than the rounded chord needs keep reaching it
        let out = p("M0 0A5.0004 5.0004 0 0 1 9.9996 0", 0);
        assert_eq!(out.unwrap(), "M0 0A5 5 0 0 1 10 0");
        let out = p("M0.4 0A5.6 5.6 0 0 1 11.6 0", 0).unwrap();
        assert_eq!(out, "M0 0A5.6 5.6 0 0 1 12 0");
        // an almost closed circle must not collapse to nothing
        assert_eq!(
            p("M0 0a10 10 0 1 1 -0.0001 0", 3).unwrap(),
            "M0 0a10 10 0 1 1 -.0001 0"
        );
        // a centre that rounding would move keeps the path on a finer grid
        let near = "M499.9996 130A40 40 0 1 1 420 130";
        assert_eq!(p(near, 3).unwrap(), near);
    }

    #[test]
    fn malformed_paths_are_refused() {
        for d in [
            "L1 1",
            "M1",
            "M1 1 L",
            "M1 1,",
            "M,1 1",
            "M1,,1",
            "M1 1 X2 2",
            "M1 1 2",
            "M0 0 z 1 1",
            "M0 0 a-1 1 0 0 1 2 2",
            "M0 0 C1 1 2 2",
            "M 1 . 2",
        ] {
            assert!(p(d, 3).is_none(), "{d}");
        }
    }

    #[test]
    fn relative_rounding_does_not_drift() {
        let mut d = String::from("M0 0");
        for _ in 0..1000 {
            d.push_str("l0.0004 0.0004h0.0004v0.0004c0 0 0 0 0.0004 0");
        }
        let out = p(&d, 3).unwrap();
        let end = |d: &str| {
            let (mut x, mut y) = (0.0, 0.0);
            for s in parse_path(d).unwrap() {
                match s.cmd {
                    b'h' => x += s.args[0],
                    b'v' => y += s.args[0],
                    _ => {
                        x += s.args[s.args.len() - 2];
                        y += s.args[s.args.len() - 1];
                    }
                }
            }
            (x, y)
        };
        let (a, b) = (end(&d), end(&out));
        assert!(
            (a.0 - b.0).abs() <= 0.0005 && (a.1 - b.1).abs() <= 0.0005,
            "{a:?} {b:?}"
        );
        assert_eq!(p(&out, 3).unwrap(), out);
    }

    #[test]
    fn close_returns_to_the_subpath_start() {
        let out = p("m1.0004 1l1 0zl1 1", 3).unwrap();
        assert_eq!(out, "m1 1 1 0zl1 1");
        assert_eq!(p(&out, 3).unwrap(), out);
    }

    #[test]
    fn transforms_and_points() {
        let t = |s: &str| transform(&parse_transform(s).unwrap(), Grid::new(3), 7).unwrap();
        assert_eq!(
            t("matrix(0.000123456789, 0, -0.5, 1.0, 10.123456, -3)"),
            "matrix(.0001234568 0 -.5 1 10.123 -3)"
        );
        assert_eq!(
            t("translate(1.00000, 2) rotate(45.000000 3 4),scale(.5)"),
            "translate(1 2)rotate(45 3 4)scale(.5)"
        );
        for bad in [
            "translate(1",
            "foo(1)",
            "scale(1,2,3)",
            "matrix(1 2 3)",
            "scale(1,)",
        ] {
            assert!(parse_transform(bad).is_none(), "{bad}");
        }
        assert!((stretch(&parse_transform("scale(0.5) scale(2 10)").unwrap()) - 5.0).abs() < 1e-9);
        assert!(
            (stretch(&parse_transform("rotate(30) matrix(0 3 -3 0 0 0)").unwrap()) - 3.0).abs()
                < 1e-9
        );
        assert_eq!(
            points("0,0 10.00000,-5 1.5 .25", Grid::new(3)).unwrap(),
            "0 0 10-5 1.5.25"
        );
        assert!(points("1 2 3", Grid::new(3)).is_none());
        assert!(points("1 2 3px 4", Grid::new(3)).is_none());
    }
}
