//! A piece of Rust code that gives a value, with what is known about it.

/// The Rust type of an expression.
#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    /// `&'static str`
    Lit,
    /// `String`
    Str,
    /// `f64`
    Num,
    /// `usize`
    Count,
    Bool,
    /// `Option<f64>`
    OptNum,
    /// `Option<i64>`
    OptInt,
    /// `Option<bool>`
    OptBool,
    /// `Value`
    Val,
    /// `Value`, known to be a record or nothing.
    Rec,
    /// `Vec<String>`
    Strs,
    /// `Rc<Vec<Row>>` of this source.
    Rows(usize),
    /// A row of this source.
    Row(usize),
    /// One field of all rows: an iterator.
    Column(Box<Ty>),
}

impl Ty {
    /// How it is written as the type of a field or a result.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Lit => "&'static str",
            Self::Str => "String",
            Self::Num => "f64",
            Self::Count => "usize",
            Self::Bool => "bool",
            Self::OptNum => "Option<f64>",
            Self::OptInt => "Option<i64>",
            Self::OptBool => "Option<bool>",
            Self::Strs => "Vec<String>",
            _ => "Value",
        }
    }

    pub fn is_copy(&self) -> bool {
        matches!(
            self,
            Self::Lit
                | Self::Num
                | Self::Count
                | Self::Bool
                | Self::OptNum
                | Self::OptInt
                | Self::OptBool
        )
    }
}

