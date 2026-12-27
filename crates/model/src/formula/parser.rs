//! Text to tree.

use super::{FormulaError, Function, MAX_DEPTH, MAX_SOURCE};

/// A formula in a form that can be evaluated.
#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    /// Where it is in the text, as byte offsets.
    pub start: usize,
    pub end: usize,
    /// Levels below and including this one. The parser refuses more than
    /// [`MAX_DEPTH`], so walking a tree cannot exhaust the stack.
    height: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    Number(f64),
    Text(String),
    Bool(bool),
    /// `EMPTY` without parentheses.
    Empty,
    /// A name on its own, in small letters.
    Name(String),
    /// `of.name`
    Field {
        of: Box<Expr>,
        name: String,
    },
    /// `of[index]`: a field by name, or an item by number, counted from 1.
    Index {
        of: Box<Expr>,
        index: Box<Expr>,
    },
    Call {
        function: Function,
        args: Vec<Expr>,
    },
    Unary {
        op: UnaryOp,
        of: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Minus,
    /// `10%`
    Percent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Subtract,
    Multiply,
    Divide,
    /// `&`
    Join,
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

impl BinaryOp {
    fn strength(self) -> u8 {
        match self {
            Self::Multiply | Self::Divide => 4,
            Self::Add | Self::Subtract => 3,
            Self::Join => 2,
            _ => 1,
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Subtract => "-",
            Self::Multiply => "*",
            Self::Divide => "/",
            Self::Join => "&",
            Self::Equal => "=",
            Self::NotEqual => "<>",
            Self::Less => "<",
            Self::LessOrEqual => "<=",
            Self::Greater => ">",
            Self::GreaterOrEqual => ">=",
        }
    }
}

impl Expr {
    fn new(kind: ExprKind, start: usize, end: usize) -> Result<Self, FormulaError> {
        let below = match &kind {
            ExprKind::Field { of, .. } | ExprKind::Unary { of, .. } => of.height,
            ExprKind::Index { of, index } => of.height.max(index.height),
            ExprKind::Call { args, .. } => args.iter().map(|arg| arg.height).max().unwrap_or(0),
            ExprKind::Binary { left, right, .. } => left.height.max(right.height),
            _ => 0,
        };
        if below >= MAX_DEPTH {
            return Err(too_deep(start, end));
        }
        Ok(Self {
            kind,
            start,
            end,
            height: below + 1,
        })
    }

    /// Visits this part and every part inside it, outer parts first.
    pub fn walk<'a>(&'a self, visit: &mut dyn FnMut(&'a Expr)) {
        visit(self);
        for part in self.parts() {
            part.walk(visit);
        }
    }

    /// The parts directly inside this one.
    pub fn parts(&self) -> Vec<&Expr> {
        match &self.kind {
            ExprKind::Field { of, .. } | ExprKind::Unary { of, .. } => vec![of],
            ExprKind::Index { of, index } => vec![of, index],
            ExprKind::Call { args, .. } => args.iter().collect(),
            ExprKind::Binary { left, right, .. } => vec![left, right],
            _ => Vec::new(),
        }
    }

    /// `customers.selected.name` as its three names, when this is such a path.
    pub fn as_path(&self) -> Option<Vec<&str>> {
        match &self.kind {
            ExprKind::Name(name) => Some(vec![name]),
            ExprKind::Field { of, name } => {
                let mut path = of.as_path()?;
                path.push(name);
                Some(path)
            }
            _ => None,
        }
    }
}

fn too_deep(start: usize, end: usize) -> FormulaError {
    FormulaError::new(
        "This formula has too many parts inside each other. Split it up with a variable.",
        start,
        end,
    )
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Text(String),
    Name(String),
    Op(BinaryOp),
    Percent,
    Dot,
    Separator,
    Open,
    Close,
    OpenIndex,
    CloseIndex,
    End,
}

#[derive(Debug, Clone)]
struct Spot {
    token: Token,
    start: usize,
    end: usize,
}

pub(super) fn starts_name(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

pub(super) fn in_name(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn lex(source: &str) -> Result<Vec<Spot>, FormulaError> {
    let mut spots: Vec<Spot> = Vec::new();
    let mut chars = source.char_indices().peekable();
    while let Some((start, c)) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        let mut end = start + c.len_utf8();
        let mut follow = |wanted: char| {
            let found = chars.next_if(|(_, next)| *next == wanted).is_some();
            if found {
                end += wanted.len_utf8();
            }
            found
        };
        let token = match c {
            '+' => Token::Op(BinaryOp::Add),
            '-' | '−' => Token::Op(BinaryOp::Subtract),
            '*' | '×' => Token::Op(BinaryOp::Multiply),
            '/' | '÷' => Token::Op(BinaryOp::Divide),
            '&' => {
                follow('&');
                Token::Op(BinaryOp::Join)
            }
            '%' => Token::Percent,
            ',' | ';' => Token::Separator,
            '(' => Token::Open,
            ')' => Token::Close,
            '[' => Token::OpenIndex,
            ']' => Token::CloseIndex,
            '=' => {
                follow('=');
                Token::Op(BinaryOp::Equal)
            }
            '≠' => Token::Op(BinaryOp::NotEqual),
            '≤' => Token::Op(BinaryOp::LessOrEqual),
            '≥' => Token::Op(BinaryOp::GreaterOrEqual),
            '!' if follow('=') => Token::Op(BinaryOp::NotEqual),
            '<' => {
                if follow('=') {
                    Token::Op(BinaryOp::LessOrEqual)
                } else if follow('>') {
                    Token::Op(BinaryOp::NotEqual)
                } else {
                    Token::Op(BinaryOp::Less)
                }
            }
            '>' => {
                if follow('=') {
                    Token::Op(BinaryOp::GreaterOrEqual)
                } else {
                    Token::Op(BinaryOp::Greater)
                }
            }
            '"' | '\'' | '“' | '”' => {
                // Word processors turn quotes into curly ones; accept those too.
                let closes = |next: char| match c {
                    '“' | '”' => matches!(next, '“' | '”'),
                    _ => next == c,
                };
                let mut text = String::new();
                loop {
                    let Some((at, next)) = chars.next() else {
                        return Err(FormulaError::new(
                            "This text has no closing quote.",
                            start,
                            source.len(),
                        ));
                    };
                    end = at + next.len_utf8();
                    if !closes(next) {
                        text.push(next);
                    } else if matches!(c, '"' | '\'')
                        && chars.next_if(|(_, after)| *after == c).is_some()
                    {
                        text.push(c);
                    } else {
                        break;
                    }
                }
                Token::Text(text)
            }
            '.' if !chars.peek().is_some_and(|(_, next)| next.is_ascii_digit()) => Token::Dot,
            // After a name or a closing bracket a dot always starts a field,
            // so `data.0` is an error about the field and not a stray number.
            '.' if spots.last().is_some_and(|spot| {
                spot.end == start
                    && matches!(
                        spot.token,
                        Token::Name(_) | Token::Close | Token::CloseIndex
                    )
            }) =>
            {
                Token::Dot
            }
            '0'..='9' | '.' => {
                let mut seen_dot = c == '.';
                let mut seen_power = false;
                while let Some(&(at, next)) = chars.peek() {
                    let takes = match next {
                        '0'..='9' => true,
                        '.' if !seen_dot && !seen_power => {
                            seen_dot = true;
                            true
                        }
                        'e' | 'E' if !seen_power => {
                            let rest = &source.as_bytes()[at + 1..];
                            let digit = match rest.first() {
                                Some(b'+' | b'-') => rest.get(1),
                                other => other,
                            };
                            seen_power = true;
                            digit.is_some_and(u8::is_ascii_digit)
                        }
                        '+' | '-' => seen_power && source[..at].ends_with(['e', 'E']),
                        _ => false,
                    };
                    if !takes {
                        break;
                    }
                    end = at + 1;
                    chars.next();
                }
                let text = &source[start..end];
                match text.parse::<f64>() {
                    Ok(number) if number.is_finite() => Token::Number(number),
                    _ => {
                        return Err(FormulaError::new(
                            format!("“{text}” is not a number that can be used."),
                            start,
                            end,
                        ))
                    }
                }
            }
            c if starts_name(c) => {
                while let Some((at, next)) = chars.next_if(|(_, next)| in_name(*next)) {
                    end = at + next.len_utf8();
                }
                Token::Name(source[start..end].to_string())
            }
            other => {
                return Err(FormulaError::new(
                    match other {
                        '{' | '}' => {
                            "Braces are only used around a formula inside a text.".to_string()
                        }
                        '!' => "Use NOT(…) to turn yes into no.".to_string(),
                        '|' => "Use OR(…) to combine conditions.".to_string(),
                        _ => format!("“{other}” cannot be used here."),
                    },
                    start,
                    end,
                ))
            }
        };
        spots.push(Spot { token, start, end });
    }
    spots.push(Spot {
        token: Token::End,
        start: source.len(),
        end: source.len(),
    });
    Ok(spots)
}

/// Reads a formula, with or without the leading `=`.
pub fn parse(source: &str) -> Result<Expr, FormulaError> {
    if source.len() > MAX_SOURCE {
        return Err(FormulaError::new(
            "This formula is too long.",
            0,
            source.len(),
        ));
    }
    let blank = source.len() - source.trim_start().len();
    let skip = blank + usize::from(source[blank..].starts_with('='));
    let body = &source[skip..];
    let result = lex(body).and_then(|spots| {
        let mut parser = Parser {
            source: body,
            spots,
            at: 0,
            depth: 0,
        };
        if parser.peek().token == Token::End {
            return Err(FormulaError::new("The formula is empty.", 0, body.len()));
        }
        let expr = parser.expr(0)?;
        match &parser.peek().token {
            Token::End => Ok(expr),
            Token::Close => Err(parser.error("This closing parenthesis has no opening one.")),
            _ => {
                let found = parser.shown();
                Err(parser.error(format!(
                    "Something is missing before {found}, for example & or +."
                )))
            }
        }
    });
    match result {
        Ok(mut expr) => {
            move_by(&mut expr, skip);
            Ok(expr)
        }
        Err(error) => Err(error.moved(skip)),
    }
}

fn move_by(expr: &mut Expr, by: usize) {
    expr.start += by;
    expr.end += by;
    match &mut expr.kind {
        ExprKind::Field { of, .. } | ExprKind::Unary { of, .. } => move_by(of, by),
        ExprKind::Index { of, index } => {
            move_by(of, by);
            move_by(index, by);
        }
        ExprKind::Call { args, .. } => args.iter_mut().for_each(|arg| move_by(arg, by)),
        ExprKind::Binary { left, right, .. } => {
            move_by(left, by);
            move_by(right, by);
        }
        _ => {}
    }
}

struct Parser<'a> {
    source: &'a str,
    spots: Vec<Spot>,
    at: usize,
    depth: usize,
}

impl Parser<'_> {
    fn peek(&self) -> &Spot {
        &self.spots[self.at]
    }

    fn next(&mut self) -> Spot {
        let spot = self.spots[self.at].clone();
        // The last token is `End` and is never passed.
        self.at = (self.at + 1).min(self.spots.len() - 1);
        spot
    }

    fn shown(&self) -> String {
        let spot = self.peek();
        if spot.token == Token::End {
            "the end".into()
        } else {
            format!("“{}”", &self.source[spot.start..spot.end])
        }
    }

    fn error(&self, message: impl Into<String>) -> FormulaError {
        let spot = self.peek();
        FormulaError::new(message, spot.start, spot.end)
    }

    /// Everything that is held together by operators at least this strong.
    fn expr(&mut self, strength: u8) -> Result<Expr, FormulaError> {
        if self.depth >= MAX_DEPTH {
            let spot = self.peek();
            return Err(too_deep(spot.start, spot.end));
        }
        self.depth += 1;
        let mut left = self.operand()?;
        while let Token::Op(op) = self.peek().token {
            if op.strength() <= strength {
                break;
            }
            self.next();
            let right = self.expr(op.strength())?;
            let (start, end) = (left.start, right.end);
            left = Expr::new(
                ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                start,
                end,
            )?;
        }
        self.depth -= 1;
        Ok(left)
    }

    fn operand(&mut self) -> Result<Expr, FormulaError> {
        // Signs are gathered in a loop: a long row of them must not recurse.
        let mut signs = Vec::new();
        while let Token::Op(op @ (BinaryOp::Subtract | BinaryOp::Add)) = self.peek().token {
            let start = self.next().start;
            if op == BinaryOp::Subtract {
                signs.push(start);
            }
        }
        let mut expr = self.primary()?;
        loop {
            let spot = self.peek().clone();
            let start = expr.start;
            expr = match spot.token {
                Token::Dot => {
                    self.next();
                    let field = self.next();
                    let Token::Name(name) = field.token else {
                        return Err(FormulaError::new(
                            "Write the name of a field after the dot.",
                            spot.start,
                            field.end,
                        ));
                    };
                    let of = Box::new(expr);
                    Expr::new(ExprKind::Field { of, name }, start, field.end)?
                }
                Token::OpenIndex => {
                    self.next();
                    let index = Box::new(self.expr(0)?);
                    if self.peek().token != Token::CloseIndex {
                        return Err(self.error("A closing ] is missing."));
                    }
                    let end = self.next().end;
                    let of = Box::new(expr);
                    Expr::new(ExprKind::Index { of, index }, start, end)?
                }
                Token::Percent => {
                    self.next();
                    let of = Box::new(expr);
                    let op = UnaryOp::Percent;
                    Expr::new(ExprKind::Unary { op, of }, start, spot.end)?
                }
                _ => break,
            };
        }
        for start in signs.into_iter().rev() {
            let end = expr.end;
            let of = Box::new(expr);
            let op = UnaryOp::Minus;
            expr = Expr::new(ExprKind::Unary { op, of }, start, end)?;
        }
        Ok(expr)
    }

    fn primary(&mut self) -> Result<Expr, FormulaError> {
        let spot = self.next();
        let (start, end) = (spot.start, spot.end);
        let kind = match spot.token {
            Token::Number(number) => ExprKind::Number(number),
            Token::Text(text) => ExprKind::Text(text),
            Token::Open => {
                let mut inner = self.expr(0)?;
                if self.peek().token != Token::Close {
                    let found = self.shown();
                    return Err(
                        self.error(format!("A closing parenthesis is missing before {found}."))
                    );
                }
                inner.start = start;
                inner.end = self.next().end;
                return Ok(inner);
            }
            Token::Name(name) if self.peek().token == Token::Open => {
                let Some(function) = Function::from_name(&name) else {
                    let known: Vec<&str> = Function::ALL.iter().map(|f| f.name()).collect();
                    let hint = closest(&name, &known)
                        .map(|near| format!(" Did you mean {near}?"))
                        .unwrap_or_default();
                    return Err(FormulaError::new(
                        format!("There is no function called “{name}”.{hint}"),
                        start,
                        end,
                    ));
                };
                self.next();
                let (args, end) = self.arguments(function)?;
                return Expr::new(ExprKind::Call { function, args }, start, end);
            }
            Token::Name(name) => match name.to_lowercase().as_str() {
                "true" | "yes" => ExprKind::Bool(true),
                "false" | "no" => ExprKind::Bool(false),
                "empty" => ExprKind::Empty,
                other => ExprKind::Name(other.to_string()),
            },
            Token::End => {
                return Err(FormulaError::new(
                    "Something is missing at the end.",
                    start,
                    end,
                ))
            }
            _ => {
                return Err(FormulaError::new(
                    format!("A value is missing before “{}”.", &self.source[start..end]),
                    start,
                    end,
                ))
            }
        };
        Expr::new(kind, start, end)
    }

    /// The arguments after the opening parenthesis, and where they end.
    fn arguments(&mut self, function: Function) -> Result<(Vec<Expr>, usize), FormulaError> {
        let mut args = Vec::new();
        if self.peek().token != Token::Close {
            loop {
                args.push(self.expr(0)?);
                if self.peek().token != Token::Separator {
                    break;
                }
                self.next();
            }
        }
        if self.peek().token != Token::Close {
            let found = self.shown();
            return Err(self.error(format!(
                "A comma or a closing parenthesis is missing before {found}."
            )));
        }
        let (least, most) = function.argument_count();
        if args.len() < least || args.len() > most {
            let amount = if args.len() < least { "more" } else { "fewer" };
            return Err(self.error(format!(
                "{} needs {amount} values: {}.",
                function.name(),
                function.signature()
            )));
        }
        Ok((args, self.next().end))
    }
}

