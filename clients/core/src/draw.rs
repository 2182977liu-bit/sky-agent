//! 屏幕绘制（协议 `x-draw`）。
//!
//! brain 把形状、墨迹和答案卡当作普通 `computer.commands` 行发过来；声明了
//! `draw` 能力的客户端要把它画出来，回 `observed.via = "overlay"`，**永远不投递
//! 输入**（Guide 模式也画）。坐标是帧像素，`#N` 由会话查元素表换成矩形后再交给
//! [`Drawer`]。
//!
//! 上游 Windows/Linux 客户端没有这一层（协议里标 TODO）。这里只做解析和接缝，
//! 真正怎么画由客户端（app-tauri 的覆盖层）决定。

use crate::lines::int;
use crate::plan::Mapping;
use crate::protocol::brain::InkDraw;

/// 一条绘制行，元素引用尚未解析。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DrawLine {
    pub verb: String,
    /// 帧像素，按行的顺序。
    pub numbers: Vec<i64>,
    /// `#N`：跟着元素走。
    pub element: Option<u32>,
    /// label / card / text / answer 的文字。
    pub text: Option<String>,
    /// `@id`：同 id 替换；`erase @id` 的目标。
    pub id: Option<String>,
    pub color: Option<String>,
    pub keep: bool,
    pub width: Option<u32>,
    pub straight: bool,
}

/// 元素引用已解析好的绘制项，交给 [`Drawer`]。
#[derive(Debug, Clone, PartialEq)]
pub struct DrawItem {
    pub verb: String,
    /// 帧像素坐标。
    pub numbers: Vec<i64>,
    /// 行里写的是 `#N` 时，元素的矩形 `[x, y, w, h]`（帧像素）。
    pub rect: Option<[i64; 4]>,
    pub text: Option<String>,
    pub id: Option<String>,
    pub color: Option<String>,
    pub keep: bool,
    pub width: Option<u32>,
    pub straight: bool,
}

/// 客户端的绘制层。坐标一律是帧像素，用 `map` 换算成全局点。
pub trait Drawer {
    /// 画一项。超限时返回 `draw_limit`，用户关掉绘制时返回 `draw_paused`。
    fn draw(&mut self, item: &DrawItem, map: &Mapping) -> Result<(), String>;
    /// 删掉一项（`erase @id`）。
    fn erase(&mut self, id: &str) -> Result<(), String>;
    /// 清空全部绘制。
    fn clear(&mut self) -> Result<(), String>;
    /// brain 的 `ink.draw`（Live 模式与 `inspect` 用），`map` 是最近一帧的映射。
    fn ink(&mut self, _ink: &InkDraw, _map: Option<Mapping>) -> Result<(), String> {
        Ok(())
    }
}

pub const DRAW_VERBS: [&str; 16] = [
    "box", "highlight", "circle", "ellipse", "line", "arrow", "stroke", "step", "label", "card", "text", "pen",
    "marker", "erase", "clear", "answer",
];

const COLOR_NAMES: [&str; 16] = [
    "red", "orange", "yellow", "green", "mint", "teal", "cyan", "blue", "indigo", "purple", "pink", "brown",
    "gray", "white", "black", "grey",
];

const MAX_LABEL_CHARS: usize = 120;
const MAX_CARD_CHARS: usize = 600;
const MAX_ANSWER_CHARS: usize = 4_000;
const MAX_STROKE_POINTS: usize = 48;
const MAX_INK_MOVES: usize = 64;

/// 不是绘制行时返回 `None`，是绘制行但写错了返回 `Some(Err(..))`。
pub fn parse(verb: &str, rest: &str) -> Option<Result<DrawLine, String>> {
    if !DRAW_VERBS.contains(&verb) {
        return None;
    }
    Some(parse_inner(verb, rest))
}

