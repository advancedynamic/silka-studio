//! Formulas as Rust expressions.
//!
//! The result of the expression is the result of the formula. What a formula
//! can do with any value is done by the functions of `kit::formula`; what is
//! already clear while exporting becomes plain Rust.

use studio_model::formula::{
    parse, parse_template, BinaryOp, Expr, ExprKind, Function, TemplatePart, UnaryOp,
};
use studio_model::{Value, VariableKind};

use crate::code::{number, quoted, Code, Constant, Form, Ty};
use crate::plan::{PagePlan, Plan, SourcePlan};

/// What the names in a formula stand for, at one place of the project.
#[derive(Clone)]
pub struct Env<'a> {
    pub plan: &'a Plan<'a>,
    /// The page, and its components.
    pub page: Option<&'a PagePlan<'a>>,
    /// The row, inside a list.
    pub item: Option<Code>,
    /// The lists around this place, whose rows are known here.
    pub lists: Vec<usize>,
    /// `&str` with the row this is in, for what is kept per row.
    pub place: &'static str,
    /// The answer of the action before.
    pub result: Option<Code>,
    /// What a request is made from.
    pub input: Option<Code>,
}

/// Why a formula cannot become code: the message the runtime would show.
pub type Lowered = Result<Code, String>;

impl<'a> Env<'a> {
    pub fn new(plan: &'a Plan<'a>) -> Self {
        Self {
            plan,
            page: None,
            item: None,
            lists: Vec::new(),
            place: "place",
            result: None,
            input: None,
        }
    }

    pub fn on(plan: &'a Plan<'a>, page: &'a PagePlan<'a>) -> Self {
        Self {
            page: Some(page),
            ..Self::new(plan)
        }
    }

    /// The same place, with another `item`.
    pub fn with_item(&self, item: Code) -> Self {
        Self {
            item: Some(item),
            ..self.clone()
        }
    }

    /// A value of the project. Texts may hold formulas when `template` is on.
    pub fn value(&self, value: &Value, template: bool) -> Lowered {
        Ok(match value {
            Value::Text(text) if template && text.contains(['{', '}']) => self.template(text)?,
            Value::Text(text) => Code::lit(text),
            Value::Number(number) => Code::num(*number),
            Value::Bool(value) => Code::bool(*value),
            Value::Empty => Code::empty(),
            Value::Formula(formula) => self.formula(formula.source())?,
            Value::List(items) => {
                let items: Vec<Code> = items
                    .iter()
                    .map(|item| self.value(item, template))
                    .collect::<Result<_, _>>()?;
                let parts: Vec<&Code> = items.iter().collect();
                let texts: Vec<String> = items.iter().map(Code::value).collect();
                Code::new(format!("Value::List(vec![{}])", texts.join(", ")), Ty::Val).from(&parts)
            }
            Value::Record(fields) => {
                let mut code = Code::new("Value::record()", Ty::Rec);
                for (name, value) in fields {
                    let value = self.value(value, template)?;
                    code.text
                        .push_str(&format!(".with({}, {})", quoted(name), value.arg()));
                    code.fails |= value.fails;
                }
                code
            }
        })
    }

    pub fn formula(&self, source: &str) -> Lowered {
        if source.trim().is_empty() {
            return Ok(Code::empty());
        }
        let expr = parse(source).map_err(|error| error.message)?;
        self.expr(&expr)
    }

    fn template(&self, text: &str) -> Lowered {
        let parts = parse_template(text).map_err(|error| error.message)?;
        if let [TemplatePart::Text(text)] = parts.as_slice() {
            return Ok(Code::lit(text));
        }
        let parts = parts.iter().map(|part| match part {
            TemplatePart::Text(text) => Ok(Code::lit(text)),
            TemplatePart::Formula(expr) => self.expr(expr),
        });
        Ok(joined(&parts.collect::<Result<Vec<_>, _>>()?))
    }