/// The name that is most like a mistyped one, if any is close.
pub(crate) fn closest<'a>(typed: &str, known: &[&'a str]) -> Option<&'a str> {
    let typed: Vec<char> = typed.to_lowercase().chars().take(40).collect();
    let allowed = (typed.len() / 3).clamp(1, 3);
    known
        .iter()
        .map(|name| (distance(&typed, name), *name))
        .filter(|(distance, _)| *distance <= allowed)
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, name)| name)
}

/// How many letters to add, drop or change.
fn distance(a: &[char], b: &str) -> usize {
    let b: Vec<char> = b.to_lowercase().chars().take(40).collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let changed = corner + usize::from(x != y);
            corner = row[j + 1];
            row[j + 1] = changed.min(corner + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

/// A piece of a text with formulas in braces.
#[derive(Debug, Clone, PartialEq)]
pub enum TemplatePart {
    Text(String),
    /// Positions are in the whole template.
    Formula(Expr),
}

/// Reads a text such as `Hello {user.name}`.
pub fn parse_template(template: &str) -> Result<Vec<TemplatePart>, FormulaError> {
    let mut parts = Vec::new();
    for piece in pieces(template)? {
        parts.push(match piece {
            Piece::Text(text) => TemplatePart::Text(text),
            Piece::Formula { start, end } => {
                let expr = parse(&template[start..end]).map_err(|error| error.moved(start))?;
                let mut expr = expr;
                move_by(&mut expr, start);
                TemplatePart::Formula(expr)
            }
        });
    }
    Ok(parts)
}

pub(super) enum Piece {
    Text(String),
    /// What is between the braces, as byte offsets.
    Formula {
        start: usize,
        end: usize,
    },
}

/// Where the closing brace of a formula is. Braces inside a quoted text of
/// the formula do not count.
fn closing_brace(rest: &str) -> Option<usize> {
    let mut quote = None;
    for (at, c) in rest.char_indices() {
        match (quote, c) {
            (None, '}') => return Some(at),
            (None, '"' | '\'') => quote = Some(c),
            (Some(open), c) if c == open => quote = None,
            _ => {}
        }
    }
    None
}

pub(super) fn pieces(template: &str) -> Result<Vec<Piece>, FormulaError> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut chars = template.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '{' if chars.next_if(|(_, next)| *next == '{').is_some() => text.push('{'),
            '}' => {
                // A lone closing brace is harmless; keep it as typed.
                chars.next_if(|(_, next)| *next == '}');
                text.push('}');
            }
            '{' => {
                let start = at + 1;
                let Some(length) = closing_brace(&template[start..]) else {
                    return Err(FormulaError::new(
                        "A closing } is missing. To show a brace itself, write {{.",
                        at,
                        template.len(),
                    ));
                };
                let end = start + length;
                if !text.is_empty() {
                    out.push(Piece::Text(std::mem::take(&mut text)));
                }
                out.push(Piece::Formula { start, end });
                while chars.next_if(|(at, _)| *at <= end).is_some() {}
            }
            other => text.push(other),
        }
    }
    if !text.is_empty() {
        out.push(Piece::Text(text));
    }
    Ok(out)
}