/// 按引号切分：`(内容, 是否带引号)`。转义与 `lines::unquote` 一致。
fn split(rest: &str) -> Result<Vec<(String, bool)>, String> {
    let mut out = Vec::new();
    let mut chars = rest.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() || c == ',' {
            chars.next();
            continue;
        }
        if c == '"' || c == '\'' {
            let quote = c;
            chars.next();
            let mut s = String::new();
            let mut closed = false;
            while let Some(c) = chars.next() {
                if c == '\\' {
                    match chars.next() {
                        Some('n') => s.push('\n'),
                        Some('t') => s.push('\t'),
                        Some(c @ ('"' | '\'' | '\\')) => s.push(c),
                        Some(c) => {
                            s.push('\\');
                            s.push(c);
                        }
                        None => s.push('\\'),
                    }
                } else if c == quote {
                    closed = true;
                    break;
                } else {
                    s.push(c);
                }
            }
            if !closed {
                return Err("unterminated string".into());
            }
            out.push((s, true));
        } else {
            let mut s = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() || c == ',' {
                    break;
                }
                s.push(c);
                chars.next();
            }
            out.push((s, false));
        }
    }
    Ok(out)
}

fn parse_inner(verb: &str, rest: &str) -> Result<DrawLine, String> {
    let mut d = DrawLine {
        verb: verb.to_string(),
        ..Default::default()
    };
    for (tok, quoted) in split(rest)? {
        if quoted {
            if d.text.is_some() {
                return Err("two texts on one draw line".into());
            }
            d.text = Some(tok);
            continue;
        }
        if let Some(id) = tok.strip_prefix('@') {
            let ok = (1..=24).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
            if !ok {
                return Err("bad drawing id".into());
            }
            d.id = Some(id.to_string());
            continue;
        }
        if let Some(n) = tok.strip_prefix('#') {
            if d.element.is_some() {
                return Err("two elements on one draw line".into());
            }
            d.element = Some(n.parse::<u32>().map_err(|_| "bad element id".to_string())?);
            continue;
        }
        if let Some((k, v)) = tok.split_once('=') {
            match k {
                "color" => d.color = Some(v.to_string()),
                "width" => {
                    let w: u32 = v.parse().map_err(|_| "bad width".to_string())?;
                    if !(1..=24).contains(&w) {
                        return Err("width is 1..24".into());
                    }
                    d.width = Some(w);
                }
                // v1 不做逐点动画，也不画图标：接受但不解释。
                "speed" | "icon" => {}
                _ => return Err(format!("unknown draw option {k}")),
            }
            continue;
        }
        match tok.as_str() {
            "keep" => {
                d.keep = true;
                continue;
            }
            "straight" => {
                d.straight = true;
                continue;
            }
            _ => {}
        }
        if COLOR_NAMES.contains(&tok.to_ascii_lowercase().as_str()) {
            d.color = Some(tok.to_ascii_lowercase());
            continue;
        }
        d.numbers.push(int(Some(tok.as_str()))?);
    }
    check(&d)?;
    Ok(d)
}

fn check(d: &DrawLine) -> Result<(), String> {
    let n = d.numbers.len();
    let el = d.element.is_some();
    let text = d.text.as_deref();
    let ok = match d.verb.as_str() {
        "box" | "highlight" | "ellipse" => (el && n == 0) || (!el && n == 4),
        "circle" => (el && n == 0) || (!el && n == 3),
        "line" => !el && n == 4,
        "arrow" => (el && n == 0) || (!el && n == 4),
        "stroke" => !el && n % 2 == 0 && (2..=MAX_STROKE_POINTS * 2).contains(&n),
        "step" => (el && n == 1) || (!el && n == 3),
        "label" | "card" => text.is_some() && ((el && n == 0) || (!el && n == 2)),
        "text" => text.is_some() && !el && n == 2,
        "pen" | "marker" => !el && n >= 4 && n % 2 == 0 && (n - 2) / 2 <= MAX_INK_MOVES,
        "erase" => (d.id.is_some() && n == 0) || (d.id.is_none() && n == 4),
        "clear" => n == 0 && !el && text.is_none() && d.id.is_none(),
        "answer" => text.is_some() && !el && (n == 0 || n == 2),
        _ => false,
    };
    if !ok {
        return Err(format!("bad {} line", d.verb));
    }
    if let Some(t) = text {
        let max = match d.verb.as_str() {
            "label" | "text" => MAX_LABEL_CHARS,
            "card" => MAX_CARD_CHARS,
            "answer" => MAX_ANSWER_CHARS,
            _ => MAX_LABEL_CHARS,
        };
        if t.is_empty() || t.chars().count() > max {
            return Err(format!("{} text is 1..{max} chars", d.verb));
        }
    }
    if d.verb == "step" && d.numbers.first().is_some_and(|k| !(1..=99).contains(k)) {
        return Err("step number is 1..99".into());
    }
    Ok(())
}

