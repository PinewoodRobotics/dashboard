use std::f64::consts::PI;

#[cfg(windows)]
pub mod win;

pub const USAGE: &str = "\
usage: touch-inject [options] <step>...
       touch-inject --list-monitors

Injects multi-touch as a synthetic touchscreen (genuine WM_POINTER PT_TOUCH). Must run in the
interactive desktop session; from an SSH session (session 0) injection fails with Access denied.

options:
  --monitor N          coordinates are relative to monitor N's top-left (see --list-monitors)
  --frame-ms N         time between injected frames (default 10)
  --stagger-ms N       gap between fingers landing in one gesture (default 25, minimum 20:
                       Windows drops 3+ contacts that land in the same frame)
  --report-foreground  print the foreground window before the first step and after each step
  --no-dpi             do not opt into per-monitor DPI awareness (coordinates become logical)
  --list-monitors      print each monitor's index, rectangle and DPI, then exit

steps (physical pixels on the virtual screen unless --monitor; durations in ms):
  tap X Y
  hold X Y MS
  drag X0 Y0 X1 Y1 MS
  pan X0 Y0 X1 Y1 SEP MS          two fingers SEP apart horizontally, moving together
  pinch CX CY D0 D1 MS            two fingers on a horizontal line, distance D0 -> D1
  rotate CX CY D DEG0 DEG1 MS     two fingers D apart, angle DEG0 -> DEG1
  multi N CX CY R MS              N fingers on a circle of radius R that turns 90 degrees
  wait MS
";

pub const MIN_STAGGER_MS: u64 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Down,
    Move,
    Up,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    pub id: u32,
    pub x: f64,
    pub y: f64,
    pub phase: Phase,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub at_ms: u64,
    pub contacts: Vec<Contact>,
}

type Path = Box<dyn Fn(f64) -> Vec<(f64, f64)>>;

pub struct Gesture {
    pub name: &'static str,
    pub ms: u64,
    path: Path,
}

pub enum Step {
    Gesture(Gesture),
    Wait(u64),
}

pub struct Options {
    pub steps: Vec<Step>,
    pub frame_ms: u64,
    pub stagger_ms: u64,
    pub monitor: Option<usize>,
    pub report_foreground: bool,
    pub dpi_aware: bool,
    pub list_monitors: bool,
}

impl Gesture {
    pub fn fingers(&self) -> usize {
        (self.path)(0.0).len()
    }

    /// Fingers land one by one `stagger_ms` apart and hold still until the last is down, then
    /// the path plays over `ms` and every finger lifts in one frame. Held contacts are re-sent
    /// every frame because Windows cancels a contact that stops being updated.
    pub fn frames(&self, frame_ms: u64, stagger_ms: u64) -> Vec<Frame> {
        let start = (self.path)(0.0);
        let n = start.len();
        let landed_at = |k: usize| k as u64 * stagger_ms;
        let all_down = landed_at(n.saturating_sub(1));

        let mut times: Vec<u64> = (0..n).map(landed_at).collect();
        times.extend((0..all_down).step_by(frame_ms.max(1) as usize));
        times.sort_unstable();
        times.dedup();

        let mut frames: Vec<Frame> = times
            .into_iter()
            .map(|at_ms| Frame {
                at_ms,
                contacts: (0..n)
                    .filter(|&k| landed_at(k) <= at_ms)
                    .map(|k| {
                        let phase = if landed_at(k) == at_ms { Phase::Down } else { Phase::Move };
                        contact(k, start[k], phase)
                    })
                    .collect(),
            })
            .collect();

        let steps = (self.ms / frame_ms.max(1)).max(2);
        let mut last = start;
        for s in 1..=steps {
            last = (self.path)(s as f64 / steps as f64);
            frames.push(Frame {
                at_ms: all_down + s * frame_ms,
                contacts: last.iter().enumerate().map(|(k, &p)| contact(k, p, Phase::Move)).collect(),
            });
        }
        frames.push(Frame {
            at_ms: all_down + (steps + 1) * frame_ms,
            contacts: last.iter().enumerate().map(|(k, &p)| contact(k, p, Phase::Up)).collect(),
        });
        frames
    }
}

impl Frame {
    pub fn offset(mut self, dx: f64, dy: f64) -> Self {
        for c in &mut self.contacts {
            c.x += dx;
            c.y += dy;
        }
        self
    }
}