    pub fn expr(&self, expr: &Expr) -> Lowered {
        Ok(match &expr.kind {
            ExprKind::Number(number) => Code::num(*number),
            ExprKind::Text(text) => Code::lit(text),
            ExprKind::Bool(value) => Code::bool(*value),
            ExprKind::Empty => Code::empty(),
            ExprKind::Name(name) => self.name(name)?,
            ExprKind::Field { of, name } => {
                if let ExprKind::Name(root) = &of.kind {
                    if let Some(code) = self.field_of_name(root, name)? {
                        return Ok(code);
                    }
                }
                self.field(&self.expr(of)?, name)
            }
            ExprKind::Index { of, index } => {
                let (of, index) = (self.expr(of)?, self.expr(index)?);
                match index.constant_text() {
                    Some(name) => self.field(&of, name),
                    None => call("at", &[&of, &index], Ty::Val).failing(),
                }
            }
            ExprKind::Unary { op, of } => {
                let of = self.expr(of)?;
                if let (UnaryOp::Minus, Some(Constant::Number(value))) = (op, &of.constant) {
                    return Ok(Code::num(-value));
                }
                let number = of.float();
                let text = match op {
                    UnaryOp::Minus => format!("-{}", number.atom()),
                    UnaryOp::Percent => format!("{} / 100.0", number.atom()),
                };
                Code::new(text, Ty::Num).loose().from(&[&number])
            }
            ExprKind::Binary { op, left, right } => self.binary(*op, left, right)?,
            ExprKind::Call { function, args } => self.call(*function, args)?,
        })
    }

    fn binary(&self, op: BinaryOp, left: &Expr, right: &Expr) -> Lowered {
        if op == BinaryOp::Join {
            let mut parts = Vec::new();
            self.join_parts(left, &mut parts)?;
            self.join_parts(right, &mut parts)?;
            return Ok(joined(&parts));
        }
        let (a, b) = (self.expr(left)?, self.expr(right)?);
        // A count and a whole number can be compared as they are.
        if let (Ty::Count, Some(Constant::Number(number))) = (&a.ty, &b.constant) {
            let sign = match op {
                BinaryOp::Equal => Some("=="),
                BinaryOp::NotEqual => Some("!="),
                BinaryOp::Less => Some("<"),
                BinaryOp::LessOrEqual => Some("<="),
                BinaryOp::Greater => Some(">"),
                BinaryOp::GreaterOrEqual => Some(">="),
                _ => None,
            };
            let useful = number.fract() == 0.0
                && *number < 1e9
                && (*number >= 1.0
                    || *number == 0.0 && !matches!(op, BinaryOp::Less | BinaryOp::GreaterOrEqual));
            if let (Some(sign), true) = (sign, useful) {
                let text = format!("{} {sign} {number}", a.atom());
                return Ok(Code::new(text, Ty::Bool).loose().from(&[&a]));
            }
        }
        let parts = [&a, &b];
        Ok(match op {
            BinaryOp::Add => call("add", &parts, Ty::Val).failing(),
            BinaryOp::Subtract => call("subtract", &parts, Ty::Val).failing(),
            BinaryOp::Multiply => call("multiply", &parts, Ty::Num).failing(),
            BinaryOp::Divide => call("divide", &parts, Ty::Num).failing(),
            BinaryOp::Equal => call("equals", &parts, Ty::Bool),
            BinaryOp::NotEqual => not(&call("equals", &parts, Ty::Bool)),
            BinaryOp::Less => call("less", &parts, Ty::Bool).failing(),
            BinaryOp::LessOrEqual => call("at_most", &parts, Ty::Bool).failing(),
            BinaryOp::Greater => call("greater", &parts, Ty::Bool).failing(),
            BinaryOp::GreaterOrEqual => call("at_least", &parts, Ty::Bool).failing(),
            BinaryOp::Join => unreachable!("handled above"),
        })
    }

    /// `a & b & c` is one text with three parts.
    fn join_parts(&self, expr: &Expr, parts: &mut Vec<Code>) -> Result<(), String> {
        match &expr.kind {
            ExprKind::Binary {
                op: BinaryOp::Join,
                left,
                right,
            } => {
                self.join_parts(left, parts)?;
                self.join_parts(right, parts)
            }
            ExprKind::Call {
                function: Function::Concat,
                args,
            } => args.iter().try_for_each(|arg| self.join_parts(arg, parts)),
            _ => {
                parts.push(self.expr(expr)?);
                Ok(())
            }
        }
    }

