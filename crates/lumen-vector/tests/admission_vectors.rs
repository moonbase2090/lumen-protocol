//! Runs the language-neutral admission vectors in
//! `conformance/vectors/vector-admission.txt` against [`admit`].
//!
//! The file states each expected outcome, worked out from the spec's counting
//! rules; nothing here computes an expectation. See the file's header for the
//! format.

use lumen_vector::admission::{Limits, Refused, admit};
use lumen_vector::list::{Angle, TURN};
use lumen_vector::sparse::Sparse;
use lumen_vector::{
    Cap, DisplayList, FillRule, Fx, Gradient, Join, Op, Paint, Path, Point, Rgba8, Size, Stop,
    StrokeStyle,
};

type Res<T> = Result<T, String>;

const FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../conformance/vectors/vector-admission.txt"
);

fn kind(r: &Result<lumen_vector::admission::Admitted, Refused>) -> &'static str {
    match r {
        Ok(_) => "ok",
        Err(Refused::TooManyOps) => "too_many_ops",
        Err(Refused::TooManyElements) => "too_many_elements",
        Err(Refused::OpTooComplex) => "op_too_complex",
        Err(Refused::TooManySegments) => "too_many_segments",
        Err(Refused::OverWork) => "over_work",
        Err(Refused::OverMemory) => "over_memory",
        Err(Refused::ProducerBusy) => "producer_busy",
        Err(Refused::Overflow) => "overflow",
    }
}

fn num<T: std::str::FromStr>(s: &str) -> Res<T> {
    s.parse().map_err(|_| format!("not a number: {s}"))
}

fn nums(s: &str, n: usize) -> Res<Vec<i32>> {
    let v: Vec<i32> = s.split(',').map(num).collect::<Res<_>>()?;
    if v.len() == n {
        Ok(v)
    } else {
        Err(format!("want {n} numbers: {s}"))
    }
}

fn solid() -> Paint {
    Paint::Solid(Rgba8::new(200, 40, 40, 255))
}

fn fill(path: Path, paint: Paint) -> Op {
    Op::Fill {
        path,
        rule: FillRule::NonZero,
        paint,
    }
}

/// The `i`-th point of a polyline, inside the square 0..63.
fn inside(i: u32) -> Point {
    let i = i32::try_from(i % 4096).unwrap_or(0);
    Point::px(i % 64, (i * 7) % 64)
}

fn rect(path: &mut Path, v: &[i32]) {
    path.rect(
        Fx::from_px(v[0]),
        Fx::from_px(v[1]),
        Fx::from_px(v[2]),
        Fx::from_px(v[3]),
    );
}

/// A stroke of `path` from `WIDTH,JOIN,CAP,MITER` (raw units for the numbers).
fn stroke(path: Path, args: &[&str]) -> Res<Op> {
    let [w, join, cap, miter] = args else {
        return Err(format!("want width,join,cap,miter: {args:?}"));
    };
    let join = match *join {
        "miter" => Join::Miter,
        "round" => Join::Round,
        "bevel" => Join::Bevel,
        _ => return Err(format!("unknown join: {join}")),
    };
    let cap = match *cap {
        "butt" => Cap::Butt,
        "round" => Cap::Round,
        "square" => Cap::Square,
        _ => return Err(format!("unknown cap: {cap}")),
    };
    let style = StrokeStyle::new(Fx::from_raw(num(w)?), join, Fx::from_raw(num(miter)?), cap)
        .map_err(|e| format!("{e:?}"))?;
    Ok(Op::Stroke {
        path,
        style,
        paint: solid(),
    })
}