impl Options {
    pub fn max_contacts(&self) -> usize {
        self.steps
            .iter()
            .map(|s| match s {
                Step::Gesture(g) => g.fingers(),
                Step::Wait(_) => 0,
            })
            .max()
            .unwrap_or(0)
            .max(1)
    }
}

fn contact(k: usize, (x, y): (f64, f64), phase: Phase) -> Contact {
    Contact { id: k as u32, x, y, phase }
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

fn ease(t: f64) -> f64 {
    0.5 - 0.5 * (PI * t).cos()
}

fn two_on_axis(cx: f64, cy: f64, dist: f64, deg: f64) -> Vec<(f64, f64)> {
    let (s, c) = deg.to_radians().sin_cos();
    let h = dist / 2.0;
    vec![(cx - c * h, cy - s * h), (cx + c * h, cy + s * h)]
}

pub fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut opts = Options {
        steps: Vec::new(),
        frame_ms: 10,
        stagger_ms: 25,
        monitor: None,
        report_foreground: false,
        dpi_aware: true,
        list_monitors: false,
    };
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |flag: &str| -> Result<u64, String> {
            let v = it.next().ok_or_else(|| format!("{flag} needs a value"))?;
            v.parse().map_err(|_| format!("{flag}: not a whole number: {v:?}"))
        };
        match a.as_str() {
            "--frame-ms" => opts.frame_ms = value("--frame-ms")?.max(1),
            "--stagger-ms" => opts.stagger_ms = value("--stagger-ms")?,
            "--monitor" => opts.monitor = Some(value("--monitor")? as usize),
            "--report-foreground" => opts.report_foreground = true,
            "--no-dpi" => opts.dpi_aware = false,
            "--list-monitors" => opts.list_monitors = true,
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}")),
            _ => rest.push(a.clone()),
        }
    }
    if opts.stagger_ms < MIN_STAGGER_MS {
        return Err(format!("--stagger-ms must be at least {MIN_STAGGER_MS}"));
    }
    opts.steps = parse_steps(&rest)?;
    if opts.steps.is_empty() && !opts.list_monitors {
        return Err("no steps".into());
    }
    Ok(opts)
}