    fn call(&self, function: Function, args: &[Expr]) -> Lowered {
        use Function as F;
        let arg = |index: usize| self.expr(&args[index]);
        Ok(match function {
            F::If => {
                let condition = arg(0)?.truth();
                let then = arg(1)?;
                let other = match args.get(2) {
                    Some(other) => self.expr(other)?,
                    None => Code::empty(),
                };
                choose(&condition, &then, &other)
            }
            F::And | F::Or => {
                let sign = if function == F::And { " && " } else { " || " };
                let parts = args
                    .iter()
                    .map(|arg| Ok(self.expr(arg)?.truth()))
                    .collect::<Result<Vec<_>, String>>()?;
                if let [only] = parts.as_slice() {
                    return Ok(only.clone());
                }
                let texts: Vec<String> = parts.iter().map(|part| side(part, sign)).collect();
                let parts: Vec<&Code> = parts.iter().collect();
                Code::new(texts.join(sign), Ty::Bool).loose().from(&parts)
            }
            F::Not => not(&arg(0)?.truth()),
            F::Count => {
                let list = arg(0)?;
                match &list.ty {
                    Ty::Rows(source) => self.count(*source),
                    Ty::Column(_) => Code::new(format!("{}.count()", list.text), Ty::Count),
                    _ => call("count", &[&list], Ty::Count).failing(),
                }
            }
            F::Sum => self.over("sum", args, Ty::Num)?,
            F::Average => self.over("average", args, Ty::OptNum)?,
            F::Min => self.over("min", args, Ty::Val)?,
            F::Max => self.over("max", args, Ty::Val)?,
            F::Round => {
                let digits = match args.get(1) {
                    Some(digits) => self.expr(digits)?,
                    None => Code::num(0.0),
                };
                call("round", &[&arg(0)?, &digits], Ty::Num).failing()
            }
            F::Abs => {
                let number = arg(0)?.float();
                // Rust has to know the type of a number before its methods.
                let text = match number.text.starts_with(char::is_alphabetic) {
                    true => format!("{}.abs()", number.atom()),
                    false => format!("f64::abs({})", number.text),
                };
                Code::new(text, Ty::Num).from(&[&number])
            }
            F::Concat => {
                let mut parts = Vec::new();
                for arg in args {
                    self.join_parts(arg, &mut parts)?;
                }
                joined(&parts)
            }
            F::Upper => method(&arg(0)?, "to_uppercase()", Ty::Str),
            F::Lower => method(&arg(0)?, "to_lowercase()", Ty::Str),
            F::Trim => method(&arg(0)?, "trim().to_string()", Ty::Str),
            F::Len => method(&arg(0)?, "chars().count()", Ty::Count),
            F::Contains => call("contains", &[&arg(0)?, &arg(1)?], Ty::Bool),
            F::Today => Code::new("formula::today()", Ty::Str),
            F::Now => Code::new("formula::now()", Ty::Str),
            F::DateAdd => {
                let unit = match args.get(2) {
                    Some(unit) => self.expr(unit)?,
                    None => Code::lit("days"),
                };
                call("date_add", &[&arg(0)?, &arg(1)?, &unit], Ty::Val).failing()
            }
            F::Format => {
                let currency = match args.get(2) {
                    Some(sign) => self.expr(sign)?,
                    None => Code::new("CURRENCY", Ty::Lit),
                };
                call("format", &[&arg(0)?, &arg(1)?, &currency], Ty::Str).failing()
            }
            F::FilterCount => self.filter_count(args)?,
            F::First => call("first", &[&arg(0)?], Ty::Val).failing(),
            F::Last => call("last", &[&arg(0)?], Ty::Val).failing(),
            F::Empty => {
                if let Some(source) = self.selected(&args[0]) {
                    let text = format!("app.data.{}.has_selection()", source.ident);
                    return Ok(not(&Code::new(text, Ty::Bool)));
                }
                call("is_blank", &[&arg(0)?], Ty::Bool)
            }
            F::Default => {
                let (value, other) = (arg(0)?, arg(1)?);
                if !other.fails {
                    return Ok(call("or", &[&value, &other], Ty::Val));
                }
                // The other one is only worked out when it is needed.
                let text = format!(
                    "match {} {{ value if value.is_empty() => {}, value => value }}",
                    value.value(),
                    other.value()
                );
                Code::new(text, Ty::Val).from(&[&value, &other])
            }
        })
    }

    /// Whether this is `customers.selected`.
    fn selected(&self, expr: &Expr) -> Option<&'a SourcePlan<'a>> {
        let ExprKind::Field { of, name } = &expr.kind else {
            return None;
        };
        let ExprKind::Name(root) = &of.kind else {
            return None;
        };
        let hidden = self.page.is_some_and(|page| page.named(root).is_some())
            || self.plan.variable(root).is_some();
        if name != "selected" || root == "item" || hidden {
            return None;
        }
        self.plan.source(root).map(|at| &self.plan.sources[at])
    }