fn shape(s: &str) -> Res<Op> {
    let (name, args) = s.split_once(':').ok_or(format!("no shape: {s}"))?;
    let mut path = Path::new();
    match name {
        "rect" => {
            rect(&mut path, &nums(args, 4)?);
            Ok(fill(path, solid()))
        }
        "grect" => {
            let v = nums(args, 5)?;
            rect(&mut path, &v);
            let n = usize::try_from(v[4]).map_err(|_| "stops".to_string())?;
            let stops: Vec<Stop> = (0..n)
                .map(|i| Stop {
                    offset: u16::try_from(i * 1000).unwrap_or(u16::MAX),
                    color: Rgba8::new(0, 0, 255, 255),
                })
                .collect();
            let g = Gradient::new(Point::px(10, 0), Point::px(20, 0), &stops)
                .map_err(|e| format!("{e:?}"))?;
            Ok(fill(path, Paint::Linear(g)))
        }
        "poly" => {
            let n: u32 = num(args)?;
            path.move_to(inside(0));
            for i in 1..n {
                path.line_to(inside(i));
            }
            Ok(fill(path, solid()))
        }
        "curvy" => {
            let v = nums(args, 2)?;
            let start = Point::px(1, 1);
            path.move_to(start);
            for _ in 0..v[0] {
                path.quad_to(Point::px(600_000, 1), start);
            }
            for i in 0..v[1] {
                path.line_to(inside(u32::try_from(i).unwrap_or(0) + 1));
            }
            Ok(fill(path, solid()))
        }
        "rects" => {
            let k: u32 = num(args)?;
            for _ in 0..k {
                rect(&mut path, &[0, 0, 1, 1]);
            }
            Ok(fill(path, solid()))
        }
        "arcs" => {
            let k: u32 = num(args)?;
            for _ in 0..k {
                path.arc(
                    Point::px(8, 8),
                    Fx::ZERO,
                    Angle::from_units(0),
                    Angle::from_units(TURN),
                    false,
                );
            }
            Ok(fill(path, solid()))
        }
        "sline" => {
            let parts: Vec<&str> = args.split(',').collect();
            if parts.len() != 8 {
                return Err(format!("want 8 fields: {s}"));
            }
            let p: Vec<i32> = parts[..4].iter().map(|v| num(v)).collect::<Res<_>>()?;
            path.move_to(Point::px(p[0], p[1]));
            path.line_to(Point::px(p[2], p[3]));
            stroke(path, &parts[4..])
        }
        "spoly" | "sclosed" => {
            let parts: Vec<&str> = args.split(',').collect();
            if parts.len() != 5 {
                return Err(format!("want 5 fields: {s}"));
            }
            let n: u32 = num(parts[0])?;
            path.move_to(inside(0));
            for i in 1..n {
                path.line_to(inside(i));
            }
            if name == "sclosed" {
                path.close();
            }
            stroke(path, &parts[1..])
        }
        _ => Err(format!("unknown shape: {s}")),
    }
}

struct Vector {
    name: String,
    expect: String,
    list: DisplayList,
    limits: Limits,
}

fn parse(line: &str) -> Res<Vector> {
    let mut words = line.split_whitespace();
    let name = words.next().ok_or("no name")?.to_string();
    let expect = words.next().ok_or("no expect")?.to_string();
    let block = words.next().ok_or("no block")?;
    let (w, h) = block.split_once('x').ok_or(format!("bad block: {block}"))?;
    let size = Size::new(num(w)?, num(h)?).map_err(|e| format!("{e}"))?;
    let mut limits = Limits::proposed();
    let mut ops = Vec::new();
    for word in words {
        if let Some((key, value)) = word.split_once('=') {
            let v: u64 = num(value)?;
            match key {
                "max_ops" => limits.max_ops = v,
                "max_elements" => limits.max_elements = v,
                "max_op_segments" => limits.max_op_segments = v,
                "max_segments" => limits.max_segments = v,
                "max_work" => limits.max_work = v,
                "max_bytes" => limits.max_bytes = v,
                _ => return Err(format!("unknown limit: {key}")),
            }
        } else {
            let (count, s) = word.split_once('*').ok_or(format!("no count: {word}"))?;
            let count: usize = num(count)?;
            let op = shape(s)?;
            ops.extend(std::iter::repeat_n(op, count));
        }
    }
    Ok(Vector {
        name,
        expect,
        list: DisplayList::new(size, ops),
        limits,
    })
}

fn vectors() -> Res<Vec<Vector>> {
    let text = std::fs::read_to_string(FILE).map_err(|e| format!("{FILE}: {e}"))?;
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| parse(l).map_err(|e| format!("{l}: {e}")))
        .collect()
}

#[test]
fn every_admission_vector_gives_its_expected_outcome() -> Res<()> {
    let all = vectors()?;
    let mut wrong = Vec::new();
    for v in &all {
        let got = kind(&admit(&v.list, &Sparse::new(), &v.limits));
        if got != v.expect {
            wrong.push(format!("{}: expected {}, got {got}", v.name, v.expect));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}

#[test]
fn the_vectors_cover_admission_and_every_refusal_kind() -> Res<()> {
    let all = vectors()?;
    for kind in [
        "ok",
        "too_many_ops",
        "too_many_elements",
        "op_too_complex",
        "too_many_segments",
        "over_work",
        "over_memory",
    ] {
        if !all.iter().any(|v| v.expect == kind) {
            return Err(format!("no vector expects {kind}"));
        }
    }
    if !all.iter().any(|v| v.name.starts_with("stroke-")) {
        return Err("no stroke vectors".to_string());
    }
    if all.len() < 50 {
        return Err(format!("only {} vectors", all.len()));
    }
    Ok(())
}