fn parse_steps(args: &[String]) -> Result<Vec<Step>, String> {
    let mut steps = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let kw = args[i].as_str();
        let arity = match kw {
            "tap" => 2,
            "hold" => 3,
            "drag" | "pinch" | "multi" => 5,
            "pan" | "rotate" => 6,
            "wait" => 1,
            other => return Err(format!("unknown step {other:?}")),
        };
        let v: Vec<f64> = args
            .get(i + 1..i + 1 + arity)
            .ok_or_else(|| format!("{kw} takes {arity} numbers"))?
            .iter()
            .map(|s| s.parse::<f64>().map_err(|_| format!("{kw}: not a number: {s:?}")))
            .collect::<Result<_, _>>()?;
        let gesture = |name, ms: f64, path: Path| Step::Gesture(Gesture { name, ms: ms as u64, path });
        let step = match kw {
            "tap" => {
                let (x, y) = (v[0], v[1]);
                gesture("tap", 60.0, Box::new(move |_| vec![(x, y)]))
            }
            "hold" => {
                let (x, y) = (v[0], v[1]);
                gesture("hold", v[2], Box::new(move |_| vec![(x, y)]))
            }
            "drag" => {
                let (x0, y0, x1, y1) = (v[0], v[1], v[2], v[3]);
                gesture(
                    "drag",
                    v[4],
                    Box::new(move |t| {
                        let e = ease(t);
                        vec![(lerp(x0, x1, e), lerp(y0, y1, e))]
                    }),
                )
            }
            "pan" => {
                let (x0, y0, x1, y1, sep) = (v[0], v[1], v[2], v[3], v[4]);
                gesture(
                    "pan",
                    v[5],
                    Box::new(move |t| {
                        let e = ease(t);
                        two_on_axis(lerp(x0, x1, e), lerp(y0, y1, e), sep, 0.0)
                    }),
                )
            }
            "pinch" => {
                let (cx, cy, d0, d1) = (v[0], v[1], v[2], v[3]);
                gesture("pinch", v[4], Box::new(move |t| two_on_axis(cx, cy, lerp(d0, d1, ease(t)), 0.0)))
            }
            "rotate" => {
                let (cx, cy, d, a0, a1) = (v[0], v[1], v[2], v[3], v[4]);
                gesture("rotate", v[5], Box::new(move |t| two_on_axis(cx, cy, d, lerp(a0, a1, ease(t)))))
            }
            "multi" => {
                let (n, cx, cy, r) = (v[0] as usize, v[1], v[2], v[3]);
                if n == 0 {
                    return Err("multi needs at least one finger".into());
                }
                gesture(
                    "multi",
                    v[4],
                    Box::new(move |t| {
                        (0..n)
                            .map(|k| {
                                let a = 2.0 * PI * k as f64 / n as f64 + ease(t) * PI / 2.0;
                                (cx + r * a.cos(), cy + r * a.sin())
                            })
                            .collect()
                    }),
                )
            }
            _ => Step::Wait(v[0] as u64),
        };
        steps.push(step);
        i += 1 + arity;
    }
    Ok(steps)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    fn gesture(s: &str) -> Gesture {
        match parse_args(&args(s)).unwrap().steps.remove(0) {
            Step::Gesture(g) => g,
            Step::Wait(_) => panic!("not a gesture"),
        }
    }

    fn downs(frames: &[Frame]) -> Vec<(u64, u32)> {
        frames
            .iter()
            .flat_map(|f| f.contacts.iter().filter(|c| c.phase == Phase::Down).map(|c| (f.at_ms, c.id)))
            .collect()
    }

    #[test]
    fn fingers_land_one_per_stagger() {
        let frames = gesture("multi 4 500 500 100 200").frames(10, 25);
        assert_eq!(downs(&frames), vec![(0, 0), (25, 1), (50, 2), (75, 3)]);
        for f in &frames {
            assert!(f.contacts.iter().filter(|c| c.phase == Phase::Down).count() <= 1);
        }
    }

    #[test]
    fn landed_fingers_are_refreshed_every_frame_until_all_are_down() {
        let frames = gesture("pinch 500 500 100 300 100").frames(10, 25);
        let landing: Vec<_> = frames.iter().take_while(|f| f.at_ms <= 25).map(|f| f.at_ms).collect();
        assert_eq!(landing, vec![0, 10, 20, 25]);
        assert_eq!(frames[1].contacts, vec![contact(0, (450.0, 500.0), Phase::Move)]);
        assert_eq!(frames[3].contacts.len(), 2);
    }

    #[test]
    fn motion_starts_once_all_fingers_are_down_and_ends_with_one_up_frame() {
        let frames = gesture("pinch 500 500 100 300 100").frames(10, 25);
        let up = frames.last().unwrap();
        assert!(up.contacts.iter().all(|c| c.phase == Phase::Up));
        assert_eq!(up.contacts.len(), 2);
        assert_eq!(up.at_ms, 25 + 11 * 10);
        assert_eq!(up.contacts[0].x, 350.0);
        assert_eq!(up.contacts[1].x, 650.0);
        let times: Vec<u64> = frames.iter().map(|f| f.at_ms).collect();
        assert!(times.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn single_finger_lands_at_zero() {
        let frames = gesture("tap 10 20").frames(10, 25);
        assert_eq!(downs(&frames), vec![(0, 0)]);
        assert_eq!(frames.len(), 1 + 6 + 1);
    }

    #[test]
    fn rejects_stagger_below_minimum_and_bad_steps() {
        assert!(parse_args(&args("--stagger-ms 10 tap 1 1")).is_err());
        assert!(parse_args(&args("tap 1")).is_err());
        assert!(parse_args(&args("swipe 1 2")).is_err());
        assert!(parse_args(&args("")).is_err());
        assert!(parse_args(&args("--list-monitors")).is_ok());
    }

    #[test]
    fn options_and_negative_coordinates() {
        let o = parse_args(&args("--monitor 2 --frame-ms 8 tap -100 50 wait 30 multi 3 0 0 50 100")).unwrap();
        assert_eq!(o.monitor, Some(2));
        assert_eq!(o.frame_ms, 8);
        assert_eq!(o.max_contacts(), 3);
        let Step::Gesture(g) = &o.steps[0] else { panic!() };
        assert_eq!(g.frames(8, 25)[0].contacts[0].x, -100.0);
        assert!(matches!(o.steps[1], Step::Wait(30)));
    }
}