    fn count(&self, source: usize) -> Code {
        let ident = &self.plan.sources[source].ident;
        Code::new(format!("app.data.{ident}.count()"), Ty::Count)
    }

    /// `SUM` and the others that work on numbers from anywhere.
    fn over(&self, name: &str, args: &[Expr], ty: Ty) -> Lowered {
        let codes = args
            .iter()
            .map(|arg| self.expr(arg))
            .collect::<Result<Vec<_>, _>>()?;
        if let [list, field] = codes.as_slice() {
            if let (Ty::Rows(source), Some(field)) = (&list.ty, field.constant_text()) {
                let column = self.column(*source, list, field);
                return Ok(call_text(name, &column.text, ty).failing());
            }
        }
        if let [Code {
            ty: Ty::Column(_),
            text,
            ..
        }] = codes.as_slice()
        {
            return Ok(call_text(name, text, ty).failing());
        }
        let parts: Vec<&Code> = codes.iter().collect();
        let single = |code: &Code| code.ty.is_copy() || code.ty == Ty::Str;
        let values: Vec<String> = codes.iter().map(Code::value).collect();
        let list = format!("[{}]", values.join(", "));
        let text = if codes.iter().all(single) {
            list
        } else {
            format!("formula::numbers({list})?")
        };
        Ok(call_text(name, &text, ty).failing().from(&parts))
    }

    /// One field of every row.
    fn column(&self, source: usize, rows: &Code, field: &str) -> Code {
        let field = self.plan.sources[source].field(field);
        let value = match &field.ty {
            ty if ty.is_copy() => format!("row.{}", field.ident),
            Ty::Str => format!("row.{}.as_str()", field.ident),
            _ => format!("row.{}.clone()", field.ident),
        };
        let text = format!("{}.iter().map(|row| {value})", rows.text);
        Code::new(text, Ty::Column(Box::new(field.ty)))
    }

    fn filter_count(&self, args: &[Expr]) -> Lowered {
        let rows = self.expr(&args[0])?;
        let known = match rows.ty {
            Ty::Rows(source) => Some(source),
            _ => None,
        };
        let list = match known {
            Some(_) => rows.text.clone(),
            None => format!("formula::items({})?", rows.arg()),
        };
        let item = match known {
            Some(source) => Code {
                form: Form::Ref,
                ..Code::new("item", Ty::Row(source))
            },
            None => Code {
                form: Form::Ref,
                ..Code::new("item", Ty::Val)
            },
        };
        let fits = match args.get(2) {
            // A field, and the value it has to have.
            Some(wanted) => {
                let field = self.expr(&args[1])?;
                let wanted = self.expr(wanted)?;
                let own = match field.constant_text() {
                    Some(name) if known.is_some() => self.field(&item, name),
                    _ => {
                        let text = format!("{}.field({})", self.record(&item), field.str());
                        Code::new(text, Ty::Val).from(&[&field])
                    }
                };
                call("equals", &[&own, &wanted], Ty::Bool)
            }
            None => self.with_item(item).expr(&args[1])?.truth(),
        };
        // `filter` hands out a reference to a reference, which only matters
        // for a condition about the whole row.
        let whole_row = fits.text.contains("write(item)");
        let item = if crate::page::mentions(&fits.text, "item") {
            "item"
        } else {
            "_"
        };
        let code = if fits.fails || whole_row || known.is_none() {
            let rows = match known {
                Some(_) => format!("{list}.iter()"),
                None => format!("&{list}"),
            };
            let text = format!("formula::count_where({rows}, |{item}| Ok({}))", fits.text);
            Code::new(text, Ty::Count).failing()
        } else {
            let text = format!("{list}.iter().filter(|{item}| {}).count()", fits.text);
            Code::new(text, Ty::Count)
        };
        Ok(code.from(&[&rows]))
    }

    fn record(&self, item: &Code) -> String {
        match item.ty {
            Ty::Row(_) => item.arg(),
            _ => item.text.clone(),
        }
    }