/// 绘制覆盖的矩形 `[x, y, w, h]`（帧像素），用来判断是否压在密码框上。
/// 拿不准时取保守的大框：宁可多拒一次，不往安全字段上画。
pub fn bbox(item: &DrawItem) -> Option<[i64; 4]> {
    if let Some(r) = item.rect {
        return Some(r);
    }
    let n = &item.numbers;
    match item.verb.as_str() {
        "box" | "highlight" | "ellipse" | "erase" if n.len() == 4 => Some([n[0], n[1], n[2], n[3]]),
        "circle" if n.len() == 3 => Some([n[0] - n[2], n[1] - n[2], n[2] * 2, n[2] * 2]),
        "step" if n.len() == 3 => Some([n[1] - 16, n[2] - 16, 32, 32]),
        _ if n.len() >= 2 && n.len() % 2 == 0 => {
            let xs = n.iter().step_by(2);
            let ys = n.iter().skip(1).step_by(2);
            let (x0, x1) = xs.fold((i64::MAX, i64::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
            let (y0, y1) = ys.fold((i64::MAX, i64::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
            Some([x0, y0, (x1 - x0).max(1), (y1 - y0).max(1)])
        }
        _ => None,
    }
}

/// 两个矩形是否相交。
pub fn overlaps(a: [i64; 4], b: [i64; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(line: &str) -> DrawLine {
        let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
        parse(verb, rest).unwrap().unwrap()
    }

    #[test]
    fn parses_the_v1_lines_and_the_extended_set() {
        assert_eq!(d("circle 10 20 30"), DrawLine { verb: "circle".into(), numbers: vec![10, 20, 30], ..Default::default() });
        assert_eq!(d("arrow 1 2 3 4").numbers, vec![1, 2, 3, 4]);
        assert_eq!(d("highlight 5 6 7 8").numbers, vec![5, 6, 7, 8]);
        assert_eq!(d("clear"), DrawLine { verb: "clear".into(), ..Default::default() });
        let card = d(r#"card 10 20 "two words" keep color=blue"#);
        assert_eq!((card.text.as_deref(), card.keep, card.color.as_deref()), (Some("two words"), true, Some("blue")));
        let el = d(r#"box #7 "Save" @save"#);
        assert_eq!((el.element, el.id.as_deref(), el.text.as_deref()), (Some(7), Some("save"), Some("Save")));
        let ink = d("pen 100 100 5 5 -5 5");
        assert_eq!(ink.numbers, vec![100, 100, 5, 5, -5, 5]);
        assert_eq!(d("erase @save").id.as_deref(), Some("save"));
    }

    #[test]
    fn refuses_malformed_lines() {
        for bad in [
            "circle 1 2",
            "box #1 2",
            "line 1 2 3",
            "label 1 2",
            "clear 1",
            "erase",
            "step 0 1 2",
            "step 100 1 2",
            "pen 1 2",
            "stroke 1 2 3",
            r#"card 1 2 "unterminated"#,
        ] {
            let (verb, rest) = bad.split_once(' ').unwrap_or((bad, ""));
            assert!(parse(verb, rest).unwrap().is_err(), "{bad}");
        }
        assert!(parse("click", "1 2").is_none());
    }

    #[test]
    fn bbox_is_conservative() {
        let item = |verb: &str, numbers: Vec<i64>| DrawItem {
            verb: verb.into(),
            numbers,
            rect: None,
            text: None,
            id: None,
            color: None,
            keep: false,
            width: None,
            straight: false,
        };
        assert_eq!(bbox(&item("box", vec![10, 20, 30, 40])), Some([10, 20, 30, 40]));
        assert_eq!(bbox(&item("circle", vec![100, 100, 20])), Some([80, 80, 40, 40]));
        assert_eq!(bbox(&item("line", vec![0, 0, 10, 10])), Some([0, 0, 10, 10]));
        assert!(overlaps([0, 0, 10, 10], [5, 5, 10, 10]));
        assert!(!overlaps([0, 0, 10, 10], [10, 10, 5, 5]));
    }
}