/// Replaces names at the start of paths in a formula, keeping the rest of the
/// text as the user typed it. `new_name` gets a name in small letters. `None`
/// when nothing changes, or when the words of the text cannot be told apart.
pub(crate) fn rename_roots<'n>(
    source: &str,
    new_name: &dyn Fn(&str) -> Option<&'n str>,
) -> Option<String> {
    if source.len() > MAX_SOURCE {
        return None;
    }
    let skip = usize::from(source.starts_with('='));
    let spots = lex(&source[skip..]).ok()?;
    let mut out = String::new();
    let mut copied = 0;
    for (index, spot) in spots.iter().enumerate() {
        let Token::Name(name) = &spot.token else {
            continue;
        };
        let is_field = index > 0 && spots[index - 1].token == Token::Dot;
        let is_call = spots[index + 1].token == Token::Open;
        if is_field || is_call {
            continue;
        }
        let Some(to) = new_name(&name.to_lowercase()) else {
            continue;
        };
        out.push_str(&source[copied..skip + spot.start]);
        out.push_str(to);
        copied = skip + spot.end;
    }
    (copied > 0).then(|| out + &source[copied..])
}

/// The same for the formulas inside a text.
pub(crate) fn rename_roots_in_text<'n>(
    template: &str,
    new_name: &dyn Fn(&str) -> Option<&'n str>,
) -> Option<String> {
    let mut out = String::new();
    let mut copied = 0;
    for piece in pieces(template).ok()? {
        if let Piece::Formula { start, end } = piece {
            if let Some(formula) = rename_roots(&template[start..end], new_name) {
                out.push_str(&template[copied..start]);
                out.push_str(&formula);
                copied = end;
            }
        }
    }
    (copied > 0).then(|| out + &template[copied..])
}