    /// A field of a value, or of every value in a list.
    fn field(&self, of: &Code, name: &str) -> Code {
        match &of.ty {
            Ty::Row(source) => {
                let field = self.plan.sources[*source].field(name);
                // A field of a value nobody keeps can be taken out of it.
                let form = match of.form {
                    Form::Own => Form::Own,
                    _ => Form::Place,
                };
                Code {
                    form,
                    ..Code::new(format!("{}.{}", of.atom(), field.ident), field.ty)
                }
            }
            Ty::Rows(source) => self.column(*source, of, name),
            Ty::Rec => Code::new(format!("{}.field({})", of.atom(), quoted(name)), Ty::Val),
            _ => {
                let text = format!("formula::field({}, {})", of.arg(), quoted(name));
                Code::new(text, Ty::Val).failing()
            }
        }
        .from(&[of])
    }

    /// A name on its own. The order is the one of the runtime.
    fn name(&self, name: &str) -> Lowered {
        if name == "item" {
            return self.item.clone().ok_or_else(|| unknown(name));
        }
        if let Some((page, at)) = self.part(name) {
            let spec = page.nodes[at].spec.ok_or_else(|| unknown(name))?;
            let mut code = Code::new("Value::record()", Ty::Rec);
            for field in spec.exposed() {
                let value = self.part_field(page, at, field.name)?;
                code.text
                    .push_str(&format!(".with({}, {})", quoted(field.name), value.arg()));
            }
            return Ok(code);
        }
        if let Some(variable) = self.plan.variable(name) {
            let ty = match variable.kind {
                VariableKind::Text | VariableKind::Date => Ty::Str,
                VariableKind::Number => Ty::Num,
                VariableKind::YesNo => Ty::Bool,
                VariableKind::List | VariableKind::Record => Ty::Val,
            };
            return Ok(Code::new(format!("app.vars.{}.get()", variable.ident), ty));
        }
        if let Some(source) = self.plan.source(name) {
            let mut code = Code::new("Value::record()", Ty::Rec);
            for field in ["rows", "selected", "count", "loading", "error"] {
                if let Some(value) = self.source_field(source, field) {
                    code.text
                        .push_str(&format!(".with({}, {})", quoted(field), value.arg()));
                }
            }
            return Ok(code);
        }
        match name {
            "user" if self.plan.project.sign_in.is_some() => {
                Ok(Code::new("app.session.person()", Ty::Rec))
            }
            "user" => Ok(Code::empty()),
            "result" => self.result.clone().ok_or_else(|| unknown(name)),
            "input" => self.input.clone().ok_or_else(|| unknown(name)),
            _ => Err(unknown(name)),
        }
    }

    fn part(&self, name: &str) -> Option<(&'a PagePlan<'a>, usize)> {
        let page = self.page?;
        Some((page, page.named(name)?))
    }

    fn field_of_name(&self, root: &str, name: &str) -> Result<Option<Code>, String> {
        if root == "item" {
            return Ok(None);
        }
        if let Some((page, at)) = self.part(root) {
            return self.part_field(page, at, name).map(Some);
        }
        if self.plan.variable(root).is_some() {
            return Ok(None);
        }
        if let Some(source) = self.plan.source(root) {
            if let Some(code) = self.source_field(source, name) {
                return Ok(Some(code));
            }
        }
        if root == "user" {
            if self.plan.project.sign_in.is_none() {
                return Ok(Some(Code::empty()));
            }
            return Ok(Some(match name {
                "signed_in" => Code::new("app.session.signed_in()", Ty::Bool),
                "roles" => Code::new("app.session.roles()", Ty::Strs),
                _ => Code::new(format!("app.session.user({})", quoted(name)), Ty::Val),
            }));
        }
        Ok(None)
    }

    fn source_field(&self, source: usize, field: &str) -> Option<Code> {
        let ident = &self.plan.sources[source].ident;
        let (method, ty) = match field {
            "rows" => ("rows", Ty::Rows(source)),
            "selected" => ("selected", Ty::Row(source)),
            "count" => ("count", Ty::Count),
            "loading" => ("loading", Ty::Bool),
            "error" => ("error", Ty::Str),
            _ => return None,
        };
        Some(Code::new(format!("app.data.{ident}.{method}()"), ty))
    }

    /// Whether what a component keeps can be found from here.
    pub fn sees(&self, page: &PagePlan<'_>, at: usize) -> bool {
        self.lists.starts_with(&page.nodes[at].lists)
    }

    /// What a component keeps, such as `app.pages.home.email`.
    pub fn state(&self, page: &PagePlan<'_>, at: usize) -> String {
        let node = &page.nodes[at];
        let state = format!("app.pages.{}.{}", page.ident, node.ident);
        if node.lists.is_empty() {
            state
        } else {
            format!("{state}.of({})", self.place)
        }
    }