/// Where the value of an expression lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// A new value that can be given away.
    Own,
    /// A field or a variable, which must stay where it is.
    Place,
    /// Already a reference.
    Ref,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Code {
    pub text: String,
    pub ty: Ty,
    pub form: Form,
    /// Needs brackets before something is done with it.
    pub loose: bool,
    /// Has a `?`, so it only works in a function that gives a `Result`.
    pub fails: bool,
    /// The text or number behind a constant.
    pub constant: Option<Constant>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Constant {
    Text(String),
    Number(f64),
    Bool(bool),
    Empty,
}

pub fn quoted(text: &str) -> String {
    format!("{text:?}")
}

pub fn number(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < 1e15 {
        format!("{number:.1}")
    } else {
        format!("{number:?}")
    }
}

impl Code {
    pub fn new(text: impl Into<String>, ty: Ty) -> Self {
        Self {
            text: text.into(),
            ty,
            form: Form::Own,
            loose: false,
            fails: false,
            constant: None,
        }
    }

    pub fn lit(text: &str) -> Self {
        Self {
            constant: Some(Constant::Text(text.to_string())),
            ..Self::new(quoted(text), Ty::Lit)
        }
    }

    pub fn num(value: f64) -> Self {
        Self {
            constant: Some(Constant::Number(value)),
            loose: value < 0.0,
            ..Self::new(number(value), Ty::Num)
        }
    }

    pub fn bool(value: bool) -> Self {
        Self {
            constant: Some(Constant::Bool(value)),
            ..Self::new(value.to_string(), Ty::Bool)
        }
    }

    pub fn empty() -> Self {
        Self {
            constant: Some(Constant::Empty),
            ..Self::new("Value::Empty", Ty::Val)
        }
    }

    pub fn place(text: impl Into<String>, ty: Ty) -> Self {
        Self {
            form: Form::Place,
            ..Self::new(text, ty)
        }
    }

    pub fn loose(mut self) -> Self {
        self.loose = true;
        self
    }

    /// Marks what is made from other parts as failing when one of them does.
    pub fn from(mut self, parts: &[&Code]) -> Self {
        self.fails |= parts.iter().any(|part| part.fails);
        self
    }

    /// A call that gives a `Result`.
    pub fn failing(mut self) -> Self {
        self.text.push('?');
        self.fails = true;
        self
    }

    /// In brackets when something follows it.
    pub fn atom(&self) -> String {
        if self.loose {
            format!("({})", self.text)
        } else {
            self.text.clone()
        }
    }

    pub fn constant_text(&self) -> Option<&str> {
        match &self.constant {
            Some(Constant::Text(text)) => Some(text),
            _ => None,
        }
    }

    /// As an argument of a function that takes `impl Into<Value>`.
    pub fn arg(&self) -> String {
        match (&self.ty, self.form) {
            (Ty::Rows(_), _) => format!("as_list(&{})", self.atom()),
            (Ty::Row(_), Form::Own) if self.text.ends_with(".selected()") => {
                self.text.replace(".selected()", ".selected_value()")
            }
            (Ty::Row(_), Form::Ref) => format!("Fields::write({})", self.text),
            (Ty::Row(_), _) => format!("Fields::write(&{})", self.atom()),
            (Ty::Column(_), _) => format!("{}.collect::<Vec<_>>()", self.text),
            (ty, Form::Place) if !ty.is_copy() => format!("&{}", self.atom()),
            _ => self.text.clone(),
        }
    }

    /// As a `Value`.
    pub fn value(&self) -> String {
        match (&self.ty, self.form) {
            (Ty::Val | Ty::Rec, Form::Own) | (Ty::Rows(_) | Ty::Row(_), _) => match self.ty {
                Ty::Val | Ty::Rec => self.text.clone(),
                _ => self.arg(),
            },
            (Ty::Val | Ty::Rec, _) => format!("{}.clone()", self.atom()),
            _ => format!("Value::from({})", self.arg()),
        }
    }

    /// As a `String` of its own.
    pub fn string(&self) -> String {
        match (&self.ty, self.form) {
            (Ty::Lit, _) if self.constant_text() == Some("") => "String::new()".into(),
            (Ty::Lit | Ty::Count, _) => format!("{}.to_string()", self.atom()),
            (Ty::Str, Form::Own) => self.text.clone(),
            (Ty::Str, _) => format!("{}.clone()", self.atom()),
            (Ty::Val | Ty::Rec, _) => format!("{}.to_string()", self.atom()),
            _ => format!("formula::text({})", self.arg()),
        }
    }

    /// For something that takes `impl Into<String>`.
    pub fn to_into(&self) -> String {
        match self.ty {
            Ty::Lit => self.text.clone(),
            _ => self.string(),
        }
    }

    /// For something that takes `&str`.
    pub fn str(&self) -> String {
        match (&self.ty, self.form) {
            (Ty::Lit, _) => self.text.clone(),
            (Ty::Str, Form::Ref) => self.text.clone(),
            (Ty::Str, _) => format!("&{}", self.atom()),
            _ => format!("&{}", self.string()),
        }
    }

    /// As yes or no.
    pub fn truth(&self) -> Code {
        let code = match self.ty {
            Ty::Bool => return self.clone(),
            Ty::Count => Code::new(format!("{} > 0", self.atom()), Ty::Bool).loose(),
            _ => Code::new(format!("formula::truthy({})", self.arg()), Ty::Bool),
        };
        code.from(&[self])
    }

    /// As an `f64`.
    pub fn float(&self) -> Code {
        let code = match self.ty {
            Ty::Num => return self.clone(),
            Ty::Count => Code::new(format!("{} as f64", self.atom()), Ty::Num).loose(),
            _ => Code::new(format!("formula::number({})", self.arg()), Ty::Num).failing(),
        };
        code.from(&[self])
    }

    /// As an `Option<f64>`: nothing stays nothing.
    pub fn maybe_float(&self) -> Code {
        let code = match (&self.ty, &self.constant) {
            (Ty::OptNum, _) => return self.clone(),
            (_, Some(Constant::Empty)) => Code::new("None", Ty::OptNum),
            (Ty::Num | Ty::Count, _) => {
                Code::new(format!("Some({})", self.float().text), Ty::OptNum)
            }
            _ => Code::new(format!("formula::maybe_number({})", self.arg()), Ty::OptNum),
        };
        code.from(&[self])
    }
}