    /// The arguments for a function that belongs to a component.
    pub fn arguments(&self, page: &PagePlan<'_>, at: usize) -> Vec<String> {
        let mut arguments = vec!["app".to_string()];
        if !page.nodes[at].lists.is_empty() {
            arguments.extend(self.item.iter().map(|item| match item.form {
                Form::Ref => item.text.clone(),
                _ => format!("&{}", item.text),
            }));
            arguments.push(self.place.to_string());
        }
        arguments
    }

    /// A field formulas can read from a component, such as `email.value`.
    pub fn part_field(&self, page: &'a PagePlan<'a>, at: usize, field: &str) -> Lowered {
        let node = &page.nodes[at];
        let spec = node.spec.ok_or_else(|| unknown(field))?;
        if !spec.exposed().iter().any(|known| known.name == field) {
            return self.name_of_part(page, at, field);
        }
        if !self.sees(page, at) {
            return Ok(Code::empty());
        }
        let state = self.state(page, at);
        let kind = node.node.kind.as_str();
        Ok(match (kind, field) {
            ("table" | "list", "selected") => match self.source_of(node.node) {
                Some(source) => Code::new(
                    format!("app.data.{}.selected()", self.plan.sources[source].ident),
                    Ty::Row(source),
                ),
                None if kind == "table" => Code::new(format!("{state}.chosen()"), Ty::Rec),
                None => Code::new(format!("{state}.value()"), Ty::Rec),
            },
            ("table" | "list", "count") => {
                let arguments = self.arguments(page, at);
                let text = format!("{}_rows({}).len()", node.ident, arguments.join(", "));
                Code::new(text, Ty::Count)
            }
            ("menu_button" | "breadcrumb", "value") => {
                Code::new(format!("{state}.value()"), Ty::Str)
            }
            ("file_picker", "file_name") => {
                let path = self.part_field(page, at, "value")?;
                Code::new(format!("file_name({})", path.str()), Ty::Str)
            }
            _ => self.input_value(page, at),
        })
    }

    fn name_of_part(&self, page: &PagePlan<'_>, at: usize, field: &str) -> Lowered {
        let name = &page.nodes[at].node.name;
        Err(format!("“{name}” has nothing called “{field}”."))
    }

    /// The data source whose name is in the prop `source`.
    pub fn source_of(&self, node: &studio_model::Node) -> Option<usize> {
        self.plan.source(node.prop("source").as_text()?.trim())
    }

    /// What an input holds: what was entered, or its starting value.
    fn input_value(&self, page: &'a PagePlan<'a>, at: usize) -> Code {
        let node = &page.nodes[at];
        let ty = input_type(&node.node.kind);
        let prop = node
            .spec
            .and_then(|spec| spec.value_prop)
            .unwrap_or("value");
        let state = self.state(page, at);
        let start = node.node.prop(prop);
        match start_constant(&start, &ty) {
            Some(None) => Code::new(format!("{state}.value()"), ty),
            Some(Some(text)) => Code::new(format!("{state}.value_or(|| {text})"), ty),
            None => {
                let arguments = self.arguments(page, at).join(", ");
                Code::new(format!("{}_value({arguments})", node.ident), ty)
            }
        }
    }
}

/// What an input of this kind holds.
pub fn input_type(kind: &str) -> Ty {
    match kind {
        "number_field" => Ty::OptNum,
        "checkbox" | "switch" | "dialog" => Ty::Bool,
        "slider" => Ty::Num,
        "tabs" | "pagination" => Ty::Count,
        _ => Ty::Str,
    }
}

/// The starting value when it is no formula: `Some(None)` when it is the empty
/// value of its type.
pub fn start_constant(start: &Value, ty: &Ty) -> Option<Option<String>> {
    Some(match (start, ty) {
        (Value::Formula(_), _) => return None,
        (Value::Text(text), Ty::Str) if text.contains(['{', '}']) => return None,
        (Value::Text(text), Ty::Str) if !text.is_empty() => {
            Some(format!("{}.into()", quoted(text)))
        }
        (Value::Number(value), Ty::OptNum) => Some(format!("Some({})", number(*value))),
        (Value::Number(value), Ty::Num) if *value != 0.0 => Some(number(*value)),
        (Value::Number(value), Ty::Count) => Some(format!("{}", value.max(1.0) as usize)),
        (_, Ty::Count) => Some("1".into()),
        (Value::Bool(true), Ty::Bool) => Some("true".into()),
        _ => None,
    })
}

fn unknown(name: &str) -> String {
    format!("There is nothing called “{name}”.")
}

fn call(name: &str, args: &[&Code], ty: Ty) -> Code {
    let texts: Vec<String> = args.iter().map(|arg| arg.arg()).collect();
    call_text(name, &texts.join(", "), ty).from(args)
}

fn call_text(name: &str, args: &str, ty: Ty) -> Code {
    Code::new(format!("formula::{name}({args})"), ty)
}

pub fn not(code: &Code) -> Code {
    if let Some(rest) = code.text.strip_prefix('!').filter(|_| !code.loose) {
        return Code {
            text: rest.to_string(),
            ..code.clone()
        };
    }
    Code::new(format!("!{}", code.atom()), Ty::Bool).from(&[code])
}

/// A method of a text.
fn method(of: &Code, name: &str, ty: Ty) -> Code {
    let text = match of.ty {
        Ty::Lit | Ty::Str => of.atom(),
        _ => format!("formula::text({})", of.arg()),
    };
    Code::new(format!("{text}.{name}"), ty).from(&[of])
}

/// One side of `&&` or `||`, with brackets around the other sign.
fn side(code: &Code, sign: &str) -> String {
    let other = if sign == " && " { " || " } else { " && " };
    let block = code.text.starts_with("if ") || code.text.starts_with("match ");
    if code.loose && (code.text.contains(other) || block) {
        code.atom()
    } else {
        code.text.clone()
    }
}

/// `if … { … } else { … }` with the same type on both sides.
fn choose(condition: &Code, then: &Code, other: &Code) -> Code {
    // `if a { x } else { y }` reads better than `if !a { y } else { x }`.
    if condition.text.starts_with('!') && !condition.loose {
        return choose(&not(condition), other, then);
    }
    let textual = |code: &Code| matches!(code.ty, Ty::Lit | Ty::Str);
    let (a, b, ty) = if then.ty == other.ty && then.ty.is_copy() {
        (then.text.clone(), other.text.clone(), then.ty.clone())
    } else if textual(then) && textual(other) {
        (then.string(), other.string(), Ty::Str)
    } else {
        (then.value(), other.value(), Ty::Val)
    };
    Code::new(
        format!("if {} {{ {a} }} else {{ {b} }}", condition.text),
        ty,
    )
    .loose()
    .from(&[condition, then, other])
}

/// Texts and values one after another.
fn joined(parts: &[Code]) -> Code {
    if let Some(texts) = parts
        .iter()
        .map(Code::constant_text)
        .collect::<Option<Vec<_>>>()
    {
        return Code::lit(&texts.concat());
    }
    let mut pattern = String::new();
    let mut args = String::new();
    for part in parts {
        if let Some(text) = part.constant_text() {
            let text = format!("{text:?}").replace('{', "{{").replace('}', "}}");
            // `\u{…}` is not a place for a value.
            let text = unescape_unicode(&text);
            pattern.push_str(&text[1..text.len() - 1]);
            continue;
        }
        pattern.push_str("{}");
        args.push_str(", ");
        // Written out, an error is its text.
        let error = part
            .text
            .strip_suffix(".to_string()")
            .filter(|error| *error == "error");
        args.push_str(&match part.ty {
            _ if error.is_some() => "error".into(),
            Ty::Lit | Ty::Str | Ty::Count | Ty::Val | Ty::Rec => part.text.clone(),
            _ => format!("formula::text({})", part.arg()),
        });
    }
    let parts: Vec<&Code> = parts
        .iter()
        .filter(|part| part.constant_text() != Some(""))
        .collect();
    // One value alone needs no pattern.
    if pattern == "{}" {
        if let [only] = parts.as_slice() {
            if only.ty == Ty::Lit {
                return (*only).clone();
            }
            return Code::new(only.string(), Ty::Str).from(&parts);
        }
    }
    Code::new(format!("format!(\"{pattern}\"{args})"), Ty::Str).from(&parts)
}

fn unescape_unicode(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("\\u{{") {
        out.push_str(&rest[..at]);
        let code = &rest[at + 4..];
        let Some(end) = code.find("}}") else { break };
        out.push_str(&format!("\\u{{{}}}", &code[..end]));
        rest = &code[end + 2..];
    }
    out + rest
}
